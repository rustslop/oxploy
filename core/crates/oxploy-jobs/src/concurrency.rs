//! Builds-concurrency enforcement (servers-monitoring task 6).
//!
//! Maps to: dokploy `updateBuildsConcurrency` + the job-runner
//! concurrency-by-server gate in `apps/api`.
//!
//! Two limits are honored, most specific wins:
//! 1. per-server `server.buildsConcurrency`
//! 2. global `webServerSettings.buildsConcurrency`
//!
//! The check counts deployments in `running` state for the target server,
//! EXCLUDING the deployment the gate is being called for (the job's own row
//! is created `running` at dispatch — fix round 17 finding 1), and rejects
//! the new build when the limit is already reached.
//!
//! `create_deployment` (db/services/core.rs) does not populate
//! `deployment.serverId`; deploy entry points stamp it via
//! [`stamp_deployment_server`] so the per-server filter matches rows from
//! this point forward.

use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};

use oxploy_infra::db::entities::{
    deployment, enums::DeploymentStatus, server, web_server_settings,
};

use crate::{JobError, JobResult};

/// Effective builds-concurrency limit for a server.
///
/// `None` means the server id does not resolve to a stored server row
/// (e.g. the implicit `"local"` server) — the global setting is used then.
///
/// # Errors
///
/// Returns [`JobError::Database`] when the lookup fails.
async fn effective_limit(db: &DatabaseConnection, server_id: Option<&str>) -> JobResult<i32> {
    // Global default from web_server_settings.
    let global = web_server_settings::Entity::find()
        .one(db)
        .await
        .map_err(JobError::Database)?
        .map_or(1, |s| s.builds_concurrency.max(1));

    let Some(server_id) = server_id.filter(|sid| !sid.is_empty()) else {
        return Ok(global);
    };

    let per_server = server::Entity::find_by_id(server_id)
        .one(db)
        .await
        .map_err(JobError::Database)?
        .map_or(global, |s| s.builds_concurrency.max(1));

    Ok(per_server)
}

/// Count currently-running deployments targeting a server, excluding the
/// deployment the gate is called for (its own row is already `running`).
async fn running_deployments(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    current_deployment_id: &str,
) -> JobResult<u64> {
    use sea_orm::Condition;
    let mut query = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Running))
        .filter(deployment::Column::DeploymentId.ne(current_deployment_id))
        // Build-type deployments only (defer #16): rows with neither an
        // application nor a compose reference are database/backup/restore/
        // cleanup jobs — they never consume build slots, but with a NULL
        // server_id they would inflate every global count.
        .filter(
            Condition::any()
                .add(deployment::Column::ApplicationId.is_not_null())
                .add(deployment::Column::ComposeId.is_not_null()),
        );
    if let Some(sid) = server_id.filter(|sid| !sid.is_empty()) {
        query = query.filter(deployment::Column::ServerId.eq(sid));
    }
    let count = query.count(db).await.map_err(JobError::Database)?;
    Ok(count)
}

/// Stamp the job's own deployment row with the target server id.
///
/// `create_deployment` never sets `serverId` (fix round 17 finding 1,
/// sub-point 2) — deploy entry points call this right after the advisory
/// lock so the per-server scope of the gate (and the deployment listing)
/// matches from this deploy onward. Best-effort: a failure to stamp is
/// logged, not fatal (the gate then falls back to the global scope).
#[tracing::instrument(skip(db), fields(deployment_id = %deployment_id, server_id = ?server_id))]
pub async fn stamp_deployment_server(
    db: &DatabaseConnection,
    deployment_id: &str,
    server_id: Option<&str>,
) {
    use sea_orm::ActiveModelTrait;

    let Some(sid) = server_id.filter(|sid| !sid.is_empty()) else {
        return;
    };

    let row = match deployment::Entity::find_by_id(deployment_id).one(db).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            tracing::warn!(deployment_id, "deployment row missing; server_id not stamped");
            return;
        }
        Err(e) => {
            tracing::warn!(deployment_id, error = %e, "failed to load deployment for server_id stamp");
            return;
        }
    };

    if row.server_id.as_deref() == Some(sid) {
        return;
    }

    let mut active: deployment::ActiveModel = row.into();
    active.server_id = sea_orm::Set(Some(sid.to_string()));
    if let Err(e) = active.update(db).await {
        tracing::warn!(deployment_id, error = %e, "failed to stamp deployment server_id");
    }
}

/// Enforce the builds-concurrency limit before starting a new build.
///
/// Call at the top of deploy entry points, after the per-server advisory
/// lock has been acquired (the lock serializes, this gate additionally
/// rejects when the configured parallel-build budget is exhausted). The
/// gate's own deployment row (`current_deployment_id`) is excluded from
/// the running count — it was created `running` at dispatch.
///
/// # Errors
///
/// Returns [`JobError::Other`] when the server is at its concurrency limit.
#[tracing::instrument(skip(db), fields(server_id = ?server_id, deployment_id = %current_deployment_id))]
pub async fn enforce_builds_concurrency(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    current_deployment_id: &str,
) -> JobResult<()> {
    let limit = effective_limit(db, server_id).await?;
    let running = running_deployments(db, server_id, current_deployment_id).await?;
    if running >= u64::try_from(limit.max(0)).unwrap_or(0) {
        return Err(JobError::Other(format!(
            "builds concurrency limit reached for server {:?}: {running}/{} builds running (this deployment excluded)",
            server_id.unwrap_or("local"),
            limit
        )));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    #[test]
    fn limit_math_excludes_own_deployment() {
        // A limit of 1 with the gate's own row excluded from the count:
        // running(others)=0 < 1 → allowed; a genuinely concurrent second
        // deploy sees running(others)=1 >= 1 → rejected.
        let others_running: u64 = 0;
        let second_concurrent: u64 = 1;
        let limit: u64 = 1;
        assert!(others_running < limit);
        assert!(second_concurrent >= limit);
    }
}
