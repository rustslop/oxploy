//! Scale-to-zero tick (P21.S06, MSH-012): stop idle applications.
//!
//! Every minute the scheduler runs this over the enabled scale-to-zero
//! configs: an application idle past its timeout (its activator registry
//! state, which the activator proxy feeds on every request) is stopped on
//! its server and marked asleep, so the next request wakes it through the
//! activator. The same stop is available on demand as
//! POST /applications/{id}/scale-to-zero/tick.

use oxploy_domain::mesh::ScaleToZeroConfig;
use oxploy_infra::db::entities::{app_scale_config, application};
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::ServerContext;
use oxploy_infra::server::activator::ActivatorRegistry;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use tracing::{instrument, warn};

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Stop one application on its server: scale its Swarm service to zero, or
/// stop the standalone container(s) of its name.
async fn stop_application(ctx: &ServerContext, app: &application::Model) -> Result<(), String> {
    let service_name = oxploy_infra::docker::swarm_service_name(&app.app_name);
    if ctx.docker().inspect_service(&service_name).await.is_ok() {
        return ctx.docker().scale_service(&service_name, 0).await.map_err(|e| e.to_string());
    }
    let script =
        format!("docker ps -q --filter name={} | xargs -r docker stop", shell_quote(&app.app_name));
    let out = ctx.executor().exec(&script).await.map_err(|e| e.to_string())?;
    if out.exit_code != 0 {
        return Err(format!("docker stop failed (exit {}): {}", out.exit_code, out.stderr.trim()));
    }
    Ok(())
}

/// One tick over every enabled config. Returns how many were stopped.
///
/// # Errors
///
/// Never: a failing application is warned and skipped, because one bad
/// config must not stop the tick for the rest.
#[instrument(skip(db))]
pub async fn run_tick(db: &DatabaseConnection) -> usize {
    let rows = match app_scale_config::Entity::find()
        .filter(app_scale_config::Column::Enabled.eq(true))
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "the scale-to-zero tick could not read its configs");
            return 0;
        }
    };
    let registry = ActivatorRegistry::shared();
    let now = chrono::Utc::now().timestamp();
    let mut stopped = 0usize;
    for row in &rows {
        let Some(app) =
            application::Entity::find_by_id(&row.application_id).one(db).await.ok().flatten()
        else {
            continue;
        };
        let config = ScaleToZeroConfig {
            idle_timeout_secs: row.idle_timeout_secs,
            max_waiting: usize::try_from(row.max_waiting).unwrap_or(20),
            wake_timeout_secs: row.wake_timeout_secs,
        };
        if !registry.idle_due(&app.application_id, &config, now) {
            continue;
        }
        let ctx = match ServerContext::resolve(db, app.server_id.as_deref()).await {
            Ok(ctx) => ctx,
            Err(e) => {
                warn!(application_id = %app.application_id, error = %e, "scale-to-zero could not reach the server");
                continue;
            }
        };
        let outcome = stop_application(&ctx, &app).await;
        ctx.close().await;
        match outcome {
            Ok(()) => {
                registry.mark_asleep(&app.application_id);
                stopped += 1;
            }
            Err(reason) => {
                warn!(application_id = %app.application_id, reason, "scale-to-zero could not stop the application");
            }
        }
    }
    stopped
}
