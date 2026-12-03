//! Per-server build concurrency and deployment queue limits (JOB-004, JOB-005).
//!
//! Two limits govern build jobs (`deploy`, `compose_deploy` and the `build`
//! of a build resource, which is a build on a server like the others) on each
//! server, with the per-server value overriding the global default in
//! `web_server_settings`:
//!
//! 1. `builds_concurrency` (default [`DEFAULT_BUILDS_CONCURRENCY`]): enforced
//!    inside [`crate::queue::claim`]. A queued build job waits in `queued`
//!    until active builds (`running` or `cancel_requested`) on its server drop
//!    below the limit; it is never rejected for concurrency.
//! 2. `deployment_queue_limit` (default [`DEFAULT_DEPLOYMENT_QUEUE_LIMIT`]):
//!    enforced inside [`crate::queue::enqueue`]. Trying to enqueue a build job
//!    past the server's queued limit returns [`crate::queue::QueueError::QueueFull`],
//!    which the API maps to HTTP `429` problem+json.
//!
//! Non-build jobs (backups, restores, cleanups) neither consume build slots nor
//! count against `deployment_queue_limit`.

use sea_orm::{ConnectionTrait, DatabaseConnection, EntityTrait, QueryOrder};

use oxploy_infra::db::entities::{deployment, enums::JobKind, server, web_server_settings};

/// Fallback `builds_concurrency` when neither `server` nor `web_server_settings`
/// defines one.
pub const DEFAULT_BUILDS_CONCURRENCY: i32 = 1;

/// Fallback `deployment_queue_limit` when neither `server` nor
/// `web_server_settings` defines one (matches Coolify's default of 25).
pub const DEFAULT_DEPLOYMENT_QUEUE_LIMIT: i32 = 25;

/// SQL `WHERE` predicate appended to [`crate::queue::claim`]'s `SELECT ... FOR
/// UPDATE SKIP LOCKED` query so a build job is claimable only when active
/// builds on its server are below the server's effective `builds_concurrency`
/// (falling back to `web_server_settings`, then `1`).
pub(crate) const BUILD_CONCURRENCY_CLAIM_FILTER_SQL: &str = r#"
(
    "job"."kind" NOT IN ('deploy'::"job_kind", 'compose_deploy'::"job_kind", 'build'::"job_kind")
    OR (
        SELECT COUNT(*)
        FROM "job" AS "active"
        WHERE "active"."status" IN ('running'::"job_status", 'cancel_requested'::"job_status")
          AND "active"."kind" IN ('deploy'::"job_kind", 'compose_deploy'::"job_kind", 'build'::"job_kind")
          AND "active"."server_id" IS NOT DISTINCT FROM "job"."server_id"
    ) < COALESCE(
        (
            SELECT GREATEST("s"."buildsConcurrency", 1)
            FROM "server" AS "s"
            WHERE "s"."serverId" = "job"."server_id"
        ),
        (
            SELECT GREATEST("w"."buildsConcurrency", 1)
            FROM "web_server_settings" AS "w"
            ORDER BY ("w"."id" <> 'default'), "w"."id"
            LIMIT 1
        ),
        1
    )
)
"#;

/// Whether a job kind consumes a server build slot and counts toward
/// `deployment_queue_limit`.
#[must_use]
pub const fn is_build_kind(kind: JobKind) -> bool {
    matches!(kind, JobKind::Deploy | JobKind::ComposeDeploy | JobKind::Build)
}

async fn load_global_settings<C: ConnectionTrait>(
    db: &C,
) -> Result<Option<web_server_settings::Model>, sea_orm::DbErr> {
    if let Some(default_row) = web_server_settings::Entity::find_by_id("default").one(db).await? {
        return Ok(Some(default_row));
    }
    web_server_settings::Entity::find().order_by_asc(web_server_settings::Column::Id).one(db).await
}

/// Effective `builds_concurrency` limit for `server_id`.
///
/// Uses `server.builds_concurrency` when `server_id` resolves to a stored
/// server row, otherwise falls back to `web_server_settings.builds_concurrency`,
/// and finally [`DEFAULT_BUILDS_CONCURRENCY`]. Always returns at least `1`.
///
/// # Errors
///
/// Returns [`sea_orm::DbErr`] when the lookup fails.
#[tracing::instrument(skip(db), fields(server_id = ?server_id))]
pub async fn effective_builds_concurrency<C: ConnectionTrait>(
    db: &C,
    server_id: Option<&str>,
) -> Result<i32, sea_orm::DbErr> {
    if let Some(sid) = server_id.filter(|sid| !sid.is_empty())
        && let Some(row) = server::Entity::find_by_id(sid).one(db).await?
    {
        return Ok(row.builds_concurrency.max(1));
    }

    let global = load_global_settings(db)
        .await?
        .map_or(DEFAULT_BUILDS_CONCURRENCY, |s| s.builds_concurrency.max(1));
    Ok(global)
}

/// Effective `deployment_queue_limit` for `server_id`.
///
/// Uses `server.deployment_queue_limit` when `server_id` resolves to a stored
/// server row, otherwise falls back to
/// `web_server_settings.deployment_queue_limit`, and finally
/// [`DEFAULT_DEPLOYMENT_QUEUE_LIMIT`]. Always returns at least `1`.
///
/// # Errors
///
/// Returns [`sea_orm::DbErr`] when the lookup fails.
#[tracing::instrument(skip(db), fields(server_id = ?server_id))]
pub async fn effective_queue_limit<C: ConnectionTrait>(
    db: &C,
    server_id: Option<&str>,
) -> Result<i32, sea_orm::DbErr> {
    if let Some(sid) = server_id.filter(|sid| !sid.is_empty())
        && let Some(row) = server::Entity::find_by_id(sid).one(db).await?
    {
        return Ok(row.deployment_queue_limit.max(1));
    }

    let global = load_global_settings(db)
        .await?
        .map_or(DEFAULT_DEPLOYMENT_QUEUE_LIMIT, |s| s.deployment_queue_limit.max(1));
    Ok(global)
}

/// Stamp the job's own deployment row with the target server id.
///
/// `create_deployment` leaves `deployment.serverId` unset; deploy entry points
/// call this so deployment listings reflect the target server. Best-effort: a
/// failure to stamp is logged, not fatal.
#[tracing::instrument(skip(db), fields(deployment_id = %deployment_id, server_id = ?server_id))]
pub async fn stamp_deployment_server(
    db: &DatabaseConnection,
    deployment_id: &str,
    server_id: Option<&str>,
) {
    use sea_orm::ActiveModelTrait;

    let Some(sid) = server_id.filter(|sid| !oxploy_infra::server::is_local_server_id(Some(sid)))
    else {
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
