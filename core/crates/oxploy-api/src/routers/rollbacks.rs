//! Rollback management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for rollback resources.
#[derive(Debug, Serialize)]
pub struct RollbackResponse {
    pub id: String,
    pub deployment_id: String,
    pub version: Option<i32>,
    pub image: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::rollback::Model> for RollbackResponse {
    fn from(m: oxploy_infra::db::entities::rollback::Model) -> Self {
        Self {
            id: m.rollback_id,
            deployment_id: m.deployment_id,
            version: m.version,
            image: m.image,
            created_at: m.created_at,
        }
    }
}

/// List rollbacks by deployment ID.
#[instrument(skip_all)]
pub async fn list_rollbacks(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<RollbackResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::rollback::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<RollbackResponse> =
        result.data.into_iter().map(RollbackResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a rollback.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateRollbackRequest {
    #[garde(length(min = 1, max = 255))]
    pub deployment_id: String,
    #[garde(skip)]
    pub version: Option<i32>,
    #[garde(length(max = 1000))]
    pub image: Option<String>,
}

/// Create a new rollback.
#[instrument(skip_all)]
pub async fn create_rollback(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRollbackRequest>,
) -> Result<Json<RollbackResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    let rollback = oxploy_infra::db::services::infra::create_rollback(
        &state.db,
        body.deployment_id,
        body.version,
        body.image,
        None,
    )
    .await?;

    Ok(Json(RollbackResponse::from(rollback)))
}

/// Get a rollback by ID.
#[instrument(skip_all)]
pub async fn get_rollback(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RollbackResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let rollback = oxploy_infra::db::services::infra::find_rollback_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("rollback {id} not found")))?;
    Ok(Json(RollbackResponse::from(rollback)))
}

/// Delete a rollback by ID.
#[instrument(skip_all)]
pub async fn delete_rollback(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::infra::delete_rollback(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Restore a rollback by ID.
///
/// Looks up the rollback record, validates that it has image information,
/// then creates a new deployment record that will re-deploy the saved image.
/// The actual container deployment is handled by the deployment queue.
#[instrument(skip_all)]
pub async fn restore_rollback(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    // Fetch the rollback record
    let rollback = oxploy_infra::db::services::infra::find_rollback_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("rollback {id} not found")))?;

    // Validate that the rollback has an image to restore to
    let image = rollback.image.as_ref().ok_or_else(|| {
        ApiError::BadRequest(format!("rollback {id} has no associated image; cannot restore"))
    })?;

    // Create a new deployment record for the rollback
    let title = format!(
        "Rollback to v{} (image: {})",
        rollback.version.map(|v| v.to_string()).unwrap_or_else(|| "?".to_string()),
        image,
    );

    let log_path = format!("/var/log/oxploy/deployments/{}.log", ulid::Ulid::new());

    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        title.clone(),
        log_path,
        None,
        None,
    )
    .await?;

    tracing::info!(
        rollback_id = %id,
        deployment_id = %deployment.deployment_id,
        image = %image,
        title = %title,
        "rollback restore: deployment record created"
    );

    Ok(Json(serde_json::json!({
        "status": "ok",
        "rollback_id": id,
        "deployment_id": deployment.deployment_id,
        "image": image,
        "message": "Deployment record created for rollback. Queue processing will deploy the saved image.",
    })))
}
