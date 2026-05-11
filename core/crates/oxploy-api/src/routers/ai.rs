//! AI provider configuration endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_infra::db::services::infra as svc;

/// Response for a single AI provider resource.
#[derive(Debug, Serialize)]
pub struct AiResponse {
    pub id: String,
    pub name: String,
    pub api_url: String,
    pub model: String,
    pub is_enabled: bool,
    pub organization_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::ai::Model> for AiResponse {
    fn from(m: oxploy_infra::db::entities::ai::Model) -> Self {
        Self {
            id: m.ai_id,
            name: m.name,
            api_url: m.api_url,
            model: m.model,
            is_enabled: m.is_enabled,
            organization_id: m.organization_id,
            created_at: m.created_at,
        }
    }
}

/// List all AI provider configurations.
pub async fn list_ai(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<AiResponse>>, ApiError> {
    let ais = svc::find_all_ais(&state.db).await?;
    Ok(Json(ais.into_iter().map(AiResponse::from).collect()))
}

/// Request body for creating an AI configuration.
#[derive(Debug, Deserialize)]
pub struct CreateAiRequest {
    pub name: String,
    pub api_url: String,
    pub api_key: String,
    pub model: String,
    pub is_enabled: Option<bool>,
    pub organization_id: String,
}

/// Create a new AI configuration.
pub async fn create_ai(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateAiRequest>,
) -> Result<Json<AiResponse>, ApiError> {
    let created = svc::create_ai(
        &state.db,
        body.name,
        body.api_url,
        body.api_key,
        body.model,
        body.is_enabled.unwrap_or(true),
        body.organization_id,
    )
    .await?;
    Ok(Json(AiResponse::from(created)))
}

/// Get an AI configuration by ID.
pub async fn get_ai(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AiResponse>, ApiError> {
    let found = svc::find_ai_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("AI configuration {id} not found")))?;
    Ok(Json(AiResponse::from(found)))
}

/// Request body for updating an AI configuration.
#[derive(Debug, Deserialize)]
pub struct UpdateAiRequest {
    pub name: Option<String>,
    pub api_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub is_enabled: Option<bool>,
}

/// Update an AI configuration by ID.
pub async fn update_ai(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateAiRequest>,
) -> Result<Json<AiResponse>, ApiError> {
    let updated = svc::update_ai(
        &state.db,
        &id,
        body.name,
        body.api_url,
        body.api_key,
        body.model,
        body.is_enabled,
    )
    .await?;
    Ok(Json(AiResponse::from(updated)))
}

/// Delete an AI configuration by ID.
pub async fn delete_ai(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let result = svc::delete_ai(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": result.rows_affected > 0, "id": id})))
}
