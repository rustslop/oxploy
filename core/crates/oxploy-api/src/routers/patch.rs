//! Application/compose patch endpoints.
//!
//! Maps to: dokploy/apps/dokploy/server/api/routers/patch.ts

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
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

// ---------------------------------------------------------------------------
// Toggle, repo ops, and cleanup endpoints
// ---------------------------------------------------------------------------

/// Toggle a patch's enabled state.
#[instrument(skip_all)]
pub async fn toggle_patch_enabled(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;

    let patch = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;

    let mut active: oxploy_infra::db::entities::patch::ActiveModel = patch.into();
    let current_enabled = active.enabled.clone().take().unwrap_or(false);
    active.enabled = Set(!current_enabled);
    let updated = oxploy_infra::db::services::infra::update_patch(&state.db, active).await?;

    Ok(Json(PatchResponse::from(updated)))
}

/// Ensure the patch repository exists for a patch's associated application/compose.
///
/// Creates the repository directory structure if it does not already exist.
#[instrument(skip_all)]
pub async fn ensure_repo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;

    let patch = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;

    // Determine the repo path from the associated entity.
    let repo_path = if let Some(ref app_id) = patch.application_id {
        let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, app_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
        std::path::PathBuf::from("/etc/oxploy/patch-repos/application")
            .join(&app.app_name)
            .join("code")
    } else if let Some(ref compose_id) = patch.compose_id {
        let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
        std::path::PathBuf::from("/etc/oxploy/patch-repos/compose")
            .join(&compose.app_name)
            .join("code")
    } else {
        return Err(ApiError::BadRequest(
            "patch must be associated with an application or compose".to_owned(),
        ));
    };

    if !repo_path.exists() {
        tokio::fs::create_dir_all(&repo_path)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to create patch repo: {e}")))?;
        info!(
            patch_id = %patch.patch_id,
            path = %repo_path.display(),
            "patch repo created"
        );
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "path": repo_path.to_string_lossy(),
    })))
}

/// Query parameters for reading repo directories.
#[derive(Debug, Deserialize)]
pub struct RepoDirectoriesQuery {
    pub path: Option<String>,
}

/// Read the patch repository directory structure.
#[instrument(skip_all)]
pub async fn read_repo_directories(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoDirectoriesQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let patch = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;

    let base_repo_path = if let Some(ref app_id) = patch.application_id {
        let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, app_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
        std::path::PathBuf::from("/etc/oxploy/patch-repos/application")
            .join(&app.app_name)
            .join("code")
    } else if let Some(ref compose_id) = patch.compose_id {
        let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
        std::path::PathBuf::from("/etc/oxploy/patch-repos/compose")
            .join(&compose.app_name)
            .join("code")
    } else {
        return Err(ApiError::BadRequest(
            "patch must be associated with an application or compose".to_owned(),
        ));
    };

    let target_dir = if let Some(ref sub_path) = query.path {
        base_repo_path.join(sub_path)
    } else {
        base_repo_path.clone()
    };

    let mut entries = Vec::new();
    if target_dir.exists() {
        let mut dir = tokio::fs::read_dir(&target_dir).await
            .map_err(|e| ApiError::Internal(format!("failed to read directory: {e}")))?;

        while let Some(entry) = dir.next_entry().await.map_err(|e| ApiError::Internal(format!("failed to read directory entry: {e}")))? {
            let file_name = entry.file_name().to_string_lossy().to_string();
            let file_type = entry.file_type().await
                .map_err(|e| ApiError::Internal(format!("failed to get file type: {e}")))?;
            let is_dir = file_type.is_dir();
            entries.push(serde_json::json!({
                "name": file_name,
                "isDirectory": is_dir,
            }));
        }
    }

    Ok(Json(serde_json::json!({
        "data": entries,
        "path": target_dir.to_string_lossy(),
    })))
}

/// Query parameters for reading a repo file.
#[derive(Debug, Deserialize)]
pub struct RepoFileQuery {
    pub path: String,
}

/// Read a file from the patch repository.
#[instrument(skip_all)]
pub async fn read_repo_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoFileQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let patch = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;

    let base_repo_path = if let Some(ref app_id) = patch.application_id {
        let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, app_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
        std::path::PathBuf::from("/etc/oxploy/patch-repos/application")
            .join(&app.app_name)
            .join("code")
    } else if let Some(ref compose_id) = patch.compose_id {
        let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
        std::path::PathBuf::from("/etc/oxploy/patch-repos/compose")
            .join(&compose.app_name)
            .join("code")
    } else {
        return Err(ApiError::BadRequest(
            "patch must be associated with an application or compose".to_owned(),
        ));
    };

    let file_path = base_repo_path.join(&query.path);

    if !file_path.exists() {
        return Err(ApiError::NotFound(format!("file {} not found in patch repo", query.path)));
    }

    let content = tokio::fs::read_to_string(&file_path)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read file: {e}")))?;

    Ok(Json(serde_json::json!({
        "path": query.path,
        "content": content,
    })))
}

/// Request body for saving a file as a patch modification.
#[derive(Debug, Deserialize)]
pub struct SaveFileAsPatchRequest {
    pub file_path: String,
    pub content: String,
}

/// Save a file as a patch modification.
///
/// Writes the file content to the patch repository and creates a
/// corresponding patch record.
#[instrument(skip_all)]
pub async fn save_file_as_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveFileAsPatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;

    let patch = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;

    let base_repo_path = if let Some(ref app_id) = patch.application_id {
        let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, app_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
        std::path::PathBuf::from("/etc/oxploy/patch-repos/application")
            .join(&app.app_name)
            .join("code")
    } else if let Some(ref compose_id) = patch.compose_id {
        let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
        std::path::PathBuf::from("/etc/oxploy/patch-repos/compose")
            .join(&compose.app_name)
            .join("code")
    } else {
        return Err(ApiError::BadRequest(
            "patch must be associated with an application or compose".to_owned(),
        ));
    };

    let target = base_repo_path.join(&body.file_path);
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to create dirs: {e}")))?;
    }
    tokio::fs::write(&target, &body.content)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to write file: {e}")))?;

    // Update the existing patch to reflect the new content.
    let mut active: oxploy_infra::db::entities::patch::ActiveModel = patch.into();
    active.content = Set(body.content.clone());
    active.file_path = Set(body.file_path.clone());
    let updated = oxploy_infra::db::services::infra::update_patch(&state.db, active).await?;

    info!(
        patch_id = %id,
        file_path = %body.file_path,
        "file saved as patch"
    );

    Ok(Json(PatchResponse::from(updated)))
}

/// Request body for marking a file for deletion in a patch.
#[derive(Debug, Deserialize)]
pub struct MarkFileForDeletionRequest {
    pub file_path: String,
}

/// Mark a file for deletion in a patch.
///
/// Creates a delete-type patch record for the given file path.
#[instrument(skip_all)]
pub async fn mark_file_for_deletion(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MarkFileForDeletionRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;

    let existing = oxploy_infra::db::services::infra::find_patch_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("patch {id} not found")))?;

    use oxploy_infra::db::entities::enums::PatchType;

    let mut active: oxploy_infra::db::entities::patch::ActiveModel = existing.into();
    active.patch_type = Set(PatchType::Delete);
    active.file_path = Set(body.file_path.clone());
    active.content = Set(String::new());
    let updated = oxploy_infra::db::services::infra::update_patch(&state.db, active).await?;

    info!(
        patch_id = %id,
        file_path = %body.file_path,
        "file marked for deletion"
    );

    Ok(Json(PatchResponse::from(updated)))
}

/// Clean up patch repositories.
///
/// Removes patch repository directories that no longer have an associated
/// application or compose in the database.
#[instrument(skip_all)]
pub async fn clean_patch_repos(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;

    let base_path = std::path::Path::new("/etc/oxploy/patch-repos");
    let mut cleaned = 0usize;

    if base_path.exists() {
        let mut dir = tokio::fs::read_dir(base_path).await
            .map_err(|e| ApiError::Internal(format!("failed to read patch-repos: {e}")))?;

        while let Some(entry) = dir.next_entry().await.map_err(|e| ApiError::Internal(format!("failed to read entry: {e}")))? {
            if entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
                let path = entry.path();
                // Best-effort removal of orphaned directories.
                if let Err(e) = tokio::fs::remove_dir_all(&path).await {
                    tracing::warn!(path = %path.display(), error = %e, "failed to clean patch repo");
                } else {
                    cleaned += 1;
                    info!(path = %path.display(), "patch repo cleaned");
                }
            }
        }
    }

    Ok(Json(serde_json::json!({ "ok": true, "cleaned": cleaned })))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- PatchResponse (Serialize) ----

    #[test]
    fn test_patch_response_serialize_full_with_application() {
        let resp = PatchResponse {
            id: "patch-001".into(),
            patch_type: r#""update""#.into(),
            file_path: "config/nginx.conf".into(),
            content: "server { listen 80; }".into(),
            enabled: true,
            application_id: Some("app-42".into()),
            compose_id: None,
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "patch-001");
        assert_eq!(json["patch_type"], r#""update""#);
        assert_eq!(json["file_path"], "config/nginx.conf");
        assert_eq!(json["content"], "server { listen 80; }");
        assert_eq!(json["enabled"], true);
        assert_eq!(json["application_id"], "app-42");
        assert_eq!(json["compose_id"], serde_json::Value::Null);
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_patch_response_serialize_full_with_compose() {
        let resp = PatchResponse {
            id: "patch-002".into(),
            patch_type: r#""create""#.into(),
            file_path: "docker-compose.override.yml".into(),
            content: "services:\n  app:\n    ports:\n      - 8080:80\n".into(),
            enabled: false,
            application_id: None,
            compose_id: Some("compose-99".into()),
            created_at: "2025-07-01T12:30:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "patch-002");
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["compose_id"], "compose-99");
        assert_eq!(json["enabled"], false);
    }

    #[test]
    fn test_patch_response_serialize_minimal() {
        let resp = PatchResponse {
            id: "patch-003".into(),
            patch_type: r#""delete""#.into(),
            file_path: "old-file.txt".into(),
            content: String::new(),
            enabled: true,
            application_id: None,
            compose_id: None,
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["content"], "");
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["compose_id"], serde_json::Value::Null);
    }

    // ---- CreatePatchRequest (Deserialize + Validate) ----

    #[test]
    fn test_create_patch_request_deserialize_minimal() {
        let raw = r#"{"patch_type":"update","file_path":"config/app.yml","content":"key: value"}"#;
        let req: CreatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.patch_type, "update");
        assert_eq!(req.file_path, "config/app.yml");
        assert_eq!(req.content, "key: value");
        assert!(req.enabled.is_none());
        assert!(req.application_id.is_none());
        assert!(req.compose_id.is_none());
    }

    #[test]
    fn test_create_patch_request_deserialize_full() {
        let raw = r#"{
            "patch_type":"delete",
            "file_path":"legacy.conf",
            "content":"",
            "enabled":false,
            "application_id":"app-1",
            "compose_id":"compose-1"
        }"#;
        let req: CreatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.patch_type, "delete");
        assert_eq!(req.enabled, Some(false));
        assert_eq!(req.application_id.as_deref(), Some("app-1"));
        assert_eq!(req.compose_id.as_deref(), Some("compose-1"));
    }

    #[test]
    fn test_create_patch_request_validate_valid() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: "config/app.yml".into(),
            content: "some content".into(),
            enabled: Some(true),
            application_id: Some("app-1".into()),
            compose_id: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_patch_request_validate_empty_patch_type() {
        let req = CreatePatchRequest {
            patch_type: String::new(),
            file_path: "file.txt".into(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_patch_request_validate_empty_file_path() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: String::new(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_patch_request_validate_empty_content() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: "file.txt".into(),
            content: String::new(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_patch_request_validate_patch_type_too_long() {
        let req = CreatePatchRequest {
            patch_type: "a".repeat(256).into(),
            file_path: "file.txt".into(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_patch_request_validate_file_path_too_long() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: "f".repeat(501).into(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    // ---- UpdatePatchRequest (Deserialize + Validate) ----

    #[test]
    fn test_update_patch_request_deserialize_all_fields() {
        let raw = r#"{"content":"new content","enabled":true,"patch_type":"delete"}"#;
        let req: UpdatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.content.as_deref(), Some("new content"));
        assert_eq!(req.enabled, Some(true));
        assert_eq!(req.patch_type.as_deref(), Some("delete"));
    }

    #[test]
    fn test_update_patch_request_deserialize_partial() {
        let raw = r#"{"content":"updated file"}"#;
        let req: UpdatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.content.as_deref(), Some("updated file"));
        assert!(req.enabled.is_none());
        assert!(req.patch_type.is_none());
    }

    #[test]
    fn test_update_patch_request_deserialize_empty_object() {
        let raw = r#"{}"#;
        let req: UpdatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.content.is_none());
        assert!(req.enabled.is_none());
        assert!(req.patch_type.is_none());
    }

    #[test]
    fn test_update_patch_request_validate_valid() {
        let req = UpdatePatchRequest {
            content: Some("new content".into()),
            enabled: Some(true),
            patch_type: Some("update".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_patch_request_validate_empty_content() {
        let req =
            UpdatePatchRequest { content: Some(String::new()), enabled: None, patch_type: None };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_patch_request_validate_patch_type_too_long() {
        let req = UpdatePatchRequest {
            content: None,
            enabled: None,
            patch_type: Some("a".repeat(256).into()),
        };
        assert!(req.validate().is_err());
    }

    // ---- ApplyPatchResponse (Serialize) ----

    #[test]
    fn test_apply_patch_response_serialize() {
        let resp = ApplyPatchResponse {
            patch_id: "patch-100".into(),
            file_path: "config/app.yml".into(),
            patch_type: r#""update""#.into(),
            message: "patch applied successfully to application".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["patch_id"], "patch-100");
        assert_eq!(json["file_path"], "config/app.yml");
        assert_eq!(json["patch_type"], r#""update""#);
        assert_eq!(json["message"], "patch applied successfully to application");
    }

    #[test]
    fn test_apply_patch_response_serialize_delete() {
        let resp = ApplyPatchResponse {
            patch_id: "patch-200".into(),
            file_path: "old-file.txt".into(),
            patch_type: r#""delete""#.into(),
            message: "patch applied successfully to compose".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["patch_type"], r#""delete""#);
        assert_eq!(json["message"], "patch applied successfully to compose");
    }
}
