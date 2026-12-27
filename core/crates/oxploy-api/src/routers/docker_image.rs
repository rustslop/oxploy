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
use crate::tenancy;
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
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    let ctx = ServerContext::resolve(&state.db, server.server_id.as_deref()).await?;
    let result = ctx.docker().list_images().await;
    ctx.close().await;
    let images = result.map_err(|e| ApiError::Internal(format!("failed to list images: {e}")))?;
    Ok(Json(images.into_iter().map(DockerImageResponse::from).collect()))
}

/// Query parameters for image config inspection.
#[derive(Debug, Deserialize, Validate, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ImageConfigParams {
    #[garde(length(min = 1))]
    pub image_ref: String,
    #[garde(skip)]
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Inspect an image's config (env, entrypoint, layers).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/image-config",
    operation_id = "docker_image_get_image_config",
    tag = "docker_image",
    params(ImageConfigParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_image_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<ImageConfigParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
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
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    post,
    path = "/docker/images/remove",
    operation_id = "docker_image_remove_image",
    tag = "docker_image",
    params(ServerQuery),
    request_body = RemoveImageRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_image(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(server): Query<ServerQuery>,
    Json(body): Json<RemoveImageRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    tenancy::require_host(
        &auth,
        &state.db,
        body.server_id.as_deref().or(server.server_id.as_deref()),
    )
    .await?;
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

/// `GET /docker/build-cache`: the BuildKit build-cache records of the server
/// `server_id` names, as `docker builder du` reads them on that server and
/// not on the panel host.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/build-cache",
    operation_id = "docker_image_get_build_cache",
    tag = "docker_image",
    params(ServerQuery),
    responses((status = OK, body = Vec<Value>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_build_cache(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    let ctx = ServerContext::resolve(&state.db, server.server_id.as_deref()).await?;
    let result = ctx.list_build_cache().await;
    ctx.close().await;
    let cache =
        result.map_err(|e| ApiError::Internal(format!("failed to list build cache: {e}")))?;
    Ok(Json(cache))
}

/// One layer of the history of an image, as `docker image history` reads it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ImageHistoryItem {
    /// The id of the layer, empty for the ones missing on this daemon.
    pub id: String,
    /// When it was made, as a Unix time.
    pub created: i64,
    /// The command that made it, or the comment in its place where there is one.
    pub created_by: String,
    /// How many bytes it adds.
    pub size: i64,
    /// The comment the build left with it.
    pub comment: String,
    /// The tags that point here, on the newest layer alone, usually.
    pub tags: Vec<String>,
}

impl From<bollard::models::HistoryResponseItem> for ImageHistoryItem {
    fn from(item: bollard::models::HistoryResponseItem) -> Self {
        Self {
            id: item.id,
            created: item.created,
            created_by: item.created_by,
            size: item.size,
            comment: item.comment,
            tags: item.tags,
        }
    }
}

/// Query parameters for image history.
#[derive(Debug, Deserialize, Validate, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ImageHistoryParams {
    #[garde(length(min = 1))]
    pub image_ref: String,
    #[garde(skip)]
    #[serde(default)]
    pub server_id: Option<String>,
}

/// `GET /docker/image-history`: the layers that made an image, the oldest
/// last, as `docker image history` reads them from the daemon of the server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/image-history",
    operation_id = "docker_image_get_image_history",
    tag = "docker_image",
    params(ImageHistoryParams),
    responses((status = OK, body = Vec<ImageHistoryItem>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_image_history(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<ImageHistoryParams>,
) -> Result<Json<Vec<ImageHistoryItem>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    params.validate()?;
    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = ctx.docker().image_history(&params.image_ref).await;
    ctx.close().await;
    let history =
        result.map_err(super::swarm_resources::docker_error).map_err(|error| match error {
            ApiError::NotFound(message) => {
                ApiError::NotFound(format!("image {} not found: {message}", params.image_ref))
            }
            error => error,
        })?;
    Ok(Json(history.into_iter().map(ImageHistoryItem::from).collect()))
}

/// The body of `POST /docker/buildx/prune`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PruneBuildxRequest {
    /// Has to be `true`: the build cache of the server goes, and the next
    /// build on it starts from nothing.
    #[garde(skip)]
    pub confirm: bool,
    /// Also the cache Docker keeps for its own build front-ends, not only
    /// what no build refers to. On when left out, as `docker buildx prune -a`.
    #[serde(default = "default_true")]
    #[garde(skip)]
    pub all: bool,
    /// How many bytes of cache to leave; Docker's default applies when unset.
    #[garde(skip)]
    pub reserved_space_bytes: Option<i64>,
}

const fn default_true() -> bool {
    true
}

/// `POST /docker/buildx/prune`: remove the build cache of the server, as
/// `docker buildx prune` does on the builder of its daemon.
///
/// It goes to the daemon through `POST /build/prune`, so it reaches the
/// BuildKit cache the daemon builds with, and not a builder that runs in a
/// container of its own. The answer says how much was reclaimed and which
/// records went.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/docker/buildx/prune",
    operation_id = "docker_image_prune_buildx",
    tag = "docker_image",
    params(ServerQuery),
    request_body = PruneBuildxRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn prune_buildx(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<PruneBuildxRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;
    if !body.confirm {
        return Err(super::field_validation_error(
            "confirm",
            "must be true: the build cache of the server is removed and the next build on it starts from nothing"
                .to_owned(),
        ));
    }
    if body.reserved_space_bytes.is_some_and(|bytes| bytes < 0) {
        return Err(super::field_validation_error(
            "reserved_space_bytes",
            "must be zero or more".to_owned(),
        ));
    }

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let result = ctx.docker().prune_build_cache_with(body.all, body.reserved_space_bytes).await;
    ctx.close().await;
    let pruned =
        result.map_err(|e| ApiError::Upstream(format!("failed to prune the build cache: {e}")))?;
    let caches_deleted = pruned.caches_deleted.unwrap_or_default();
    tracing::info!(
        count = caches_deleted.len(),
        space_reclaimed = pruned.space_reclaimed.unwrap_or(0),
        "pruned the build cache via API"
    );
    Ok(Json(serde_json::json!({
        "ok": true,
        "space_reclaimed_bytes": pruned.space_reclaimed.unwrap_or(0),
        "caches_deleted": caches_deleted,
    })))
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
