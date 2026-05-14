//! Application/compose patch endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::{Path, Query, State}, Json};
use garde::Validate;
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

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

/// List patches.
pub async fn list_patches(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PatchResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::patch::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<PatchResponse> = result.data.into_iter().map(PatchResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a patch.
#[derive(Debug, Deserialize, Validate)]
pub struct CreatePatchRequest {
    #[garde(length(min = 1, max = 255))]
    pub patch_type: String,
    #[garde(length(min = 1, max = 500))]
    pub file_path: String,
    #[garde(length(min = 1))]
    pub content: String,
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[garde(skip)]
    pub application_id: Option<String>,
    #[garde(skip)]
    pub compose_id: Option<String>,
}

/// Create a new patch.
pub async fn create_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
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
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let patch = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;
    Ok(Json(PatchResponse::from(patch)))
}

/// Delete a patch by ID.
pub async fn delete_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::infra::delete_patch(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for updating a patch.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdatePatchRequest {
    #[garde(length(min = 1))]
    pub content: Option<String>,
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[garde(length(max = 255))]
    pub patch_type: Option<String>,
}

/// Update a patch by ID.
pub async fn update_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let existing = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;

    let mut active: oxploy_infra::db::entities::patch::ActiveModel = existing.into();
    if let Some(content) = body.content {
        active.content = Set(content);
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(enabled);
    }
    if let Some(patch_type) = body.patch_type {
        use oxploy_infra::db::entities::enums::PatchType;
        let pt = match patch_type.as_str() {
            "update" => PatchType::Update,
            "delete" => PatchType::Delete,
            _ => PatchType::Create,
        };
        active.patch_type = Set(pt);
    }

    let updated = oxploy_infra::db::services::infra::update_patch(&state.db, active).await?;
    Ok(Json(PatchResponse::from(updated)))
}
