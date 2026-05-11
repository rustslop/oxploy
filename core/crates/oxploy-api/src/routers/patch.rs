//! Application/compose patch endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

/// Response for patch resources.
#[derive(Debug, Serialize)]
pub struct PatchResponse {
    pub id: String,
    pub patch_type: String,
    pub file_path: String,
    pub content: String,
    pub enabled: bool,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::patch::Model> for PatchResponse {
    fn from(m: oxploy_infra::db::entities::patch::Model) -> Self {
        Self {
            id: m.patch_id,
            patch_type: serde_json::to_string(&m.patch_type).unwrap_or_default(),
            file_path: m.file_path,
            content: m.content,
            enabled: m.enabled,
            application_id: m.application_id,
            compose_id: m.compose_id,
            created_at: m.created_at,
        }
    }
}

/// List patches by application ID.
pub async fn list_patches(
    State(state): State<AppState>,
) -> Result<Json<Vec<PatchResponse>>, ApiError> {
    // Stub: return empty list until query parameter support is added.
    Ok(Json(vec![]))
}

/// Request body for creating a patch.
#[derive(Debug, Deserialize)]
pub struct CreatePatchRequest {
    pub patch_type: String,
    pub file_path: String,
    pub content: String,
    pub enabled: Option<bool>,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
}

/// Create a new patch.
pub async fn create_patch(
    State(state): State<AppState>,
    Json(body): Json<CreatePatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    use oxploy_infra::db::entities::enums::PatchType;

    let patch_type = match body.patch_type.as_str() {
        "update" => PatchType::Update,
        "delete" => PatchType::Delete,
        _ => PatchType::Create,
    };

    let patch = oxploy_infra::db::services::infra::create_patch(
        &state.db,
        patch_type,
        body.file_path,
        body.content,
        body.enabled.unwrap_or(true),
        body.application_id,
        body.compose_id,
    )
    .await?;

    Ok(Json(PatchResponse::from(patch)))
}

/// Get a patch by ID.
pub async fn get_patch(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PatchResponse>, ApiError> {
    let patch = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;
    Ok(Json(PatchResponse::from(patch)))
}

/// Delete a patch by ID.
pub async fn delete_patch(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_patch(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for updating a patch.
#[derive(Debug, Deserialize)]
pub struct UpdatePatchRequest {
    pub content: Option<String>,
    pub enabled: Option<bool>,
    pub patch_type: Option<String>,
}

/// Update a patch by ID.
pub async fn update_patch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(_body): Json<UpdatePatchRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: full update logic requires active-model partial update support.
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "endpoint registered",
        "patch_id": id,
    })))
}
