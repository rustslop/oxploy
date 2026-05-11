//! Rollback management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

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
pub async fn list_rollbacks(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<RollbackResponse>>, ApiError> {
    let rollbacks = oxploy_infra::db::services::infra::find_all_rollbacks(&state.db).await?;
    Ok(Json(rollbacks.into_iter().map(RollbackResponse::from).collect()))
}

/// Request body for creating a rollback.
#[derive(Debug, Deserialize)]
pub struct CreateRollbackRequest {
    pub deployment_id: String,
    pub version: Option<i32>,
    pub image: Option<String>,
}

/// Create a new rollback.
pub async fn create_rollback(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRollbackRequest>,
) -> Result<Json<RollbackResponse>, ApiError> {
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
pub async fn get_rollback(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RollbackResponse>, ApiError> {
    let rollback = oxploy_infra::db::services::infra::find_rollback_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("rollback {id} not found")))?;
    Ok(Json(RollbackResponse::from(rollback)))
}

/// Delete a rollback by ID.
pub async fn delete_rollback(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_rollback(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Restore a rollback by ID.
pub async fn restore_rollback(
    _auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: full restore logic requires deployment queue integration.
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "endpoint registered",
        "rollback_id": id,
    })))
}
