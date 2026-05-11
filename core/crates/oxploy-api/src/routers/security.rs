//! Basic-auth security entry endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for security resources.
#[derive(Debug, Serialize)]
pub struct SecurityResponse {
    pub id: String,
    pub username: String,
    pub created_at: String,
    pub application_id: String,
}

impl From<oxploy_infra::db::entities::security::Model> for SecurityResponse {
    fn from(m: oxploy_infra::db::entities::security::Model) -> Self {
        Self {
            id: m.security_id,
            username: m.username,
            created_at: m.created_at,
            application_id: m.application_id,
        }
    }
}

/// List all security entries.
pub async fn list_security(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<SecurityResponse>>, ApiError> {
    let items = oxploy_infra::db::services::infra::find_securities_by_application(&state.db, "")
        .await?;
    Ok(Json(items.into_iter().map(SecurityResponse::from).collect()))
}

/// Request body for creating a security entry.
#[derive(Debug, Deserialize)]
pub struct CreateSecurityRequest {
    pub username: String,
    pub password: String,
    pub application_id: String,
}

/// Create a new security entry.
pub async fn create_security(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSecurityRequest>,
) -> Result<Json<SecurityResponse>, ApiError> {
    let item = oxploy_infra::db::services::infra::create_security(
        &state.db,
        body.username,
        body.password,
        body.application_id,
    )
    .await?;
    Ok(Json(SecurityResponse::from(item)))
}

/// Get a security entry by ID.
pub async fn get_security(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SecurityResponse>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_security_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("security {id} not found")))?;
    Ok(Json(SecurityResponse::from(item)))
}

/// Delete a security entry by ID.
pub async fn delete_security(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_security(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
