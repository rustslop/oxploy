//! Proxy operations of a server (P09.S02, P09.S11).
//!
//! The version its proxy runs and the controlled upgrade of it (PRX-011), the
//! routers and services it holds (PRX-012), the daily check that tells the
//! channels of an outdated proxy, the host port the panel is published on
//! (PRX-013), and the reconcile that writes every route of a server again
//! from the database (PRX-020).
//!
//! Every proxy route here is asked of the Traefik API, so a server that routes
//! through another proxy is refused with `422`, as an option a proxy cannot
//! honour is (D-08).

use std::collections::HashMap;
use std::path::Path as StdPath;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use bollard::models::{ContainerCreateBody, ContainerInspectResponse, HostConfig, RestartPolicy};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
use oxploy_infra::db::entities::job;
use oxploy_infra::db::services::core::{
    find_all_servers, find_server_by_id, find_web_server_settings,
};
use oxploy_jobs::proxy_ops::{self, ProxyOverview, ProxyUpgradeJob, ProxyVersionReport};
use oxploy_jobs::proxy_reconcile::{self, ProxyReconcileJob};
use oxploy_jobs::queue::Actor;
use oxploy_notifications::NotificationEvent;
use oxploy_proxy::ProxyType;
use oxploy_traefik::version::{ProxyVersion, VersionStatus};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::proxy_sync;
use crate::state::AppState;

/// Where the latest stable Traefik release is read.
const RELEASES_URL: &str = "https://api.github.com/repos/traefik/traefik/releases/latest";

/// How long the latest release is trusted before it is read again.
const RELEASE_MAX_AGE_SECS: u64 = 24 * 60 * 60;

/// The file, under the data dir, that keeps the latest release last read.
const RELEASE_FILE: &str = "traefik/latest-version.json";

/// How often the proxies are checked.
const CHECK_INTERVAL: Duration = Duration::from_hours(24);

/// How long after the server starts the first check runs, so that the proxy
/// container is up.
const FIRST_CHECK_DELAY: Duration = Duration::from_mins(5);

/// The file, under the data dir, that keeps what each server was already told
/// of: `{"<server>": "<current> -> <recommended>"}`.
const TOLD_FILE: &str = "traefik/version-check.json";

/// The container port the panel listens on.
pub const PANEL_CONTAINER_PORT: u16 = 3000;

/// The file, under the data dir, that keeps the host port the panel was
/// published on before it was closed.
const PANEL_PORT_FILE: &str = "panel-port.env";

/// `None` for the local host (`local`, or empty), `Some(id)` once the server
/// is known to exist.
pub(crate) async fn server_ref(state: &AppState, id: &str) -> Result<Option<String>, ApiError> {
    if oxploy_infra::server::is_local_server_id(Some(id)) {
        return Ok(None);
    }
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    Ok(Some(id.to_owned()))
}

fn refuse_other_proxy(proxy_type: ProxyType) -> ApiError {
    ApiError::Validation {
        fields: HashMap::from([(
            "proxy_type".to_owned(),
            vec![format!(
                "this server routes through {proxy_type}: the version, the upgrade and the overview read the Traefik API"
            )],
        )]),
    }
}

/// The `422` for something only a proxy Oxploy manages can do.
fn refuse_none_proxy(what: &str) -> ApiError {
    ApiError::Validation {
        fields: HashMap::from([(
            "proxy_type".to_owned(),
            vec![format!(
                "this server routes through none: Oxploy writes no routing config here, so there is nothing to {what}"
            )],
        )]),
    }
}

// ---------------------------------------------------------------------------
// The version to upgrade to
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct Release {
    version: ProxyVersion,
    fetched_at: i64,
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

/// The version to upgrade the proxy to: the one `TRAEFIK_VERSION` pins, as
/// `oxploy setup` reads it, else the latest stable release. `None` when
/// neither is known.
///
/// The latest release is read from GitHub once a day and kept under the data
/// dir, so a server that is offline falls back to the last one it read.
async fn recommended_version(data_dir: &str) -> Option<ProxyVersion> {
    if let Some(pinned) =
        std::env::var("TRAEFIK_VERSION").ok().and_then(|v| ProxyVersion::parse(&v))
    {
        return Some(pinned);
    }
    let path = StdPath::new(data_dir).join(RELEASE_FILE);
    let cached: Option<Release> =
        std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(release) = &cached
        && now().saturating_sub(release.fetched_at).unsigned_abs() < RELEASE_MAX_AGE_SECS
    {
        return Some(release.version);
    }
    if let Some(version) = latest_release().await {
        let record = Release { version, fetched_at: now() };
        if let Ok(bytes) = serde_json::to_vec(&record)
            && let Err(e) = oxploy_traefik::writer::write_raw_config(&path, bytes.as_slice())
        {
            warn!(path = %path.display(), error = %e, "the latest Traefik release could not be kept");
        }
        return Some(version);
    }
    warn!(
        "the latest Traefik release could not be read; the last one read is used when there is one"
    );
    cached.map(|release| release.version)
}

/// The latest stable release, as GitHub names it. `None` when it could not be
/// read or is not a version.
async fn latest_release() -> Option<ProxyVersion> {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().ok()?;
    let release: serde_json::Value = http
        .get(RELEASES_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(reqwest::header::USER_AGENT, concat!("oxploy/", env!("CARGO_PKG_VERSION")))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    ProxyVersion::parse(release["tag_name"].as_str()?)
}

// ---------------------------------------------------------------------------
// PRX-011: version reporting and the controlled upgrade
// ---------------------------------------------------------------------------

/// `GET /servers/{id}/proxy/version`: what version the proxy of a server
/// runs, against the version to upgrade to.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/proxy/version",
    operation_id = "proxy_ops_get_server_proxy_version",
    tag = "proxy_ops",
    params(("id" = String, Path)),
    responses((status = OK, body = ProxyVersionReport)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_server_proxy_version(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProxyVersionReport>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server_id = server_ref(&state, &id).await?;
    let proxy_type = proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?;
    if proxy_type != ProxyType::Traefik {
        return Err(refuse_other_proxy(proxy_type));
    }
    let recommended = recommended_version(&state.config.data_dir).await;
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let report = proxy_ops::version_report(&ctx, recommended).await;
    ctx.close().await;
    Ok(Json(report))
}

/// Request body for upgrading the proxy of a server.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpgradeProxyRequest {
    /// The Traefik version to upgrade to, such as `3.7.16` or `v3.7.16`.
    /// Left out: the recommended version.
    pub version: Option<String>,
    /// Must be `true`: the proxy container is replaced, and every site on the
    /// server is unreachable for a few seconds.
    pub confirm: bool,
}

pub(crate) async fn proxy_job_in_flight(
    db: &DatabaseConnection,
    kind: JobKind,
    server_id: Option<&str>,
) -> Result<bool, ApiError> {
    let mut query =
        job::Entity::find().filter(job::Column::Kind.eq(kind)).filter(job::Column::Status.is_in([
            JobStatus::Queued,
            JobStatus::Running,
            JobStatus::CancelRequested,
        ]));
    query = match server_id {
        Some(id) => query.filter(job::Column::ServerId.eq(id)),
        None => query.filter(job::Column::ServerId.is_null()),
    };
    Ok(query.count(db).await? > 0)
}

/// `POST /servers/{id}/proxy/upgrade`: put the upgrade of the proxy of a
/// server on the queue.
///
/// The job pulls the image, swaps the container for one made from it, and
/// goes back to the old container when the new one is not up in time; the
/// task history holds how it ended.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/proxy/upgrade",
    operation_id = "proxy_ops_upgrade_server_proxy",
    tag = "proxy_ops",
    params(("id" = String, Path)),
    request_body = UpgradeProxyRequest,
    responses((status = ACCEPTED, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn upgrade_server_proxy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpgradeProxyRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: upgrading the proxy replaces its container, and every site on the server is unreachable for a few seconds".to_owned(),
        ));
    }
    let server_id = server_ref(&state, &id).await?;
    let proxy_type = proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?;
    if proxy_type != ProxyType::Traefik {
        return Err(refuse_other_proxy(proxy_type));
    }
    let version = match &body.version {
        Some(named) => ProxyVersion::parse(named).ok_or_else(|| {
            ApiError::BadRequest(format!("'{named}' is not a version such as 3.7.16 or v3.7.16"))
        })?,
        None => recommended_version(&state.config.data_dir).await.ok_or_else(|| {
            ApiError::Validation {
                fields: HashMap::from([(
                    "version".to_owned(),
                    vec![
                        "no recommended Traefik version is known: name the version to upgrade to"
                            .to_owned(),
                    ],
                )]),
            }
        })?,
    };
    if proxy_job_in_flight(&state.db, JobKind::ProxyUpgrade, server_id.as_deref()).await? {
        return Err(ApiError::Conflict(
            "an upgrade of the proxy of this server is already queued or running".to_owned(),
        ));
    }
    let payload = ProxyUpgradeJob {
        server_id: server_id.clone(),
        version,
        data_dir: state.config.data_dir.clone(),
    };
    let job_id = proxy_ops::enqueue(&state.db, &payload, Actor::User(auth.user_id()))
        .await
        .map_err(ApiError::from)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "job_id": job_id,
            "status": "queued",
            "version": version.to_string(),
            "server_id": server_id,
        })),
    ))
}

/// What the daily check found.
#[derive(Debug, Default, Serialize, utoipa::ToSchema)]
pub struct VersionCheckReport {
    /// The servers whose proxy was compared with the recommended version.
    pub checked: usize,
    /// The servers whose outdated proxy the channels were told of.
    pub outdated: usize,
}

/// Check the proxy of every server once a day and tell the channels of one
/// that is outdated (PRX-011).
///
/// A server is told of once for a pair of its version and the recommended
/// one: the next check that finds the same pair says nothing, and a new
/// release, or an upgrade that is still behind, is told of again.
pub fn spawn_version_check(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        loop {
            match run_version_check(&state).await {
                Ok(report) => {
                    info!(
                        checked = report.checked,
                        outdated = report.outdated,
                        "the daily check of the proxy versions is done"
                    );
                }
                Err(e) => {
                    warn!(error = ?e, "the daily check of the proxy versions failed; it runs again tomorrow");
                }
            }
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    })
}

/// One run of the daily check: what it compared, and how many servers it
/// told the channels of.
///
/// # Errors
///
/// Only when the servers cannot be read. A server that cannot be reached is
/// skipped and logged, and is told of nothing.
#[instrument(skip_all)]
pub async fn run_version_check(state: &AppState) -> Result<VersionCheckReport, ApiError> {
    let Some(recommended) = recommended_version(&state.config.data_dir).await else {
        info!("no recommended Traefik version is known; the proxies are not compared with one");
        return Ok(VersionCheckReport::default());
    };
    let told_path = StdPath::new(&state.config.data_dir).join(TOLD_FILE);
    let mut told: HashMap<String, String> = std::fs::read(&told_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();

    let mut targets: Vec<(String, Option<String>, String)> =
        vec![("local".to_owned(), None, String::new())];
    for server in find_all_servers(&state.db).await? {
        targets.push((server.server_id.clone(), Some(server.server_id.clone()), server.name));
    }

    let mut report = VersionCheckReport::default();
    for (key, server_id, name) in targets {
        if proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?
            != ProxyType::Traefik
        {
            told.remove(&key);
            continue;
        }
        let ctx = match state.resolve_server(server_id.as_deref()).await {
            Ok(ctx) => ctx,
            Err(e) => {
                warn!(server = %key, error = %e, "the proxy on this server was not checked");
                continue;
            }
        };
        let found = proxy_ops::version_report(&ctx, Some(recommended)).await;
        ctx.close().await;
        report.checked += 1;
        if found.version_status != VersionStatus::Outdated {
            told.remove(&key);
            continue;
        }
        let Some(current) = found.current_version else {
            told.remove(&key);
            continue;
        };
        let pair = format!("{current} -> {recommended}");
        if told.get(&key).is_some_and(|last| last == &pair) {
            continue;
        }
        oxploy_jobs::notify_event(
            &state.db,
            NotificationEvent::ProxyOutdated,
            oxploy_notifications::fanout::proxy_outdated_message(
                &name,
                &current.to_string(),
                &recommended.to_string(),
            )
            .server(&key),
        )
        .await;
        told.insert(key, pair);
        report.outdated += 1;
    }
    if let Ok(bytes) = serde_json::to_vec(&told)
        && let Err(e) = oxploy_traefik::writer::write_raw_config(&told_path, bytes.as_slice())
    {
        warn!(path = %told_path.display(), error = %e, "what the channels were told of could not be kept; the next check tells them again");
    }
    Ok(report)
}

/// `POST /settings/proxy-version/check`: run the daily check now, and answer
/// with what it compared and how many servers it told the channels of.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/proxy-version/check",
    operation_id = "proxy_ops_check_proxy_versions",
    tag = "proxy_ops",
    responses((status = OK, body = VersionCheckReport)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn check_proxy_versions(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<VersionCheckReport>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    Ok(Json(run_version_check(&state).await?))
}

// ---------------------------------------------------------------------------
// PRX-020: every route written again from the database
// ---------------------------------------------------------------------------

/// `POST /servers/{id}/proxy/reconcile`: write every route of the server
/// again from the database, as a job.
///
/// The job writes the files of every application, of every running preview
/// and of the auth service, and makes the proxy read them again once. It
/// removes nothing. The same job runs for every server when the daemon
/// starts; the task history holds what it did.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/proxy/reconcile",
    operation_id = "proxy_ops_reconcile_server_proxy",
    tag = "proxy_ops",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn reconcile_server_proxy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server_id = server_ref(&state, &id).await?;
    let proxy_type = proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?;
    if proxy_type == ProxyType::None {
        return Err(refuse_none_proxy("write again"));
    }
    if proxy_job_in_flight(&state.db, JobKind::ProxyReconcile, server_id.as_deref()).await? {
        return Err(ApiError::Conflict(
            "a reconcile of the routes of this server is already queued or running".to_owned(),
        ));
    }
    let payload = ProxyReconcileJob {
        server_id: server_id.clone(),
        data_dir: state.config.data_dir.clone(),
        trigger: "manual".to_owned(),
    };
    let job_id = proxy_reconcile::enqueue(&state.db, &payload, Actor::User(auth.user_id()))
        .await
        .map_err(ApiError::from)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "job_id": job_id,
            "status": "queued",
            "server_id": server_id,
        })),
    ))
}

// ---------------------------------------------------------------------------
// PRX-012: the routers and services of the Traefik API
// ---------------------------------------------------------------------------

/// `GET /servers/{id}/proxy/overview`: the routers and services the proxy of
/// a server holds, read from its API.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/proxy/overview",
    operation_id = "proxy_ops_get_server_proxy_overview",
    tag = "proxy_ops",
    params(("id" = String, Path)),
    responses((status = OK, body = ProxyOverview)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_server_proxy_overview(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProxyOverview>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let server_id = server_ref(&state, &id).await?;
    let proxy_type = proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?;
    if proxy_type != ProxyType::Traefik {
        return Err(refuse_other_proxy(proxy_type));
    }
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let found = proxy_ops::overview(&ctx).await;
    ctx.close().await;
    Ok(Json(found.map_err(ApiError::Upstream)?))
}

// ---------------------------------------------------------------------------
// PRX-013: the host port of the panel
// ---------------------------------------------------------------------------

/// The host port a container publishes `container_port` on.
fn published_port(inspect: &ContainerInspectResponse, container_port: u16) -> Option<u16> {
    inspect
        .host_config
        .as_ref()?
        .port_bindings
        .as_ref()?
        .get(&format!("{container_port}/tcp"))?
        .as_ref()?
        .first()?
        .host_port
        .as_deref()
        .and_then(|port| port.parse().ok())
}

/// The hostname and the port of the `Host` header of a request, or of the
/// domain saved for the panel. The port is `None` when none is written.
fn split_host(text: &str) -> (String, Option<u16>) {
    let authority = text.split_once("://").map_or(text, |(_, rest)| rest);
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    let (hostname, port) = match (authority.find(']'), authority.rfind(':')) {
        (Some(end), _) if authority.starts_with('[') => {
            (&authority[..=end], authority[end + 1..].strip_prefix(':'))
        }
        (_, Some(colon)) => (&authority[..colon], Some(&authority[colon + 1..])),
        _ => (authority, None),
    };
    (hostname.trim_end_matches('.').to_owned(), port.and_then(|port| port.parse().ok()))
}

fn remembered_panel_port(data_dir: &str) -> Option<u16> {
    let raw = std::fs::read_to_string(StdPath::new(data_dir).join(PANEL_PORT_FILE)).ok()?;
    raw.lines().filter_map(|line| line.split_once('=')).find_map(|(key, value)| {
        (key.trim() == "OXPLOY_PANEL_PORT").then(|| value.trim().parse().ok()).flatten()
    })
}

/// The container this server runs in: the one whose `OXPLOY_SECRET` is this
/// server's, else the one the hostname names, as the daemon names a container
/// it had no hostname for after the start of its ID.
///
/// # Errors
///
/// When the daemon cannot be asked, or when the container cannot be told from
/// the others.
pub(crate) async fn own_container(state: &AppState) -> Result<ContainerInspectResponse, ApiError> {
    let ctx = state.resolve_server(None).await?;
    let found = async {
        let secret = std::env::var("OXPLOY_SECRET")
            .ok()
            .map(|value| format!("OXPLOY_SECRET={value}"));
        let mut mine = Vec::new();
        for summary in ctx.docker().list_containers().await? {
            let Some(id) = summary.id.as_deref() else { continue };
            let Ok(inspect) = ctx.docker().inspect_container(id).await else {
                continue;
            };
            let ours = secret.as_ref().is_some_and(|secret| {
                inspect
                    .config
                    .as_ref()
                    .and_then(|config| config.env.as_ref())
                    .is_some_and(|env| env.iter().any(|entry| entry == secret))
            });
            if ours {
                mine.push(inspect);
            }
        }
        if let [only] = mine.as_slice() {
            return Ok(only.clone());
        }
        let hostname = std::fs::read_to_string("/etc/hostname").map_or_else(
            |_| std::env::var("HOSTNAME").unwrap_or_default(),
            |file| file.trim().to_owned(),
        );
        if hostname.len() == 12
            && hostname.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(inspect) = ctx.docker().inspect_container(&hostname).await
        {
            return Ok(inspect);
        }
        Err(ApiError::Validation {
            fields: HashMap::from([(
                "panel_port".to_owned(),
                vec!["the panel could not tell its own container from the others on this host; change the published port of the container yourself".to_owned()],
            )]),
        })
    }
    .await;
    ctx.close().await;
    found
}

/// Whether the panel's port is published, and whether this request came in
/// through the domain saved for it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PanelPortStatus {
    /// Whether the panel's port is published on the host.
    pub enabled: bool,
    /// The host port it is published on, when it is.
    pub port: Option<u16>,
    /// The port the panel listens on inside its container.
    pub container_port: u16,
    /// The hostname saved as the panel's domain, when one is saved.
    pub panel_host: Option<String>,
    /// Whether this request came in through that domain, and not through the
    /// published port: only then can the port be closed.
    pub accessed_via_panel_host: bool,
    /// The host port the panel is published on again when it is opened.
    pub reopen_port: u16,
    /// The command on the host that opens the port again when the panel
    /// cannot be reached.
    pub recovery_command: Option<String>,
    /// Why the container of the panel could not be read, when it could not.
    pub error: Option<String>,
}

/// `GET /settings/panel-port`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/panel-port",
    operation_id = "proxy_ops_get_panel_port",
    tag = "proxy_ops",
    responses((status = OK, body = PanelPortStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_panel_port(
    auth: AuthUser,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PanelPortStatus>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let settings = find_web_server_settings(&state.db, "default").await?;
    let panel_host = settings
        .as_ref()
        .and_then(|s| s.host.as_deref())
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .map(|host| split_host(host).0);
    let reopen_port = remembered_panel_port(&state.config.data_dir).unwrap_or(PANEL_CONTAINER_PORT);
    let mut status = PanelPortStatus {
        enabled: false,
        port: None,
        container_port: PANEL_CONTAINER_PORT,
        accessed_via_panel_host: false,
        reopen_port,
        recovery_command: None,
        error: None,
        panel_host,
    };
    match own_container(&state).await {
        Ok(inspect) => {
            status.port = published_port(&inspect, PANEL_CONTAINER_PORT);
            status.enabled = status.port.is_some();
            status.accessed_via_panel_host = came_through_panel_host(&headers, &status);
            status.recovery_command = Some(recovery_command(&inspect, status.reopen_port));
        }
        Err(e) => {
            warn!(error = ?e, "the container of the panel could not be read");
            status.error = Some(format!("{e:?}"));
        }
    }
    Ok(Json(status))
}

fn came_through_panel_host(headers: &HeaderMap, status: &PanelPortStatus) -> bool {
    let Some(request_host) =
        headers.get(axum::http::header::HOST).and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let (hostname, port) = split_host(request_host);
    let Some(panel_host) = status.panel_host.as_deref() else {
        return false;
    };
    // A request on the port the panel publishes did not come through the proxy.
    hostname.eq_ignore_ascii_case(panel_host) && port != status.port
}

/// The command on the host that publishes the panel's port again: the same
/// one-off container the panel starts, written out.
fn recovery_command(inspect: &ContainerInspectResponse, port: u16) -> String {
    let image = inspect
        .config
        .as_ref()
        .and_then(|config| config.image.as_deref())
        .unwrap_or("ghcr.io/hmziqrs/oxploy:latest");
    let id = inspect.id.as_deref().unwrap_or_default();
    format!(
        "docker run --rm -v /var/run/docker.sock:/var/run/docker.sock --entrypoint /usr/local/bin/oxploy {image} panel-port --container {id} --container-port {PANEL_CONTAINER_PORT} --port {port}"
    )
}

/// Request body for publishing, or stop publishing, the panel's port.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PanelPortRequest {
    /// `true` publishes the port, `false` closes it.
    pub enabled: bool,
}

/// What toggling the panel's port did.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PanelPortChange {
    /// Whether the panel's port is published from now on.
    pub enabled: bool,
    /// The host port it is published on, when it is.
    pub port: Option<u16>,
    /// False when the port was already as asked.
    pub changed: bool,
    /// What happens next.
    pub message: String,
}

/// `POST /settings/panel-port`: publish the panel's port, or close it.
///
/// The port is closed only when this request came in through the domain saved
/// for the panel: a session that depends on the port cannot close it, so
/// nobody locks themselves out. The panel cannot recreate the container it
/// runs in, so a one-off container made from the panel's own image does it
/// once this request is answered, and puts the previous container back when
/// the new one does not come up.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/panel-port",
    operation_id = "proxy_ops_set_panel_port",
    tag = "proxy_ops",
    request_body = PanelPortRequest,
    responses((status = OK, body = PanelPortChange)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_panel_port(
    auth: AuthUser,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<PanelPortRequest>,
) -> Result<(StatusCode, Json<PanelPortChange>), ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let inspect = own_container(&state).await?;
    let settings = find_web_server_settings(&state.db, "default").await?;
    let panel_host = settings
        .as_ref()
        .and_then(|s| s.host.as_deref())
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .map(|host| split_host(host).0);
    let current = PanelPortStatus {
        enabled: false,
        port: published_port(&inspect, PANEL_CONTAINER_PORT),
        container_port: PANEL_CONTAINER_PORT,
        panel_host,
        accessed_via_panel_host: false,
        reopen_port: remembered_panel_port(&state.config.data_dir).unwrap_or(PANEL_CONTAINER_PORT),
        recovery_command: None,
        error: None,
    };

    let port = if body.enabled {
        Some(current.reopen_port)
    } else {
        let Some(panel_host) = current.panel_host.as_deref() else {
            return Err(ApiError::Validation {
                fields: HashMap::from([(
                    "enabled".to_owned(),
                    vec!["save a domain for the panel before you close its port: without one there is no way back in".to_owned()],
                )]),
            });
        };
        if !came_through_panel_host(&headers, &current) {
            return Err(ApiError::Validation {
                fields: HashMap::from([(
                    "enabled".to_owned(),
                    vec![format!(
                        "the port is closed only from a session that does not depend on it: open the panel through {panel_host} and close it from there"
                    )],
                )]),
            });
        }
        None
    };
    if port == current.port {
        let already = if body.enabled { "published" } else { "closed" };
        return Ok((
            StatusCode::OK,
            Json(PanelPortChange {
                enabled: body.enabled,
                port: current.port,
                changed: false,
                message: format!("the panel's port is already {already}"),
            }),
        ));
    }

    let remembered = StdPath::new(&state.config.data_dir).join(PANEL_PORT_FILE);
    let record = current.port.or(port).unwrap_or(PANEL_CONTAINER_PORT).to_string();
    oxploy_traefik::writer::write_raw_config(
        &remembered,
        format!("OXPLOY_PANEL_PORT={record}\n").as_bytes(),
    )
    .map_err(|e| ApiError::Internal(format!("the panel's port could not be recorded: {e}")))?;
    start_panel_port_helper(&state, &inspect, port).await?;

    let message = match port {
        Some(port) => {
            format!("the panel restarts in a few seconds with its port published on {port}")
        }
        None => format!(
            "the panel restarts in a few seconds without its port; it stays reachable through {}",
            current.panel_host.as_deref().unwrap_or("its domain")
        ),
    };
    Ok((
        StatusCode::ACCEPTED,
        Json(PanelPortChange { enabled: body.enabled, port, changed: true, message }),
    ))
}

/// Start the one-off container that recreates the panel's container with
/// `host_port` published for its port, or with none when it is `None`.
async fn start_panel_port_helper(
    state: &AppState,
    panel: &ContainerInspectResponse,
    host_port: Option<u16>,
) -> Result<(), ApiError> {
    let id = panel.id.clone().ok_or_else(|| {
        ApiError::Internal("the daemon said nothing about the container of the panel".to_owned())
    })?;
    let image = panel.image.clone().ok_or_else(|| {
        ApiError::Internal("the daemon said nothing about the image of the panel".to_owned())
    })?;
    let socket = panel
        .host_config
        .as_ref()
        .and_then(|host| host.binds.as_ref())
        .and_then(|binds| {
            binds.iter().find(|bind| {
                bind.split_once(':')
                    .is_some_and(|(_, target)| target.starts_with("/var/run/docker.sock"))
            })
        })
        .cloned()
        .unwrap_or_else(|| "/var/run/docker.sock:/var/run/docker.sock".to_owned());
    let mut cmd = vec![
        "panel-port".to_owned(),
        "--container".to_owned(),
        id,
        "--container-port".to_owned(),
        PANEL_CONTAINER_PORT.to_string(),
    ];
    match host_port {
        Some(port) => {
            cmd.push("--port".to_owned());
            cmd.push(port.to_string());
        }
        None => cmd.push("--close".to_owned()),
    }
    let body = ContainerCreateBody {
        image: Some(image),
        entrypoint: Some(vec!["/usr/local/bin/oxploy".to_owned()]),
        cmd: Some(cmd),
        env: std::env::var("DOCKER_HOST").ok().map(|host| vec![format!("DOCKER_HOST={host}")]),
        labels: Some(HashMap::from([("com.oxploy.purpose".to_owned(), "panel-port".to_owned())])),
        host_config: Some(HostConfig {
            binds: Some(vec![socket]),
            auto_remove: Some(true),
            restart_policy: Some(RestartPolicy::default()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let ctx = state.resolve_server(None).await?;
    let started = ctx
        .docker()
        .create_and_start_container_body(&format!("oxploy-panel-port-{}", ulid::Ulid::new()), body)
        .await;
    ctx.close().await;
    started.map(|_| ()).map_err(|e| {
        ApiError::Internal(format!(
            "the one-off container that changes the panel's port could not be started: {e}"
        ))
    })
}
