//! Tag management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

/// Response for tag resources.
#[derive(Debug, Serialize)]
pub struct TagResponse {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub organization_id: String,
    pub created_at: String,
}

/// List all tags.
pub async fn list_tags(
    State(_state): State<AppState>,
) -> Result<Json<Vec<TagResponse>>, ApiError> {
    // Stub: return empty list until query parameter support is added.
    Ok(Json(vec![]))
}

/// Request body for creating a tag.
#[derive(Debug, Deserialize)]
pub struct CreateTagRequest {
    pub name: String,
    pub color: Option<String>,
    pub organization_id: String,
}

/// Create a new tag.
pub async fn create_tag(
    State(_state): State<AppState>,
    Json(body): Json<CreateTagRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: service layer for tag entity not yet implemented.
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "endpoint registered",
        "name": body.name,
    })))
}

/// Delete a tag by ID.
pub async fn delete_tag(
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: service layer for tag entity not yet implemented.
    Ok(Json(serde_json::json!({"ok": true, "id": id})))
}

/// Request body for assigning a tag to a project.
#[derive(Debug, Deserialize)]
pub struct AssignTagRequest {
    pub project_id: String,
}

/// Assign a tag to a project.
pub async fn assign_tag(
    State(_state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<AssignTagRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: service layer for project_tag entity not yet implemented.
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "endpoint registered",
        "tag_id": id,
        "project_id": body.project_id,
    })))
}
