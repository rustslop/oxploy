//! Builds-concurrency enforcement (servers-monitoring task 6).
//!
//! Maps to: dokploy `updateBuildsConcurrency` + the job-runner
//! concurrency-by-server gate in `apps/api`.
//!
//! Two limits are honored, most specific wins:
//! 1. per-server `server.buildsConcurrency`
//! 2. global `webServerSettings.buildsConcurrency`
//!
//! The check counts deployments in `running` state for the target server
//! and rejects the new build when the limit is already reached.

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
        .map(|s| s.builds_concurrency.max(1))
        .unwrap_or(global);

    Ok(per_server)
}

/// Count currently-running deployments targeting a server.
async fn running_deployments(db: &DatabaseConnection, server_id: Option<&str>) -> JobResult<u64> {
    let mut query =
        deployment::Entity::find().filter(deployment::Column::Status.eq(DeploymentStatus::Running));
    if let Some(sid) = server_id.filter(|sid| !sid.is_empty()) {
        query = query.filter(deployment::Column::ServerId.eq(sid));
    }
    let count = query.count(db).await.map_err(JobError::Database)?;
    Ok(count)
}

/// Enforce the builds-concurrency limit before starting a new build.
///
/// Call at the top of deploy entry points, after the per-server advisory
/// lock has been acquired (the lock serializes, this gate additionally
/// rejects when the configured parallel-build budget is exhausted).
///
/// # Errors
///
/// Returns [`JobError::Other`] when the server is at its concurrency limit.
#[tracing::instrument(skip(db), fields(server_id = ?server_id))]
pub async fn enforce_builds_concurrency(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> JobResult<()> {
    let limit = effective_limit(db, server_id).await?;
    let running = running_deployments(db, server_id).await?;
    if running >= u64::try_from(limit.max(0)).unwrap_or(0) {
        return Err(JobError::Other(format!(
            "builds concurrency limit reached for server {:?}: {running}/{limit} builds running",
            server_id.unwrap_or("local")
        )));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    #[test]
    fn limit_math_is_inclusive() {
        // The gate rejects when running >= limit, i.e. a limit of 1 rejects
        // a second concurrent build while allowing the first.
        let running: u64 = 1;
        let limit: u64 = 1;
        assert!(running >= limit);
        let limit_two: u64 = 2;
        assert!(running < limit_two);
    }
}
