//! Docker image operations endpoints.
//!
//! Maps to: dokploy/apps/dokploy/server/api/routers/docker-image.ts
//!           dokploy/apps/dokploy/server/api/routers/docker-disk-usage.ts
//!           (new upstream 2026-08 — apps-builds task 13)

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::docker::ServerQuery;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::server::ServerContext;
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for a docker image record (subset of `ImageSummary`).
#[derive(Debug, Serialize)]
pub struct DockerImageResponse {
    pub id: String,
    pub repository: Option<String>,
    pub tag: Option<String>,
    pub size_bytes: i64,
    pub created_at: i64,
    pub in_use: Option<bool>,
}

impl From<bollard::models::ImageSummary> for DockerImageResponse {
    fn from(m: bollard::models::ImageSummary) -> Self {
        let repo_tag: Option<&String> = m.repo_tags.first();
        let (repository, tag) = match repo_tag {
            Some(full) => match full.split_once(':') {
                Some((repo, tag)) => (Some(repo.to_owned()), Some(tag.to_owned())),
                None => (Some(full.clone()), None),
            },
            None => (None, None),
        };
        Self {
            // Strip the "sha256:" prefix for a stable identifier.
            id: m.id.trim_start_matches("sha256:").to_owned(),
            repository,
            tag,
            size_bytes: m.size,
            created_at: m.created,
            in_use: Some(m.containers > 0),
        }
    }
}

/// List images on the Docker daemon.
#[instrument(skip_all)]
pub async fn list_images(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<Vec<DockerImageResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let ctx = ServerContext::resolve(&state.db, server.server_id.as_deref()).await?;
    let result = ctx.docker().list_images().await;
    ctx.close().await;
    let images = result.map_err(|e| ApiError::Internal(format!("failed to list images: {e}")))?;
    Ok(Json(images.into_iter().map(DockerImageResponse::from).collect()))
}

/// Query parameters for image config inspection.
#[derive(Debug, Deserialize, Validate)]
pub struct ImageConfigParams {
    #[garde(length(min = 1))]
    pub image_ref: String,
    #[garde(skip)]
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Inspect an image's config (env, entrypoint, layers).
#[instrument(skip_all)]
pub async fn get_image_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<ImageConfigParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    params.validate()?;
    let ctx = ServerContext::resolve(&state.db, params.server_id.as_deref()).await?;
    let result = ctx.docker().inspect_image(&params.image_ref).await;
    ctx.close().await;
    let inspect = result
        .map_err(|e| ApiError::NotFound(format!("image {} not found: {e}", params.image_ref)))?;
    Ok(Json(serde_json::to_value(&inspect).unwrap_or_default()))
}

/// Request body for removing an image.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct RemoveImageRequest {
    #[garde(skip)]
    pub repository: Option<String>,
    #[garde(skip)]
    pub tag: Option<String>,
    #[garde(length(min = 1))]
    pub id: String,
    #[garde(skip)]
    pub force: Option<bool>,
    #[garde(skip)]
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Remove an image from the Docker daemon.
#[instrument(skip_all)]
pub async fn remove_image(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(server): Query<ServerQuery>,
    Json(body): Json<RemoveImageRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    body.validate()?;

    // Prefer repository:tag, fall back to the image ID — upstream
    // removeImage resolves the same way.
    let name = match (body.repository.as_deref(), body.tag.as_deref()) {
        (Some(repo), Some(tag)) if repo != "<none>" && tag != "<none>" => {
            format!("{repo}:{tag}")
        }
        _ => body.id.clone(),
    };

    let server_id = body.server_id.as_deref().or(server.server_id.as_deref());
    let ctx = ServerContext::resolve(&state.db, server_id).await?;
    let result = ctx.docker().remove_image(&name).await;
    ctx.close().await;
    result.map_err(|e| ApiError::Internal(format!("failed to remove image {name}: {e}")))?;

    Ok(Json(serde_json::json!({"ok": true, "removed": name})))
}

/// List BuildKit build-cache records (docker disk usage view).
#[instrument(skip_all)]
pub async fn get_build_cache(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let ctx = ServerContext::resolve(&state.db, server.server_id.as_deref()).await?;
    let result = ctx.docker().list_build_cache().await;
    ctx.close().await;
    let cache =
        result.map_err(|e| ApiError::Internal(format!("failed to list build cache: {e}")))?;
    Ok(Json(cache))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_summary() -> bollard::models::ImageSummary {
        bollard::models::ImageSummary {
            id: "sha256:abc123".to_owned(),
            repo_tags: vec!["nginx:alpine".to_owned()],
            size: 1024,
            created: 1_700_000_000,
            containers: -1,
            ..Default::default()
        }
    }

    #[test]
    fn test_docker_image_response_from_summary() {
        let resp = DockerImageResponse::from(image_summary());
        assert_eq!(resp.id, "abc123");
        assert_eq!(resp.repository.as_deref(), Some("nginx"));
        assert_eq!(resp.tag.as_deref(), Some("alpine"));
        assert_eq!(resp.size_bytes, 1024);
        assert_eq!(resp.created_at, 1_700_000_000);
    }

    #[test]
    fn test_docker_image_response_strips_sha_prefix() {
        let resp = DockerImageResponse::from(image_summary());
        assert!(!resp.id.starts_with("sha256:"), "id should not carry the algorithm prefix");
    }

    #[test]
    fn test_docker_image_response_in_use_flag() {
        let mut summary = image_summary();
        summary.containers = 2;
        assert_eq!(DockerImageResponse::from(summary).in_use, Some(true));
        let mut summary = image_summary();
        summary.containers = 0;
        assert_eq!(DockerImageResponse::from(summary).in_use, Some(false));
    }

    #[test]
    fn test_remove_image_request_requires_id() {
        let raw = r#"{"repository":"nginx","tag":"alpine","id":"abc"}"#;
        let req: RemoveImageRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.repository.as_deref(), Some("nginx"));
        assert!(req.force.is_none());
        // A missing id is rejected at deserialize time.
        assert!(serde_json::from_str::<RemoveImageRequest>(r#"{"repository":"nginx"}"#).is_err());
    }

    #[test]
    fn test_image_config_params_requires_ref() {
        let req: ImageConfigParams = serde_json::from_str(r#"{"image_ref":"nginx:alpine"}"#)
            .expect("valid params deserialize");
        assert_eq!(req.image_ref, "nginx:alpine");
        assert!(req.validate().is_ok());
        // Empty ref is rejected by validation (serde accepts the string).
        let empty: ImageConfigParams = serde_json::from_str(r#"{"image_ref":""}"#).unwrap();
        assert!(empty.validate().is_err());
    }
}
