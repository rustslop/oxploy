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
            patch_type: format!("{:?}", m.patch_type).to_lowercase(),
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
#[serde(deny_unknown_fields)]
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

/// Validate a patch `file_path` at the handler boundary (J-29/J-30, run 6).
///
/// NUL bytes previously failed inside Postgres with a 500 (create) and
/// dot-only paths resolved to the repo root itself, which the apply step then
/// tried to write as a directory (500). Both are client errors.
fn validate_patch_file_path(file_path: &str) -> Result<(), ApiError> {
    if file_path.contains('\0') {
        return Err(ApiError::BadRequest("patch file_path must not contain NUL bytes".to_owned()));
    }
    // `Path` normalizes `.` components away except a leading one, so a
    // dot-only path ("." / "./" / "./.") has no Normal component and names
    // the repo root directory instead of a file.
    let names_a_file = std::path::Path::new(file_path)
        .components()
        .any(|c| matches!(c, std::path::Component::Normal(_)));
    if !names_a_file {
        return Err(ApiError::BadRequest(format!(
            "patch file_path '{file_path}' does not name a file"
        )));
    }
    Ok(())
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
    validate_patch_file_path(&body.file_path)?;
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
    let res = oxploy_infra::db::services::infra::delete_patch(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("patch {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for updating a patch.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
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
    // The patch repo path mirrors Dokploy's: {data_dir}/patch-repos/{type}/{appName}/code
    let (repo_path, entity_kind) = if let Some(ref app_id) = patch.application_id {
        let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, app_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
        let base = std::path::PathBuf::from(&state.config.data_dir)
            .join("patch-repos")
            .join("application");
        let path = base.join(&app.app_name).join("code");
        (path, "application")
    } else if let Some(ref compose_id) = patch.compose_id {
        let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
        let base =
            std::path::PathBuf::from(&state.config.data_dir).join("patch-repos").join("compose");
        let path = base.join(&compose.app_name).join("code");
        (path, "compose")
    } else {
        return Err(ApiError::BadRequest(
            "patch must be associated with an application or compose".to_owned(),
        ));
    };

    // Containment (DokployPath pattern): the patch file path is
    // attacker-controlled (patch record content) and is used for arbitrary
    // file writes/deletes — resolve it through OxployPath so anything
    // escaping the repo root (`..`, absolute, null bytes) is rejected.
    // validate_patch_file_path first so NUL/dot-only paths stored before the
    // create-time validation (J-29/J-30) fail with 400 instead of a 500 from
    // Postgres/tokio.
    validate_patch_file_path(&patch.file_path)?;
    let contained = oxploy_domain::path::OxployPath::new(&repo_path)
        .and_then(|root| root.resolve(&patch.file_path))
        .map_err(|e| ApiError::BadRequest(format!("invalid patch file path: {e}")))?;
    let target = contained;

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
        patch_type: format!("{:?}", patch.patch_type).to_lowercase(),
        message: format!("patch applied successfully to {entity_kind}"),
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- J-29/J-30: file_path validation at the handler boundary ----

    #[test]
    fn file_path_validation_rejects_dot_only_paths() {
        // J-29: a dot-only path resolves to the repo root itself; writing it
        // used to hit the tokio dir-write 500.
        for dot_only in [".", "./", "./.", "././."] {
            assert!(validate_patch_file_path(dot_only).is_err(), "'{dot_only}' must be rejected");
        }
    }

    #[test]
    fn file_path_validation_rejects_nul_bytes() {
        // J-30: a NUL byte used to reach Postgres and fail the insert with a
        // 500.
        assert!(validate_patch_file_path("a\0b").is_err());
        assert!(validate_patch_file_path("\0").is_err());
    }

    #[test]
    fn file_path_validation_accepts_regular_relative_paths() {
        for good in ["app.yml", "config/nginx.conf", "./nested/dir/file.txt", "a b/c.txt"] {
            assert!(validate_patch_file_path(good).is_ok(), "'{good}' must be accepted");
        }
    }

    #[test]
    fn create_patch_request_with_dot_only_path_fails_validation() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: ".".into(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        // garde accepts it (length 1) — the handler-boundary check rejects it.
        assert!(req.validate().is_ok());
        assert!(validate_patch_file_path(&req.file_path).is_err());
    }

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
