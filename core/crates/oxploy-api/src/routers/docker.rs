//! Docker operations endpoints.

#![allow(missing_docs)]
use crate::container_access;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::HeaderMap,
};
use oxploy_domain::groups::{Capability, CapabilityResource};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::docker::volume_files::{self, VolumeFile, VolumeFileError, VolumeListing};
use oxploy_infra::process::ProcessExecutor;
use tracing::instrument;

/// Optional target server selector for Docker tool routes.
#[derive(Debug, Default, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ServerQuery {
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Paginated query parameters with an optional target `server_id`.
#[derive(Debug, Default, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListDockerQuery {
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
    /// Page number (1-based).
    #[serde(default)]
    pub page: Option<usize>,
    /// Items per page.
    #[serde(default)]
    pub per_page: Option<usize>,
}

impl ListDockerQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// A published port of a Docker container.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct DockerPortSummary {
    #[serde(rename = "IP")]
    pub ip: String,
    #[serde(rename = "PrivatePort")]
    pub private_port: u16,
    #[serde(rename = "PublicPort")]
    pub public_port: u16,
    #[serde(rename = "Type")]
    pub typ: String,
}

/// A Docker container as the Docker list answers it.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct DockerContainerSummary {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Names")]
    pub names: Vec<String>,
    #[serde(rename = "Image")]
    pub image: String,
    #[serde(rename = "State")]
    pub state: String,
    #[serde(rename = "Status")]
    pub status: String,
    #[serde(rename = "Created")]
    pub created: i64,
    #[serde(rename = "Ports")]
    pub ports: Vec<DockerPortSummary>,
}

/// A Docker image as the Docker list answers it.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct DockerImageSummary {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "RepoTags")]
    pub repo_tags: Vec<String>,
    #[serde(rename = "Created")]
    pub created: i64,
    #[serde(rename = "Size")]
    pub size: i64,
}

/// A Docker network as the Docker list answers it.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct DockerNetworkSummary {
    #[serde(rename = "Id")]
    pub id: String,
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Driver")]
    pub driver: String,
    #[serde(rename = "Scope")]
    pub scope: String,
    #[serde(rename = "Attachable")]
    pub attachable: bool,
}

/// A Docker volume as the Docker list answers it.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct DockerVolumeSummary {
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Driver")]
    pub driver: String,
    #[serde(rename = "Mountpoint")]
    pub mountpoint: String,
}

impl From<bollard::models::ContainerSummary> for DockerContainerSummary {
    fn from(container: bollard::models::ContainerSummary) -> Self {
        let ports = container
            .ports
            .unwrap_or_default()
            .into_iter()
            .map(|port| DockerPortSummary {
                ip: port.ip.unwrap_or_default(),
                private_port: port.private_port,
                public_port: port.public_port.unwrap_or_default(),
                typ: port.typ.map_or_default(|kind| kind.to_string()),
            })
            .collect();
        Self {
            id: container.id.unwrap_or_default(),
            names: container.names.unwrap_or_default(),
            image: container.image.unwrap_or_default(),
            state: container.state.map_or_default(|state| state.to_string()),
            status: container.status.unwrap_or_default(),
            created: container.created.unwrap_or_default(),
            ports,
        }
    }
}

impl From<bollard::models::ImageSummary> for DockerImageSummary {
    fn from(image: bollard::models::ImageSummary) -> Self {
        Self { id: image.id, repo_tags: image.repo_tags, created: image.created, size: image.size }
    }
}

impl From<bollard::models::Network> for DockerNetworkSummary {
    fn from(network: bollard::models::Network) -> Self {
        Self {
            id: network.id.unwrap_or_default(),
            name: network.name.unwrap_or_default(),
            driver: network.driver.unwrap_or_default(),
            scope: network.scope.unwrap_or_default(),
            attachable: network.attachable.unwrap_or_default(),
        }
    }
}

impl From<bollard::models::Volume> for DockerVolumeSummary {
    fn from(volume: bollard::models::Volume) -> Self {
        Self { name: volume.name, driver: volume.driver, mountpoint: volume.mountpoint }
    }
}

/// List all Docker containers (including stopped).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/containers",
    operation_id = "docker_list_containers",
    tag = "docker",
    params(ListDockerQuery),
    responses((status = OK, body = PaginatedResponse<DockerContainerSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_containers(
    auth: AuthUser,
    Query(query): Query<ListDockerQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<DockerContainerSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let server_id = query.server_id.as_deref();
    let reach = container_access::reach(&state, &auth, server_id).await?;

    let ctx = state.resolve_server(query.server_id.as_deref()).await?;
    let result = ctx.docker().list_containers().await;
    ctx.close().await;
    let containers =
        result.map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let params = query.pagination();
    let items: Vec<DockerContainerSummary> =
        container_access::visible(&state, &auth, server_id, reach, containers)
            .await?
            .into_iter()
            .map(DockerContainerSummary::from)
            .collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

fn mask_container_env(auth: &AuthUser, json: &mut serde_json::Value) {
    if auth.can_read_sensitive() {
        return;
    }
    let Some(env) = json
        .get_mut("Config")
        .and_then(|c| c.get_mut("Env"))
        .and_then(serde_json::Value::as_array_mut)
    else {
        return;
    };
    for entry in env.iter_mut() {
        if let Some(line) = entry.as_str() {
            *entry = serde_json::Value::String(oxploy_domain::permissions::mask_env_line(line));
        }
    }
}

/// Inspect a Docker container by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/container/{id}",
    operation_id = "docker_inspect_container",
    tag = "docker",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn inspect_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    container_access::require_container_capability(
        &state,
        &auth,
        &id,
        server.server_id.as_deref(),
        Capability::Inspect,
    )
    .await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let result = ctx.docker().inspect_container(&id).await;
    ctx.close().await;
    let container =
        result.map_err(|e| ApiError::Upstream(format!("Failed to inspect container {id}: {e}")))?;

    let mut json = serde_json::to_value(&container)
        .map_err(|e| ApiError::Internal(format!("Failed to serialize container: {e}")))?;

    mask_container_env(&auth, &mut json);

    Ok(Json(json))
}

/// Start a stopped container.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/docker/containers/{id}/start",
    operation_id = "docker_start_container",
    tag = "docker",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn start_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    container_access::require_container_scope(
        &state,
        &auth,
        &id,
        server.server_id.as_deref(),
        Action::Execute,
    )
    .await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let result = ctx.docker().start_container_by_name(&id).await;
    ctx.close().await;
    result.map_err(|e| ApiError::Upstream(format!("Failed to start container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container started");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Stop a running container.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/docker/containers/{id}/stop",
    operation_id = "docker_stop_container",
    tag = "docker",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn stop_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    container_access::require_container_scope(
        &state,
        &auth,
        &id,
        server.server_id.as_deref(),
        Action::Execute,
    )
    .await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let result = ctx.docker().stop_container(&id, Some(30)).await;
    ctx.close().await;
    result.map_err(|e| ApiError::Upstream(format!("Failed to stop container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container stopped");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Restart a container.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/docker/containers/{id}/restart",
    operation_id = "docker_restart_container",
    tag = "docker",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn restart_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    container_access::require_container_scope(
        &state,
        &auth,
        &id,
        server.server_id.as_deref(),
        Action::Execute,
    )
    .await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let stop_res = ctx.docker().stop_container(&id, Some(10)).await;
    if let Err(e) = stop_res {
        ctx.close().await;
        return Err(ApiError::Upstream(format!("Failed to stop container {id}: {e}")));
    }
    let start_res = ctx.docker().start_container_by_name(&id).await;
    ctx.close().await;
    start_res.map_err(|e| ApiError::Upstream(format!("Failed to start container {id}: {e}")))?;

    tracing::info!(container_id = %id, "container restarted");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Pause a running container: freeze its processes where they are (RUN-036).
///
/// A Swarm server answers `422`, because a Swarm service has no paused state.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/docker/containers/{id}/pause",
    operation_id = "docker_pause_container",
    tag = "docker",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn pause_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    container_access::require_container_scope(
        &state,
        &auth,
        &id,
        server.server_id.as_deref(),
        Action::Execute,
    )
    .await?;

    switch_container(&state, server.server_id.as_deref(), &id, false).await?;
    tracing::info!(container_id = %id, "container paused");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Unpause a container: let its paused processes go on (RUN-036).
///
/// A Swarm server answers `422`, as it does to a pause.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/docker/containers/{id}/unpause",
    operation_id = "docker_unpause_container",
    tag = "docker",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unpause_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    container_access::require_container_scope(
        &state,
        &auth,
        &id,
        server.server_id.as_deref(),
        Action::Execute,
    )
    .await?;

    switch_container(&state, server.server_id.as_deref(), &id, true).await?;
    tracing::info!(container_id = %id, "container unpaused");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// What [`pause_container`] and [`unpause_container`] do on the container's
/// server: pause it, or let it go on when `unpause`. A Swarm server cannot:
/// it answers `422`, because a Swarm service has no paused state (RUN-036).
async fn switch_container(
    state: &AppState,
    server_id: Option<&str>,
    id: &str,
    unpause: bool,
) -> Result<(), ApiError> {
    let ctx = state.resolve_server(server_id).await?;
    let verb = if unpause { "unpause" } else { "pause" };
    let done = match ctx.runtime_target() {
        oxploy_domain::RuntimeTarget::Standalone => {
            let docker = ctx.docker();
            Some(if unpause {
                docker.unpause_container(id).await
            } else {
                docker.pause_container(id).await
            })
        }
        oxploy_domain::RuntimeTarget::Swarm => None,
    };
    ctx.close().await;
    match done {
        Some(result) => {
            result.map_err(|e| ApiError::Upstream(format!("Failed to {verb} container {id}: {e}")))
        }
        None => Err(super::pause_not_on_swarm(verb)),
    }
}

/// List all Docker images.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/images",
    operation_id = "docker_list_images",
    tag = "docker",
    params(ListDockerQuery),
    responses((status = OK, body = PaginatedResponse<DockerImageSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_images(
    auth: AuthUser,
    Query(query): Query<ListDockerQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<DockerImageSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;

    let ctx = state.resolve_server(query.server_id.as_deref()).await?;
    let result = ctx.docker().list_images().await;
    ctx.close().await;
    let images = result.map_err(|e| ApiError::Internal(format!("Failed to list images: {e}")))?;

    let params = query.pagination();
    let items: Vec<DockerImageSummary> = images.into_iter().map(DockerImageSummary::from).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// List all Docker networks.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/networks",
    operation_id = "docker_list_networks",
    tag = "docker",
    params(ListDockerQuery),
    responses((status = OK, body = PaginatedResponse<DockerNetworkSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_networks(
    auth: AuthUser,
    Query(query): Query<ListDockerQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<DockerNetworkSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;

    let ctx = state.resolve_server(query.server_id.as_deref()).await?;
    let result = ctx.docker().list_networks().await;
    ctx.close().await;
    let networks =
        result.map_err(|e| ApiError::Internal(format!("Failed to list networks: {e}")))?;

    let params = query.pagination();
    let items: Vec<DockerNetworkSummary> =
        networks.into_iter().map(DockerNetworkSummary::from).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// List all Docker volumes.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/volumes",
    operation_id = "docker_list_volumes",
    tag = "docker",
    params(ListDockerQuery),
    responses((status = OK, body = PaginatedResponse<DockerVolumeSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_volumes(
    auth: AuthUser,
    Query(query): Query<ListDockerQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<DockerVolumeSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;

    let ctx = state.resolve_server(query.server_id.as_deref()).await?;
    let result = ctx.docker().list_volumes().await;
    ctx.close().await;
    let volume_list =
        result.map_err(|e| ApiError::Internal(format!("Failed to list volumes: {e}")))?;

    let params = query.pagination();
    let volumes = volume_list.volumes.unwrap_or_default();
    let items: Vec<DockerVolumeSummary> =
        volumes.into_iter().map(DockerVolumeSummary::from).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Kill a container (immediate SIGKILL).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/docker/containers/{id}/kill",
    operation_id = "docker_kill_container",
    tag = "docker",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn kill_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    container_access::require_container_scope(
        &state,
        &auth,
        &id,
        server.server_id.as_deref(),
        Action::Execute,
    )
    .await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let result = ctx.docker().stop_container(&id, Some(0)).await;
    ctx.close().await;
    result.map_err(|e| ApiError::Internal(format!("Failed to kill container: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Remove a container.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/docker/containers/{id}",
    operation_id = "docker_remove_container",
    tag = "docker",
    params(("id" = String, Path), RemoveContainerParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<RemoveContainerParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    container_access::require_container_scope(
        &state,
        &auth,
        &id,
        params.server_id.as_deref(),
        Action::Delete,
    )
    .await?;
    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = ctx.docker().remove_container(&id, params.force).await;
    ctx.close().await;
    result.map_err(|e| ApiError::Internal(format!("Failed to remove container: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Query parameters for container removal.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct RemoveContainerParams {
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Get full container configuration (inspect).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/containers/{id}",
    operation_id = "docker_get_config",
    tag = "docker",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    container_access::require_container_capability(
        &state,
        &auth,
        &id,
        server.server_id.as_deref(),
        Capability::Inspect,
    )
    .await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let result = ctx.docker().inspect_container(&id).await;
    ctx.close().await;
    let inspect =
        result.map_err(|e| ApiError::Internal(format!("Failed to inspect container: {e}")))?;
    let mut json = serde_json::to_value(&inspect)
        .map_err(|e| ApiError::Internal(format!("Failed to serialize container: {e}")))?;
    mask_container_env(&auth, &mut json);
    Ok(Json(json))
}

/// Upload a file to a container via tar archive.
///
/// Accepts a tar archive as the raw request body. The `path` query parameter
/// specifies the destination directory inside the container. The archive is
/// extracted in-place.
///
/// `PUT /api/v1/docker/{id}/upload?path=/destination/dir`
///
/// With `filename`, the body is one file and is written under that name,
/// reduced to what is safe on a filesystem, into `path`; the container may be
/// on any server of the cluster (`server_id`). The destination is an absolute
/// directory without `..`, a null byte or a backslash, or the answer is `400`
/// (DCK-014).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/docker/containers/{id}/upload",
    operation_id = "docker_upload_file_to_container",
    tag = "docker",
    params(("id" = String, Path), UploadParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn upload_file_to_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<UploadParams>,
    _headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    container_access::require_container_capability(
        &state,
        &auth,
        &id,
        params.server_id.as_deref(),
        Capability::Terminal,
    )
    .await?;

    let dest_path = params.path.clone().unwrap_or_else(|| "/tmp".to_string());
    if !is_upload_directory(&dest_path) {
        return Err(ApiError::BadRequest(
            "path has to be an absolute directory of the container, without ..".to_owned(),
        ));
    }
    let file_name = params.filename.as_deref().map(oxploy_infra::upload::sanitize_upload_filename);
    if matches!(file_name, Some(None)) {
        return Err(ApiError::BadRequest(
            "filename is empty, only dots, or longer than 255 bytes".to_owned(),
        ));
    }

    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = match file_name {
        Some(Some(name)) => {
            ctx.docker().upload_file_to_container(&id, &dest_path, &name, &body, 0o644).await
        }
        _ => ctx.docker().upload_to_container(&id, &dest_path, body.to_vec()).await,
    };
    ctx.close().await;
    result.map_err(|e| ApiError::Internal(format!("Failed to upload to container: {e}")))?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "container_id": id,
        "path": dest_path,
        "size": body.len(),
    })))
}

/// Whether `path` can be the destination of an upload inside a container: an
/// absolute directory without `..`, a null byte or a backslash.
fn is_upload_directory(path: &str) -> bool {
    path == "/" || path.strip_prefix('/').is_some_and(oxploy_infra::upload::is_safe_upload_path)
}

/// Query parameters for file upload and container file explorer.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct UploadParams {
    /// Destination path inside the container.
    pub path: Option<String>,
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
    /// For an upload: the name to store the body under, as one file.
    #[serde(default)]
    pub filename: Option<String>,
}

// ---------------------------------------------------------------------------
// Container lookups (DCK-004): containers by app name, by label, and of an
// application or a compose stack
// ---------------------------------------------------------------------------

/// The label an application's containers carry, with the application's name.
const APP_NAME_LABEL: &str = "com.oxploy.app-name";

/// The label the containers of a compose stack carry, with the stack's project name.
const COMPOSE_PROJECT_LABEL: &str = "com.docker.compose.project";

/// Query parameters for finding containers by app name.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ContainersByAppNameQuery {
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
    /// The text a container's name has to hold.
    pub app_name: String,
}

/// Query parameters for finding containers by label.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ContainersByAppLabelQuery {
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
    /// The label key, for example `com.oxploy.app-name`.
    pub label_key: String,
    /// The value the label has to have.
    pub label_value: String,
}

/// The containers of a server whose names hold `app_name`, stopped ones too.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/containers/by-app-name",
    operation_id = "docker_get_containers_by_app_name",
    tag = "docker",
    params(ContainersByAppNameQuery),
    responses((status = OK, body = Vec<Value>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_containers_by_app_name(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<ContainersByAppNameQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let server_id = params.server_id.as_deref();
    let reach = container_access::reach(&state, &auth, server_id).await?;

    let ctx = state.resolve_server(server_id).await?;
    let result = ctx.docker().list_containers().await;
    ctx.close().await;
    let containers =
        result.map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;

    let matched = container_access::visible(&state, &auth, server_id, reach, containers)
        .await?
        .into_iter()
        .filter(|c| c.names.iter().flatten().any(|name| name.contains(&params.app_name)))
        .filter_map(|c| serde_json::to_value(c).ok())
        .collect();
    Ok(Json(matched))
}

/// The containers of a server that carry the label `label_key` with the value `label_value`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/containers/by-app-label",
    operation_id = "docker_get_containers_by_app_label",
    tag = "docker",
    params(ContainersByAppLabelQuery),
    responses((status = OK, body = Vec<Value>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_containers_by_app_label(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<ContainersByAppLabelQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    if params.label_key.is_empty() {
        return Err(ApiError::BadRequest("label_key is required".to_owned()));
    }
    let server_id = params.server_id.as_deref();
    containers_with_label(&state, &auth, server_id, &params.label_key, &params.label_value).await
}

/// The containers of the compose stack `app_name` on a server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/containers/stack/{app_name}",
    operation_id = "docker_get_stack_containers",
    tag = "docker",
    params(("app_name" = String, Path), ServerQuery),
    responses((status = OK, body = Vec<Value>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_stack_containers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(app_name): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let server_id = server.server_id.as_deref();
    containers_with_label(&state, &auth, server_id, COMPOSE_PROJECT_LABEL, &app_name).await
}

/// The containers of the application `app_name` on a server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/containers/service/{app_name}",
    operation_id = "docker_get_service_containers",
    tag = "docker",
    params(("app_name" = String, Path), ServerQuery),
    responses((status = OK, body = Vec<Value>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_service_containers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(app_name): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let server_id = server.server_id.as_deref();
    containers_with_label(&state, &auth, server_id, APP_NAME_LABEL, &app_name).await
}

/// The containers of a server that carry `label` with the value `value`.
async fn containers_with_label(
    state: &AppState,
    auth: &AuthUser,
    server_id: Option<&str>,
    label: &str,
    value: &str,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    let reach = container_access::reach(state, auth, server_id).await?;
    let ctx = state.resolve_server(server_id).await?;
    let result = ctx.docker().list_containers_by_label(&format!("{label}={value}")).await;
    ctx.close().await;
    let containers =
        result.map_err(|e| ApiError::Internal(format!("Failed to list containers: {e}")))?;
    let containers = container_access::visible(state, auth, server_id, reach, containers).await?;
    Ok(Json(containers.into_iter().filter_map(|c| serde_json::to_value(c).ok()).collect()))
}

// ---------------------------------------------------------------------------
// Events, health and the container file explorer (servers-monitoring task 9)
// ---------------------------------------------------------------------------

/// Query parameters for the events endpoint.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct EventsParams {
    /// Look-back window in seconds (default 300, capped at 3600).
    pub since: Option<u64>,
    /// Maximum number of events returned (default 100, capped at 500).
    pub limit: Option<usize>,
    /// Leave out the events of health checks (`exec_*` and `health_status`)
    /// before the limit is applied (default true).
    pub hide_health_checks: Option<bool>,
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Collect a bounded window of Docker daemon events.
///
/// Upstream exposes this as a tRPC subscription; oxploy's WebSocket surface
/// is fixed at six endpoints (CLAUDE.md invariant), so events are polled.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/events",
    operation_id = "docker_get_events",
    tag = "docker",
    params(EventsParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_events(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<EventsParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;

    let since = params.since.unwrap_or(300).min(3600);
    let limit = params.limit.unwrap_or(100).clamp(1, 500);
    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let hide = params.hide_health_checks.unwrap_or(true);
    let result = ctx.docker().recent_events(since, limit, hide).await;
    ctx.close().await;
    let events =
        result.map_err(|e| ApiError::Upstream(format!("failed to collect docker events: {e}")))?;

    let items: Vec<serde_json::Value> =
        events.iter().filter_map(|e| serde_json::to_value(e).ok()).collect();
    Ok(Json(serde_json::json!({ "events": items, "count": items.len() })))
}

/// Docker server health: ping + daemon version.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/health",
    operation_id = "docker_server_health",
    tag = "docker",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn server_health(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let ping_ok = ctx.docker().ping().await.is_ok();
    let version = if ping_ok {
        ctx.docker()
            .version()
            .await
            .ok()
            .and_then(|v| v.version)
            .map_or(serde_json::Value::Null, serde_json::Value::String)
    } else {
        serde_json::Value::Null
    };
    ctx.close().await;

    Ok(Json(serde_json::json!({
        "healthy": ping_ok,
        "version": version,
    })))
}

/// Quote a string for safe interpolation into a POSIX `sh -c` command.
///
/// Single-quote wrapping with `'\''` escaping — the container file explorer
/// passes user-supplied paths through `docker exec sh -c`, so every path
/// must be neutralized. Unit tested.
fn sh_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for c in value.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// List files in a directory inside a running container.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/containers/{id}/files",
    operation_id = "docker_explore_container_list",
    tag = "docker",
    params(("id" = String, Path), UploadParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn explore_container_list(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<UploadParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    container_access::require_container_capability(
        &state,
        &auth,
        &id,
        params.server_id.as_deref(),
        Capability::Terminal,
    )
    .await?;
    let path = params.path.unwrap_or_else(|| "/".to_string());
    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result =
        ctx.docker().exec_in_container(&id, "sh", &format!("ls -la {}", sh_quote(&path))).await;
    ctx.close().await;
    let result = result.map_err(|e| ApiError::Upstream(format!("failed to list files: {e}")))?;
    Ok(Json(serde_json::json!({
        "containerId": id,
        "path": path,
        "exitCode": result.exit_code,
        "stdout": result.stdout,
        "stderr": result.stderr,
    })))
}

/// Read a file inside a running container.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/containers/{id}/file",
    operation_id = "docker_explore_container_read",
    tag = "docker",
    params(("id" = String, Path), UploadParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn explore_container_read(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<UploadParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    container_access::require_container_capability(
        &state,
        &auth,
        &id,
        params.server_id.as_deref(),
        Capability::Terminal,
    )
    .await?;
    let path = params.path.clone().unwrap_or_default();
    if path.is_empty() {
        return Err(ApiError::BadRequest("path query parameter is required".into()));
    }
    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result =
        ctx.docker().exec_in_container(&id, "sh", &format!("cat {}", sh_quote(&path))).await;
    ctx.close().await;
    let result = result.map_err(|e| ApiError::Upstream(format!("failed to read file: {e}")))?;
    Ok(Json(serde_json::json!({
        "containerId": id,
        "path": path,
        "exitCode": result.exit_code,
        "content": result.stdout,
    })))
}

/// Request body for writing a file inside a container.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct WriteFileRequest {
    /// File content (plain text).
    pub content: String,
    /// Truncate-first semantics: base64 round-trip keeps content bytes
    /// intact through the `sh -c` layer.
    pub base64: Option<bool>,
}

/// Write (create or overwrite) a file inside a running container.
///
/// Content travels base64-encoded so arbitrary bytes never pass through
/// shell interpolation; only the (quoted) destination path does.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/docker/containers/{id}/file",
    operation_id = "docker_explore_container_write",
    tag = "docker",
    params(("id" = String, Path), UploadParams),
    request_body = WriteFileRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn explore_container_write(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<UploadParams>,
    Json(body): Json<WriteFileRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    container_access::require_container_capability(
        &state,
        &auth,
        &id,
        params.server_id.as_deref(),
        Capability::Terminal,
    )
    .await?;
    let path = params.path.clone().unwrap_or_default();
    if path.is_empty() {
        return Err(ApiError::BadRequest("path query parameter is required".into()));
    }

    let payload = if body.base64.unwrap_or(false) {
        body.content
    } else {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(body.content.as_bytes())
    };

    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = ctx
        .docker()
        .exec_in_container(
            &id,
            "sh",
            &format!("printf '%s' {} | base64 -d > {}", sh_quote(&payload), sh_quote(&path)),
        )
        .await;
    ctx.close().await;
    let result = result.map_err(|e| ApiError::Upstream(format!("failed to write file: {e}")))?;
    Ok(Json(serde_json::json!({
        "containerId": id,
        "path": path,
        "exitCode": result.exit_code,
        "ok": result.exit_code == 0,
    })))
}

/// Delete a file inside a running container.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/docker/containers/{id}/file",
    operation_id = "docker_explore_container_delete",
    tag = "docker",
    params(("id" = String, Path), UploadParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn explore_container_delete(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<UploadParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    container_access::require_container_capability(
        &state,
        &auth,
        &id,
        params.server_id.as_deref(),
        Capability::Terminal,
    )
    .await?;
    let path = params.path.clone().unwrap_or_default();
    if path.is_empty() {
        return Err(ApiError::BadRequest("path query parameter is required".into()));
    }
    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result =
        ctx.docker().exec_in_container(&id, "sh", &format!("rm -f -- {}", sh_quote(&path))).await;
    ctx.close().await;
    let result = result.map_err(|e| ApiError::Upstream(format!("failed to delete file: {e}")))?;
    Ok(Json(serde_json::json!({
        "containerId": id,
        "path": path,
        "exitCode": result.exit_code,
        "ok": result.exit_code == 0,
    })))
}

// ---------------------------------------------------------------------------
// Volume tools (servers-monitoring task 10)
// ---------------------------------------------------------------------------

/// Get a volume's full configuration (driver, options, labels, mountpoint).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/volumes/{name}/config",
    operation_id = "docker_get_volume_config",
    tag = "docker",
    params(("name" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_volume_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let result = ctx.docker().inspect_volume(&name).await;
    ctx.close().await;
    let volume =
        result.map_err(|e| ApiError::Upstream(format!("failed to inspect volume {name}: {e}")))?;
    Ok(Json(serde_json::to_value(&volume).unwrap_or_default()))
}

/// Compute a volume's on-disk size via a throwaway helper container.
///
/// `docker run --rm -v <name>:/v:ro busybox:stable du -sb /v` — on the local
/// host the volume name and path are passed as separate argv entries (no shell);
/// on a remote server the command runs through the server's SSH executor with
/// POSIX single-quote escaping.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/volumes/{name}/size",
    operation_id = "docker_get_volume_size",
    tag = "docker",
    params(("name" = String, Path), ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_volume_size(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let stdout = if ctx.is_local() {
        let output = ctx
            .docker()
            .cli_command()
            .args([
                "run".to_string(),
                "--rm".to_string(),
                "-v".to_string(),
                format!("{name}:/v:ro"),
                "busybox:stable".to_string(),
                "du".to_string(),
                "-sb".to_string(),
                "/v".to_string(),
            ])
            .output()
            .await;
        ctx.close().await;
        let output = output
            .map_err(|e| ApiError::Internal(format!("failed to run du helper container: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(ApiError::Upstream(format!("volume size probe failed: {stderr}")));
        }
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        let mount = format!("{name}:/v:ro");
        let cmd = format!("docker run --rm -v {} busybox:stable du -sb /v", sh_quote(&mount));
        let result = ctx.executor().exec(&cmd).await;
        ctx.close().await;
        let output = result
            .map_err(|e| ApiError::Internal(format!("failed to run du helper container: {e}")))?;
        if output.exit_code != 0 {
            return Err(ApiError::Upstream(format!("volume size probe failed: {}", output.stderr)));
        }
        output.stdout
    };

    let size_bytes = stdout.split_whitespace().next().and_then(|s| s.parse::<u64>().ok());

    Ok(Json(serde_json::json!({
        "volume": name,
        "sizeBytes": size_bytes,
    })))
}

/// Query parameters for volume removal.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct RemoveVolumeParams {
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Remove a Docker volume.
// Delete-consistency (run-6 round 5): a missing volume is a 404 like every
// other delete handler, not an upstream 502.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/docker/volumes/{name}",
    operation_id = "docker_delete_volume",
    tag = "docker",
    params(("name" = String, Path), RemoveVolumeParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_volume(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(params): Query<RemoveVolumeParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = ctx.docker().remove_volume(&name).await;
    ctx.close().await;
    if let Err(e) = result {
        if matches!(
            &e,
            oxploy_infra::error::InfraError::Docker(
                bollard::errors::Error::DockerResponseServerError { status_code: 404, .. }
            )
        ) {
            return Err(ApiError::NotFound(format!("volume {name} not found")));
        }
        return Err(ApiError::Upstream(format!("failed to remove volume {name}: {e}")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Volume file browser (DCK-007): a short-lived helper container per request,
// with every path held inside the volume
// ---------------------------------------------------------------------------

/// Query parameters of the volume file browser.
#[derive(Debug, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct VolumeFileParams {
    /// Path inside the volume, from its root (`/`).
    pub path: Option<String>,
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
    /// For a delete: has to be `true`.
    #[serde(default)]
    pub confirm: Option<bool>,
}

/// Request body for writing a file inside a volume.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct WriteVolumeFileRequest {
    /// File content: plain text, or base64 where `base64` is `true`.
    pub content: String,
    /// Whether `content` is base64.
    #[serde(default)]
    pub base64: bool,
}

/// The HTTP error for a failure of the browser: a bad path or a path leading
/// out of the volume is `400`, a missing one `404`, one of the wrong kind
/// `422`, a file too large `413`, and what Docker or the helper said `502`.
fn volume_file_error(error: VolumeFileError) -> ApiError {
    match error {
        VolumeFileError::InvalidInput(message) | VolumeFileError::OutsideVolume(message) => {
            ApiError::BadRequest(message)
        }
        VolumeFileError::NotFound(message) => ApiError::NotFound(message),
        VolumeFileError::WrongKind(message) => super::field_validation_error("path", message),
        VolumeFileError::TooLarge => ApiError::PayloadTooLarge(error.to_string()),
        VolumeFileError::Failed(message) => {
            ApiError::Upstream(format!("failed to browse the volume: {message}"))
        }
        VolumeFileError::Infra(source) => {
            ApiError::Upstream(format!("failed to browse the volume: {source}"))
        }
    }
}

/// The volume of the request, checked, with the path asked for (`/` where none).
fn volume_path(name: &str, params: &VolumeFileParams) -> Result<String, ApiError> {
    if !volume_files::is_volume_name(name) {
        return Err(volume_file_error(VolumeFileError::InvalidInput(format!(
            "{name} is not the name of a Docker volume"
        ))));
    }
    let path = params.path.clone().unwrap_or_else(|| "/".to_string());
    volume_files::contained_path(&path).map_err(volume_file_error)?;
    Ok(path)
}

/// List a directory of a Docker volume.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/volumes/{name}/files",
    operation_id = "docker_explore_volume_list",
    tag = "docker",
    params(("name" = String, Path), VolumeFileParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn explore_volume_list(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(params): Query<VolumeFileParams>,
) -> Result<Json<VolumeListing>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    auth.require_capability(CapabilityResource::Server, Capability::Terminal)?;
    tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    let path = volume_path(&name, &params)?;

    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = volume_files::list_files(ctx.docker(), &name, &path).await;
    ctx.close().await;
    result.map(Json).map_err(volume_file_error)
}

/// Read a file of a Docker volume: its first 512 KiB, base64-encoded.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/docker/volumes/{name}/file",
    operation_id = "docker_explore_volume_read",
    tag = "docker",
    params(("name" = String, Path), VolumeFileParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn explore_volume_read(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(params): Query<VolumeFileParams>,
) -> Result<Json<VolumeFile>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    auth.require_capability(CapabilityResource::Server, Capability::Terminal)?;
    tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    let path = volume_path(&name, &params)?;

    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = volume_files::read_file(ctx.docker(), &name, &path).await;
    ctx.close().await;
    result.map(Json).map_err(volume_file_error)
}

/// Write (create or truncate) a file of a Docker volume, at most 512 KiB.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/docker/volumes/{name}/file",
    operation_id = "docker_explore_volume_write",
    tag = "docker",
    params(("name" = String, Path), VolumeFileParams),
    request_body = WriteVolumeFileRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn explore_volume_write(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(params): Query<VolumeFileParams>,
    Json(body): Json<WriteVolumeFileRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    auth.require_capability(CapabilityResource::Server, Capability::Terminal)?;
    tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    let path = volume_path(&name, &params)?;
    if path == "/" {
        return Err(ApiError::BadRequest(
            "path has to name a file, not the root of the volume".into(),
        ));
    }
    let content = if body.base64 {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(body.content.as_bytes())
            .map_err(|e| ApiError::BadRequest(format!("content is not base64: {e}")))?
    } else {
        body.content.into_bytes()
    };

    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = volume_files::write_file(ctx.docker(), &name, &path, &content).await;
    ctx.close().await;
    result.map_err(volume_file_error)?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "volume": name,
        "path": path,
        "size": content.len(),
    })))
}

/// Delete a file or a directory of a Docker volume. The request needs `confirm: true`;
/// the root of the volume is refused.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/docker/volumes/{name}/file",
    operation_id = "docker_explore_volume_delete",
    tag = "docker",
    params(("name" = String, Path), VolumeFileParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn explore_volume_delete(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(params): Query<VolumeFileParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    auth.require_capability(CapabilityResource::Server, Capability::Terminal)?;
    tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    let path = volume_path(&name, &params)?;
    if params.confirm != Some(true) {
        return Err(super::field_validation_error(
            "confirm",
            "must be true: the file or directory is removed from the volume, a directory with everything in it".to_owned(),
        ));
    }

    let ctx = state.resolve_server(params.server_id.as_deref()).await?;
    let result = volume_files::delete_file(ctx.docker(), &name, &path).await;
    ctx.close().await;
    result.map_err(volume_file_error)?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "volume": name,
        "path": path,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------------------
    // RemoveContainerParams
    // ---------------------------------------------------------------------------

    #[test]
    fn test_remove_container_params_default_deserialize() {
        let params: RemoveContainerParams = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(!params.force);
    }

    #[test]
    fn test_remove_container_params_force_true() {
        let params: RemoveContainerParams =
            serde_json::from_value(serde_json::json!({"force": true})).unwrap();
        assert!(params.force);
    }

    #[test]
    fn test_remove_container_params_force_false() {
        let params: RemoveContainerParams =
            serde_json::from_value(serde_json::json!({"force": false})).unwrap();
        assert!(!params.force);
    }

    #[test]
    fn test_remove_container_params_force_string_rejects() {
        let result: Result<RemoveContainerParams, _> =
            serde_json::from_value(serde_json::json!({"force": "yes"}));
        assert!(result.is_err());
    }

    #[test]
    fn test_remove_container_params_extra_fields_ignored() {
        let params: RemoveContainerParams = serde_json::from_value(serde_json::json!({
            "force": true,
            "unexpected": "data"
        }))
        .unwrap();
        assert!(params.force);
    }

    #[test]
    fn test_remove_container_params_from_query_string() {
        // Simulates ?force=true in a query string.
        let params: RemoveContainerParams = serde_urlencoded::from_str("force=true").unwrap();
        assert!(params.force);
    }

    #[test]
    fn test_remove_container_params_empty_query_string() {
        let params: RemoveContainerParams = serde_urlencoded::from_str("").unwrap();
        assert!(!params.force);
    }

    // ---------------------------------------------------------------------------
    // UploadParams
    // ---------------------------------------------------------------------------

    #[test]
    fn test_upload_params_with_path() {
        let params: UploadParams =
            serde_json::from_value(serde_json::json!({"path": "/var/www"})).unwrap();
        assert_eq!(params.path.as_deref(), Some("/var/www"));
    }

    #[test]
    fn test_upload_params_path_missing() {
        let params: UploadParams = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(params.path.is_none());
    }

    #[test]
    fn test_upload_params_path_null() {
        let params: UploadParams =
            serde_json::from_value(serde_json::json!({"path": null})).unwrap();
        assert!(params.path.is_none());
    }

    #[test]
    fn test_upload_params_empty_string_path() {
        let params: UploadParams = serde_json::from_value(serde_json::json!({"path": ""})).unwrap();
        // Empty string is still Some("")
        assert_eq!(params.path.as_deref(), Some(""));
    }

    #[test]
    fn test_upload_params_from_query_string() {
        let params: UploadParams = serde_urlencoded::from_str("path=/app/uploads").unwrap();
        assert_eq!(params.path.as_deref(), Some("/app/uploads"));
    }

    #[test]
    fn test_upload_params_from_query_string_no_path() {
        let params: UploadParams = serde_urlencoded::from_str("").unwrap();
        assert!(params.path.is_none());
    }

    #[test]
    fn test_upload_params_extra_fields_ignored() {
        let params: UploadParams = serde_json::from_value(serde_json::json!({
            "path": "/tmp",
            "size": 1024
        }))
        .unwrap();
        assert_eq!(params.path.as_deref(), Some("/tmp"));
    }

    // ---------------------------------------------------------------------------
    // Response JSON patterns (the handlers return serde_json::Value)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_ok_response_serialization() {
        let value = serde_json::json!({"ok": true});
        let serialized = serde_json::to_string(&value).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["ok"], true);
    }

    #[test]
    fn test_upload_response_shape() {
        let value = serde_json::json!({
            "ok": true,
            "container_id": "abc123",
            "path": "/var/www",
            "size": 4096
        });
        assert_eq!(value["ok"], true);
        assert_eq!(value["container_id"], "abc123");
        assert_eq!(value["path"], "/var/www");
        assert_eq!(value["size"], 4096);
    }

    #[test]
    fn test_ok_response_roundtrip() {
        let original = serde_json::json!({"ok": true});
        let serialized = serde_json::to_vec(&original).unwrap();
        let deserialized: serde_json::Value = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(original, deserialized);
    }

    #[test]
    fn test_empty_json_object_roundtrip() {
        let original = serde_json::json!({});
        let serialized = serde_json::to_string(&original).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(original, deserialized);
    }
}

#[cfg(test)]
mod env_mask_tests {
    use super::mask_container_env;
    use crate::extractors::AuthUser;

    #[test]
    fn a_token_without_read_sensitive_sees_no_environment_values() {
        let auth = AuthUser::test_token("read");
        let mut json = serde_json::json!({ "Config": { "Env": ["SECRET=hunter2"] } });
        mask_container_env(&auth, &mut json);
        assert!(!json.to_string().contains("hunter2"), "{json}");
    }
}
