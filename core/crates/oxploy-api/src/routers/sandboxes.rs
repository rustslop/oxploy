//! Sandboxes and preview gateway (P26, AIX-004/AIX-005/AIX-006).
//!
//! Threat model: sandboxes run untrusted code. They NEVER mount the Docker
//! socket, never use host networking, default to no egress (NetworkMode none),
//! have CPU/memory limits and a hard timeout. Preview gateway is off until
//! explicitly enabled per sandbox and requires a random access token. No node
//! hosts sandboxes until OXPLOY_SANDBOXES_ENABLED=true is set.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::ai_gateway as svc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::instrument;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SandboxResponse {
    pub id: String,
    pub project_id: String,
    pub provider: String,
    pub status: String,
    pub image: String,
    pub egress_allowlist: Value,
    pub cpu_limit_millicores: i32,
    pub memory_mb: i32,
    pub timeout_seconds: i32,
    pub preview_enabled: bool,
    pub expires_at: Option<String>,
}

fn to_resp(m: oxploy_infra::db::entities::sandbox::Model) -> SandboxResponse {
    SandboxResponse {
        id: m.id,
        project_id: m.project_id,
        provider: m.provider,
        status: m.status,
        image: m.image,
        egress_allowlist: m.egress_allowlist_json,
        cpu_limit_millicores: m.cpu_limit_millicores,
        memory_mb: m.memory_mb,
        timeout_seconds: m.timeout_seconds,
        preview_enabled: m.preview_enabled,
        expires_at: m.expires_at.map(|t| t.to_string()),
    }
}

async fn ensure_project(state: &AppState, project_id: &str) -> Result<(), ApiError> {
    oxploy_infra::db::services::core::find_project_by_id(&state.db, project_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Project {project_id} not found")))?;
    Ok(())
}

fn sandboxes_enabled() -> bool {
    std::env::var("OXPLOY_SANDBOXES_ENABLED").ok().as_deref() == Some("true")
}

fn firecracker_available() -> bool {
    std::path::Path::new("/dev/kvm").exists()
        && std::env::var("OXPLOY_FIRECRACKER_BIN").ok().is_some()
}

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateSandboxRequest {
    #[garde(length(min = 1, max = 255))]
    pub image: String,
    #[garde(length(max = 32))]
    pub provider: Option<String>,
    #[garde(skip)]
    pub egress_allowlist: Option<Vec<String>>,
    #[garde(range(min = 100, max = 16000))]
    pub cpu_limit_millicores: Option<i32>,
    #[garde(range(min = 64, max = 65536))]
    pub memory_mb: Option<i32>,
    #[garde(range(min = 10, max = 3600))]
    pub timeout_seconds: Option<i32>,
}

/// Create sandbox.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/sandboxes", operation_id = "sandbox_create", tag = "sandboxes", params(("id" = String, Path)), request_body = CreateSandboxRequest, responses((status = 200, body = SandboxResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_sandbox(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateSandboxRequest>,
) -> Result<Json<SandboxResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    ensure_project(&state, &project_id).await?;
    if !sandboxes_enabled() {
        return Err(ApiError::Forbidden("Sandboxes are disabled on this node. Set OXPLOY_SANDBOXES_ENABLED=true on a dedicated node to enable.".into()));
    }
    let provider = body.provider.unwrap_or_else(|| "docker".to_owned());
    if provider == "firecracker" && !firecracker_available() {
        return Err(ApiError::Validation { fields: std::collections::HashMap::from([("provider".to_owned(), vec!["Firecracker sandboxes require /dev/kvm and OXPLOY_FIRECRACKER_BIN on this host".to_owned()])]) });
    }
    if provider != "docker" && provider != "firecracker" {
        return Err(ApiError::BadRequest("provider must be docker or firecracker".into()));
    }
    let egress = serde_json::to_value(body.egress_allowlist.unwrap_or_default())
        .unwrap_or_else(|_| serde_json::json!([]));
    let model = svc::create_sandbox(
        &state.db,
        project_id,
        provider.clone(),
        body.image.clone(),
        egress,
        body.cpu_limit_millicores.unwrap_or(500),
        body.memory_mb.unwrap_or(512),
        body.timeout_seconds.unwrap_or(300),
    )
    .await?;
    // For docker provider we create a real container with no docker socket, no host net, NetworkMode none by default.
    let model = if provider == "docker" {
        provision_docker_sandbox(&state, model).await?
    } else {
        // Firecracker provisioning is host-specific; record as created/pending.
        svc::set_sandbox_status(&state.db, &model.id, "pending_kvm", None).await?.unwrap_or(model)
    };
    Ok(Json(to_resp(model)))
}

async fn provision_docker_sandbox(
    state: &AppState,
    model: oxploy_infra::db::entities::sandbox::Model,
) -> Result<oxploy_infra::db::entities::sandbox::Model, ApiError> {
    // Safety: never mount docker socket, never host network, no privileged.
    // Default-deny egress by using NetworkMode "none".
    let allow: Vec<String> =
        serde_json::from_value(model.egress_allowlist_json.clone()).unwrap_or_default();
    let network_mode = if allow.is_empty() { "none".to_owned() } else { "bridge".to_owned() }; // allowlist present: bridge, no published ports; production egress filtering is firewall policy.
    let docker = bollard::Docker::connect_with_local_defaults()
        .map_err(|e| ApiError::Unavailable(format!("docker unavailable: {e}")))?;
    // Best-effort pull so a fresh node can run the requested image.
    {
        use futures_util::StreamExt;
        let mut pull = docker.create_image(
            Some(
                bollard::query_parameters::CreateImageOptionsBuilder::default()
                    .from_image(model.image.clone())
                    .build(),
            ),
            None,
            None,
        );
        while let Some(_msg) = pull.next().await {}
    }
    let name = format!("oxploy-sbx-{}", model.id);
    let labels = std::collections::HashMap::from([
        ("oxploy.sandbox".to_owned(), "true".to_owned()),
        ("oxploy.sandbox.id".to_owned(), model.id.clone()),
        ("oxploy.sandbox.project_id".to_owned(), model.project_id.clone()),
    ]);
    let host_config = bollard::service::HostConfig {
        network_mode: Some(network_mode),
        memory: Some(i64::from(model.memory_mb) * 1024 * 1024),
        nano_cpus: Some(i64::from(model.cpu_limit_millicores) * 1_000_000),
        auto_remove: Some(false),
        privileged: Some(false),
        // No binds, no docker.sock.
        binds: Some(vec![]),
        ..Default::default()
    };
    let config = bollard::models::ContainerCreateBody {
        image: Some(model.image.clone()),
        cmd: Some(vec!["sleep".to_owned(), model.timeout_seconds.to_string()]),
        labels: Some(labels),
        host_config: Some(host_config),
        network_disabled: Some(allow.is_empty()),
        ..Default::default()
    };
    let _ = docker
        .create_container(
            Some(
                bollard::query_parameters::CreateContainerOptionsBuilder::default()
                    .name(&name)
                    .build(),
            ),
            config,
        )
        .await
        .map_err(|e| ApiError::Internal(format!("create sandbox container: {e}")))?;
    docker
        .start_container(&name, None)
        .await
        .map_err(|e| ApiError::Internal(format!("start sandbox container: {e}")))?;
    let updated = svc::set_sandbox_status(&state.db, &model.id, "running", Some(name))
        .await?
        .unwrap_or(model);
    Ok(updated)
}

/// List sandboxes.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/sandboxes", operation_id = "sandbox_list", tag = "sandboxes", params(("id" = String, Path)), responses((status = 200, body = Vec<SandboxResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_sandboxes(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<SandboxResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let items = svc::list_sandboxes(&state.db, &project_id).await?;
    Ok(Json(items.into_iter().map(to_resp).collect()))
}

/// Get sandbox.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/sandboxes/{sandbox_id}", operation_id = "sandbox_get", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path)), responses((status = 200, body = SandboxResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn get_sandbox(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
) -> Result<Json<SandboxResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(sbx) = svc::find_sandbox(&state.db, &sandbox_id).await? else {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    };
    if sbx.project_id != project_id {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    }
    Ok(Json(to_resp(sbx)))
}

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ExecRequest {
    #[garde(length(min = 1, max = 8192))]
    pub command: String,
}

/// Exec sandbox.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/sandboxes/{sandbox_id}/exec", operation_id = "sandbox_exec", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path)), request_body = ExecRequest, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn exec_sandbox(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
    Json(body): Json<ExecRequest>,
) -> Result<Json<Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    ensure_project(&state, &project_id).await?;
    let Some(sbx) = svc::find_sandbox(&state.db, &sandbox_id).await? else {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    };
    if sbx.project_id != project_id {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    }
    if sbx.status != "running" {
        return Err(ApiError::Conflict("Sandbox is not running".into()));
    }
    if let Some(exp) = sbx.expires_at
        && exp < time::OffsetDateTime::now_utc()
    {
        let _ = stop_container(&state, &sbx).await;
        return Err(ApiError::Conflict("Sandbox expired".into()));
    }
    let container = sbx
        .container_id
        .clone()
        .ok_or_else(|| ApiError::Conflict("Sandbox has no container".into()))?;
    let docker = bollard::Docker::connect_with_local_defaults()
        .map_err(|e| ApiError::Unavailable(format!("docker unavailable: {e}")))?;
    let exec = docker
        .create_exec(
            &container,
            bollard::exec::CreateExecOptions::<String> {
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                cmd: Some(vec!["sh".to_owned(), "-lc".to_owned(), body.command]),
                ..Default::default()
            },
        )
        .await
        .map_err(|e| ApiError::Internal(format!("exec create: {e}")))?;
    let started = docker
        .start_exec(&exec.id, None)
        .await
        .map_err(|e| ApiError::Internal(format!("exec start: {e}")))?;
    let mut out = String::new();
    if let bollard::exec::StartExecResults::Attached { mut output, .. } = started {
        use futures_util::StreamExt;
        while let Some(Ok(msg)) = output.next().await {
            out.push_str(&msg.to_string());
            if out.len() > 64 * 1024 {
                break;
            }
        }
    }
    Ok(Json(serde_json::json!({"output": out})))
}

async fn stop_container(
    state: &AppState,
    sbx: &oxploy_infra::db::entities::sandbox::Model,
) -> Result<(), ApiError> {
    if let Some(container) = &sbx.container_id
        && let Ok(docker) = bollard::Docker::connect_with_local_defaults()
    {
        let _ = docker
            .stop_container(
                container,
                Some(bollard::query_parameters::StopContainerOptionsBuilder::default().build()),
            )
            .await;
        let _ = docker
            .remove_container(
                container,
                Some(
                    bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                        .force(true)
                        .build(),
                ),
            )
            .await;
    }
    let _ = svc::set_sandbox_status(&state.db, &sbx.id, "stopped", None).await;
    Ok(())
}

/// Stop sandbox.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/sandboxes/{sandbox_id}/stop", operation_id = "sandbox_stop", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path)), responses((status = 200, body = SandboxResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn stop_sandbox(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
) -> Result<Json<SandboxResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(sbx) = svc::find_sandbox(&state.db, &sandbox_id).await? else {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    };
    if sbx.project_id != project_id {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    }
    stop_container(&state, &sbx).await?;
    let sbx = svc::find_sandbox(&state.db, &sandbox_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Sandbox not found".into()))?;
    Ok(Json(to_resp(sbx)))
}

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    #[garde(range(min = 1, max = 65535))]
    pub port: i32,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PreviewResponse {
    pub id: String,
    pub sandbox_id: String,
    pub port: i32,
    pub enabled: bool,
    pub token: String,
    pub path: String,
}

/// Create preview.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/sandboxes/{sandbox_id}/preview", operation_id = "sandbox_preview_create", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path)), request_body = PreviewRequest, responses((status = 200, body = PreviewResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_preview(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
    Json(body): Json<PreviewRequest>,
) -> Result<Json<PreviewResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    ensure_project(&state, &project_id).await?;
    let Some(sbx) = svc::find_sandbox(&state.db, &sandbox_id).await? else {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    };
    if sbx.project_id != project_id {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    }
    if !sandboxes_enabled() {
        return Err(ApiError::Forbidden(
            "Sandbox previews are disabled (sandboxes disabled on this node)".into(),
        ));
    }
    let token = format!("sbxp_{}", uuid::Uuid::new_v4().simple());
    let (model, secret) =
        svc::create_sandbox_preview(&state.db, sandbox_id.clone(), body.port, &token).await?;
    let path = format!("/api/v1/sandbox-preview/{}/{}", model.id, secret);
    Ok(Json(PreviewResponse {
        id: model.id,
        sandbox_id,
        port: model.port,
        enabled: model.enabled,
        token: secret,
        path,
    }))
}

/// Access preview.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/sandbox-preview/{preview_id}/{token}", operation_id = "sandbox_preview_access", tag = "sandboxes", params(("preview_id" = String, Path), ("token" = String, Path)), responses((status = 200, body = Object)))]
pub async fn access_preview(
    State(state): State<AppState>,
    Path((_preview_id, token)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    if !sandboxes_enabled() {
        return Err(ApiError::Forbidden("Sandbox previews are disabled".into()));
    }
    let Some(preview) = svc::find_sandbox_preview_by_token(&state.db, &token).await? else {
        return Err(ApiError::NotFound("Preview not found".into()));
    };
    if !preview.enabled {
        return Err(ApiError::Forbidden("Preview disabled".into()));
    }
    let Some(sbx) = svc::find_sandbox(&state.db, &preview.sandbox_id).await? else {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    };
    // Minimal gateway response: proves tokenized access + sandbox binding.
    // Full reverse-proxy streaming is environment-specific; this endpoint is
    // intentionally simple and safe (no unauthenticated panel data).
    Ok(Json(
        serde_json::json!({"ok": true, "sandbox_id": sbx.id, "port": preview.port, "status": sbx.status}),
    ))
}
