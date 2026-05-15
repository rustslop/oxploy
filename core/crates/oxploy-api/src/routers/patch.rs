//! Application/compose patch endpoints.
//!
//! Maps to: dokploy/apps/dokploy/server/api/routers/patch.ts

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
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use tracing::{info, instrument};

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
#[instrument(skip_all)]
pub async fn list_patches(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PatchResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::patch::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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
#[instrument(skip_all)]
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

/// Response for a single-patch apply operation.
#[derive(Debug, Serialize)]
pub struct ApplyPatchResponse {
    /// The patch ID that was applied.
    pub patch_id: String,
    /// The file path that was affected.
    pub file_path: String,
    /// The patch type that was applied (create, update, delete).
    pub patch_type: String,
    /// Human-readable status message.
    pub message: String,
}

/// Manually apply a single patch by ID.
///
/// Looks up the patch, determines the target repository path from the
/// associated application or compose entity, and writes/deletes the file
/// accordingly.
///
/// This is an administrative/debug endpoint -- patches are normally applied
/// automatically during the deploy pipeline.
#[instrument(skip(auth, state), fields(patch_id = %id))]
pub async fn apply_single_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplyPatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;

    let patch = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;

    if !patch.enabled {
        return Err(ApiError::BadRequest(format!("patch {id} is disabled")));
    }

    // Determine the target directory from the associated entity.
    // The patch repo path mirrors Dokploy's: /etc/oxploy/patch-repos/{type}/{appName}/code
    let (repo_path, entity_kind) = if let Some(ref app_id) = patch.application_id {
        let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, app_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
        let base = std::path::PathBuf::from("/etc/oxploy/patch-repos/application");
        let path = base.join(&app.app_name).join("code");
        (path, "application")
    } else if let Some(ref compose_id) = patch.compose_id {
        let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
        let base = std::path::PathBuf::from("/etc/oxploy/patch-repos/compose");
        let path = base.join(&compose.app_name).join("code");
        (path, "compose")
    } else {
        return Err(ApiError::BadRequest(
            "patch must be associated with an application or compose".to_owned(),
        ));
    };

    let target = repo_path.join(&patch.file_path);

    use oxploy_infra::db::entities::enums::PatchType;
    match patch.patch_type {
        PatchType::Create | PatchType::Update => {
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| ApiError::Internal(format!("failed to create dirs: {e}")))?;
            }
            tokio::fs::write(&target, &patch.content)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to write patch: {e}")))?;
            info!(
                patch_id = %patch.patch_id,
                file_path = %patch.file_path,
                entity_kind,
                "manually applied patch"
            );
        }
        PatchType::Delete => {
            if target.exists() {
                tokio::fs::remove_file(&target)
                    .await
                    .map_err(|e| ApiError::Internal(format!("failed to delete file: {e}")))?;
                info!(
                    patch_id = %patch.patch_id,
                    file_path = %patch.file_path,
                    entity_kind,
                    "manually deleted file via patch"
                );
            } else {
                return Err(ApiError::NotFound(format!(
                    "file {} does not exist in patch repo",
                    patch.file_path
                )));
            }
        }
    }

    Ok(Json(ApplyPatchResponse {
        patch_id: patch.patch_id,
        file_path: patch.file_path,
        patch_type: serde_json::to_string(&patch.patch_type).unwrap_or_default(),
        message: format!("patch applied successfully to {entity_kind}"),
    }))
}
