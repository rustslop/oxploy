//! Every route of a server written again from the database (PRX-020).
//!
//! A route file can be lost: deleted by hand, or left out by a run that died
//! between its steps. The reconcile writes the files the rows describe, for
//! every application, every running preview and the auth service, and makes
//! the proxy read them again once at the end. It removes nothing: a file
//! that belongs to no row is left as it is, because Oxploy cannot tell it
//! from one somebody wrote by hand.
//!
//! It runs when the daemon starts, for every server, and on demand through
//! `POST /servers/{id}/proxy/reconcile`. An application on the Standalone
//! runtime is routed by the same files as one on Swarm (PRX-024).
//!
//! The routes of the running previews and of the auth service are read here
//! by a switch of the server's proxy as well ([`running_preview_routes`],
//! [`forward_auth_routes_of`]), which writes them as it writes the
//! applications' (PRX-034).

use std::time::Duration;

use oxploy_infra::db::entities::application;
use oxploy_infra::db::entities::enums::{ApplicationStatus, JobKind};
use oxploy_infra::db::entities::{forward_auth_settings, preview_deployment};
use oxploy_infra::db::services::core::find_all_servers;
use oxploy_infra::docker::swarm_service_name;
use oxploy_infra::server::{ServerContext, is_local_server_id};
use oxploy_proxy::{ProxyAppRoutes, ProxyType};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::proxy_routes::{
    application_routes, default_wildcard_for_server, forward_auth_routes, panel_serving,
    preview_routes_of, proxy_of, proxy_type_for_server, reload, write_panel_route_files_as,
    write_route_files,
};
use crate::queue::{Actor, NewJob, QueueError};
use crate::{JobError, JobResult};

/// Job payload: write every route of a server again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyReconcileJob {
    /// The server whose routes are written; `None` for the local host.
    pub server_id: Option<String>,
    /// The data directory of that server, where the route files go.
    pub data_dir: String,
    /// `startup` when the daemon queued it at boot, `manual` when an admin
    /// asked for it.
    pub trigger: String,
}

/// What became of the routes of one thing on the server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconciledRoutes {
    /// What the routes belong to: `application:<name>`, `preview:<name>` or
    /// `forward-auth`.
    pub target: String,
    /// `written`, `failed` or `skipped`.
    pub status: String,
    /// Why the routes were not written, when they were not.
    pub error: Option<String>,
}

/// What a reconcile did on a server.
#[derive(Debug, Serialize, Deserialize)]
pub struct ProxyReconcileResult {
    /// The proxy the files were written for.
    pub proxy_type: String,
    /// `swarm` or `standalone`.
    pub runtime_target: String,
    /// Every application, every running preview, the auth service and, on the
    /// local host, the panel, and what became of its routes.
    pub routes: Vec<ReconciledRoutes>,
    /// How many had their files written.
    pub written: usize,
    /// How many could not be written.
    pub failed: usize,
    /// How many were left alone, with the reason.
    pub skipped: usize,
    /// Whether the proxy had to be asked to read its files again, and was.
    /// Traefik watches its files and is asked nothing.
    pub reloaded: bool,
    /// What is left to do by hand, when something is.
    pub note: Option<String>,
}

/// Put the reconcile of a server's routes on the queue.
///
/// # Errors
///
/// [`QueueError`] when the row cannot be written.
#[instrument(skip_all, fields(server_id = ?job.server_id, trigger = %job.trigger))]
pub async fn enqueue(
    db: &DatabaseConnection,
    job: &ProxyReconcileJob,
    actor: Actor,
) -> Result<String, QueueError> {
    let queued = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::ProxyReconcile, job, job.server_id.as_deref(), actor)?
            .target(format!("proxy:reconcile:{}", job.trigger)),
    )
    .await?;
    Ok(queued.id)
}

/// How long after the daemon starts its reconcile of every server runs, so
/// that the proxy container is up to read the files.
pub const STARTUP_DELAY: Duration = Duration::from_secs(60);

/// Put the reconcile of every server on the queue, as the daemon starts:
/// the local host and every remote server, each due in `delay`.
///
/// # Errors
///
/// When a server cannot be read. What was queued by then stands.
pub async fn enqueue_for_all_servers(
    db: &DatabaseConnection,
    data_dir: &str,
    delay: Duration,
) -> Result<usize, sea_orm::DbErr> {
    let now = time::OffsetDateTime::now_utc();
    let mut queued = 0usize;
    let mut servers: Vec<Option<String>> = vec![None];
    servers.extend(find_all_servers(db).await?.into_iter().map(|server| Some(server.server_id)));
    for server_id in servers {
        let job = ProxyReconcileJob {
            server_id: server_id.clone(),
            data_dir: data_dir.to_owned(),
            trigger: "startup".to_owned(),
        };
        let new = match NewJob::new(
            JobKind::ProxyReconcile,
            &job,
            server_id.as_deref(),
            Actor::System,
        ) {
            Ok(new) => new,
            Err(e) => {
                warn!(server_id = ?server_id, error = %e, "the startup reconcile could not be built");
                continue;
            }
        };
        let new = new.target("proxy:reconcile:startup").run_after(now + delay);
        match crate::queue::enqueue(db, new).await {
            Ok(_) => queued += 1,
            Err(e) => {
                warn!(server_id = ?server_id, error = %e, "the startup reconcile could not be queued");
            }
        }
    }
    Ok(queued)
}

/// Run the reconcile: write the files, then make the proxy read them again.
///
/// # Errors
///
/// When the server cannot be reached, when the proxy did not read its files
/// again, or when the routes of anything could not be written. The error
/// names each, and the files that were written stand.
#[instrument(skip_all, fields(server_id = ?job.server_id, trigger = %job.trigger))]
pub async fn run(
    db: &DatabaseConnection,
    job: &ProxyReconcileJob,
) -> JobResult<ProxyReconcileResult> {
    let ctx = ServerContext::resolve(db, job.server_id.as_deref()).await?;
    let result = Box::pin(reconcile(db, &ctx, job)).await;
    ctx.close().await;
    result
}

fn record(result: &mut ProxyReconcileResult, target: String, outcome: Result<(), String>) {
    let (status, error) = match outcome {
        Ok(()) => {
            result.written += 1;
            ("written".to_owned(), None)
        }
        Err(reason) => {
            warn!(target = %target, reason = %reason, "the routes could not be written again");
            result.failed += 1;
            ("failed".to_owned(), Some(reason))
        }
    };
    result.routes.push(ReconciledRoutes { target, status, error });
}

fn skip(result: &mut ProxyReconcileResult, target: String, reason: &str) {
    result.skipped += 1;
    result.routes.push(ReconciledRoutes {
        target,
        status: "skipped".to_owned(),
        error: Some(reason.to_owned()),
    });
}

/// The port a preview's service answers on: the application's preview port,
/// else its first port row, else `80`, as its deploy takes it.
async fn preview_port(db: &DatabaseConnection, app: &application::Model) -> i32 {
    if let Some(port) = app.preview_port {
        return port;
    }
    match oxploy_infra::db::services::infra::find_ports_by_application(db, &app.application_id)
        .await
    {
        Ok(ports) => ports.first().map_or(80, |p| p.target_port),
        Err(e) => {
            warn!(application_id = %app.application_id, error = %e, "failed to read ports, using 80 for the preview routes");
            80
        }
    }
}

/// With what a site logs its requests where the saved setting is not to
/// decide (OBS-025).
fn with_access_log(routes: &mut ProxyAppRoutes, access_log: Option<bool>) {
    if let Some(access_log) = access_log {
        routes.access_log = access_log;
    }
}

/// The routes of every running preview of the applications `apps`, each with
/// the preview it belongs to, as the reconcile and a switch of the server's
/// proxy write them (PRV-008, PRX-034).
///
/// A preview answers under the wildcard domain of its application, else that
/// of the server.
///
/// # Errors
///
/// When the previews cannot be read.
#[instrument(skip_all, fields(server_id = ?server_id))]
pub async fn running_preview_routes(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    apps: &[application::Model],
) -> Result<Vec<(preview_deployment::Model, ProxyAppRoutes)>, sea_orm::DbErr> {
    let previews = preview_deployment::Entity::find()
        .filter(preview_deployment::Column::PreviewStatus.eq(ApplicationStatus::Running))
        .all(db)
        .await?;
    let mut routes = Vec::new();
    for preview in previews {
        let Some(app) = apps.iter().find(|app| app.application_id == preview.application_id) else {
            continue;
        };
        // The application's own wildcard, else the server's, else
        // `traefik.me` (DOM-013).
        let wildcard = match app.preview_wildcard.as_deref().filter(|w| !w.is_empty()) {
            Some(own) => own.to_owned(),
            None => default_wildcard_for_server(db, server_id).await,
        };
        let preview_routes = preview_routes_of(
            db,
            app,
            &preview.app_name,
            preview.pull_request_number.parse().ok(),
            Some(preview_port(db, app).await),
            &wildcard,
        )
        .await;
        routes.push((preview, preview_routes));
    }
    Ok(routes)
}

/// The settings of the auth service of a server (P09.S04) with the routes of
/// its auth domain, or `None` where the server deploys none.
///
/// # Errors
///
/// When the settings cannot be read.
#[instrument(skip_all, fields(server_id = ?server_id))]
pub async fn forward_auth_routes_of(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Result<Option<(forward_auth_settings::Model, ProxyAppRoutes)>, sea_orm::DbErr> {
    let mut query = forward_auth_settings::Entity::find();
    if is_local_server_id(server_id) {
        query = query.filter(forward_auth_settings::Column::ServerId.is_null());
    } else {
        query =
            query.filter(forward_auth_settings::Column::ServerId.eq(server_id.unwrap_or_default()));
    }
    let Some(settings) = query.one(db).await? else {
        return Ok(None);
    };
    let routes = forward_auth_routes(db, server_id, &settings).await;
    Ok(Some((settings, routes)))
}

/// Write the files of every route of the server again from the database, and
/// nothing else: the proxy is not asked to read them again.
///
/// `access_log` is what every site is written with where that is not left to
/// what the server has saved (OBS-025): `Some` writes them with the `log`
/// directive, or without it, whatever is saved, as turning the analytics of a
/// Caddy server on or off does before the setting is; `None` as saved.
///
/// # Errors
///
/// When the rows cannot be read. What was written by then stands; a file
/// that could not be written is in the result, not an error.
pub async fn write_all(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    proxy_type: ProxyType,
    data_dir: &str,
    access_log: Option<bool>,
) -> JobResult<ProxyReconcileResult> {
    let server_id = ctx.server_id();
    let proxy = proxy_of(proxy_type);
    let mut result = ProxyReconcileResult {
        proxy_type: proxy_type.to_string(),
        runtime_target: ctx.runtime_target().to_string(),
        routes: Vec::new(),
        written: 0,
        failed: 0,
        skipped: 0,
        reloaded: false,
        note: None,
    };
    if proxy_type == ProxyType::None {
        result.note = Some(
            "This server runs its own reverse proxy: Oxploy writes no routing config here, so there is nothing to write again."
                .to_owned(),
        );
        return Ok(result);
    }

    let mut query = application::Entity::find();
    if is_local_server_id(server_id) {
        query = query.filter(application::Column::ServerId.is_null());
    } else {
        query = query.filter(application::Column::ServerId.eq(server_id.unwrap_or_default()));
    }
    let apps = query.all(db).await?;

    for app in &apps {
        let target = format!("application:{}", app.app_name);
        let routes = application_routes(
            db,
            server_id,
            &app.application_id,
            &app.app_name,
            &swarm_service_name(&app.app_name),
            None,
        )
        .await;
        let outcome = match routes {
            Ok(mut routes) => {
                with_access_log(&mut routes, access_log);
                write_route_files(ctx, proxy.as_ref(), &routes, data_dir)
                    .await
                    .map_err(|e| e.to_string())
            }
            Err(e) => Err(e.to_string()),
        };
        record(&mut result, target, outcome);
    }

    for (preview, mut routes) in running_preview_routes(db, server_id, &apps).await? {
        with_access_log(&mut routes, access_log);
        let outcome = write_route_files(ctx, proxy.as_ref(), &routes, data_dir)
            .await
            .map_err(|e| e.to_string());
        record(&mut result, format!("preview:{}", preview.app_name), outcome);
    }

    if let Some((_, mut routes)) = forward_auth_routes_of(db, server_id).await? {
        with_access_log(&mut routes, access_log);
        let outcome = write_route_files(ctx, proxy.as_ref(), &routes, data_dir)
            .await
            .map_err(|e| e.to_string());
        record(&mut result, "forward-auth".to_owned(), outcome);
    }

    // The panel itself is routed through the proxy of the local host
    // (DOM-015): a fresh one at its nip.io name. The proxy reads every file
    // again once, after all of them are written.
    if is_local_server_id(server_id) {
        match panel_serving(db).await {
            Ok(serving) if serving.addresses.is_empty() => skip(
                &mut result,
                "panel".to_owned(),
                "the panel has no domain and the server no IPv4 address to make its nip.io name of",
            ),
            Ok(_) => {
                let outcome = write_panel_route_files_as(db, ctx, proxy_type, data_dir, access_log)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string());
                record(&mut result, "panel".to_owned(), outcome);
            }
            Err(e) => record(&mut result, "panel".to_owned(), Err(e.to_string())),
        }
    }
    Ok(result)
}

async fn reconcile(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    job: &ProxyReconcileJob,
) -> JobResult<ProxyReconcileResult> {
    let proxy_type = proxy_type_for_server(db, ctx.server_id()).await;
    let mut result = write_all(db, ctx, proxy_type, &job.data_dir, None).await?;
    let proxy = proxy_of(proxy_type);
    if result.written > 0
        && let Some(command) = proxy.reload_command()
    {
        reload(ctx, proxy.container_name(), &command).await.map_err(|e| {
            JobError::Other(format!(
                "the files are written, but the proxy did not read them again: {e}"
            ))
        })?;
        result.reloaded = true;
    }
    info!(
        proxy = %proxy_type,
        written = result.written,
        skipped = result.skipped,
        failed = result.failed,
        "the routes of the server were written again from the database"
    );
    if result.failed > 0 {
        let failed: Vec<String> = result
            .routes
            .iter()
            .filter(|r| r.status == "failed")
            .map(|r| format!("{} ({})", r.target, r.error.as_deref().unwrap_or_default()))
            .collect();
        return Err(JobError::Other(format!(
            "{} route file(s) could not be written again: {}",
            failed.len(),
            failed.join("; ")
        )));
    }
    Ok(result)
}
