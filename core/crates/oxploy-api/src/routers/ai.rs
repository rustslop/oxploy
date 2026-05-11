//! AI provider configuration endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

/// Response for AI provider resources.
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

/// List AI configurations.
pub async fn list_ai(
    State(_state): State<AppState>,
) -> Result<Json<Vec<AiResponse>>, ApiError> {
    // Stub: return empty list until query parameter support is added.
    Ok(Json(vec![]))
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
    State(_state): State<AppState>,
    Json(_body): Json<CreateAiRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: service layer for AI entity not yet implemented.
    Ok(Json(serde_json::json!({"status": "ok", "message": "endpoint registered"})))
}

/// Get an AI configuration by ID.
pub async fn get_ai(
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: service layer for AI entity not yet implemented.
    Ok(Json(serde_json::json!({"status": "ok", "id": id, "message": "endpoint registered"})))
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
    State(_state): State<AppState>,
    Path(id): Path<String>,
    Json(_body): Json<UpdateAiRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: service layer for AI entity not yet implemented.
    Ok(Json(serde_json::json!({"status": "ok", "id": id, "message": "endpoint registered"})))
}

/// Delete an AI configuration by ID.
pub async fn delete_ai(
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: service layer for AI entity not yet implemented.
    Ok(Json(serde_json::json!({"ok": true, "id": id})))
}
