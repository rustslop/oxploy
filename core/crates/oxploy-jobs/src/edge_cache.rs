//! Asset-cache purge on deploy (P25.S04, EDG-009).
//!
//! When a deployment finishes, the project's asset cache is purged by
//! bumping its version: the forward-auth hook reads the version per
//! request and answers static assets with it (`X-Oxploy-Cache-Version`),
//! so a purge is visible to every cache that keys on it, exactly like
//! the manual purge endpoint. Off unless the project enabled the cache.

use oxploy_infra::db::entities::{application, deployment, edge_hit, edge_settings, environment};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, Set,
};
use tracing::warn;

/// Purge the asset cache of the project a finished deployment belongs
/// to. Best effort by contract: any failure is logged by the caller and
/// never fails the deployment that already succeeded.
///
/// # Errors
///
/// [`DbErr`] when the rows cannot be read or written.
pub async fn purge_after_deploy<C: ConnectionTrait>(
    db: &C,
    deployment_id: &str,
) -> Result<(), DbErr> {
    let Some(deployment) = deployment::Entity::find_by_id(deployment_id.to_owned()).one(db).await?
    else {
        return Ok(());
    };
    let Some(application_id) = deployment.application_id.clone() else { return Ok(()) };
    let Some(app) = application::Entity::find_by_id(application_id).one(db).await? else {
        return Ok(());
    };
    let Some(env) = environment::Entity::find_by_id(app.environment_id).one(db).await? else {
        return Ok(());
    };
    let Some(settings) = edge_settings::Entity::find()
        .filter(edge_settings::Column::ProjectId.eq(env.project_id.clone()))
        .one(db)
        .await?
    else {
        return Ok(());
    };
    if !settings.cache_enabled {
        return Ok(());
    }
    let version = settings.cache_version + 1;
    let mut active: edge_settings::ActiveModel = settings.into();
    active.cache_version = Set(version);
    active.updated_at = Set(chrono::Utc::now().to_rfc3339());
    active.update(db).await?;
    let hit = edge_hit::ActiveModel {
        edge_hit_id: Set(ulid::Ulid::new().to_string()),
        project_id: Set(Some(env.project_id.clone())),
        application_id: Set(deployment.application_id.clone()),
        kind: Set("cache_purge".to_owned()),
        name: Set(format!("version {version} (on deploy)")),
        host: Set(None),
        path: Set(None),
        client_ip: Set(None),
        decision: Set("purged".to_owned()),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
    };
    if let Err(error) = hit.insert(db).await {
        warn!(error = %error, "a cache purge on deploy could not be recorded");
    }
    Ok(())
}
