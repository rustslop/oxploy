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
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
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

fn sandbox_name(id: &str) -> String {
    format!("oxploy-sbx-{id}")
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
        return Err(ApiError::Forbidden(
            "Sandboxes are disabled on this node. Set OXPLOY_SANDBOXES_ENABLED=true on a dedicated node to enable."
                .into(),
        ));
    }
    let provider = body.provider.unwrap_or_else(|| "docker".to_owned());
    if provider == "firecracker" && !firecracker_available() {
        return Err(ApiError::Validation {
            fields: std::collections::HashMap::from([(
                "provider".to_owned(),
                vec![
                    "Firecracker sandboxes require /dev/kvm and OXPLOY_FIRECRACKER_BIN on this host"
                        .to_owned(),
                ],
            )]),
        });
    }
    if provider != "docker" && provider != "firecracker" {
        return Err(ApiError::BadRequest("provider must be docker or firecracker".into()));
    }
    let allow: Vec<String> = body
        .egress_allowlist
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    let egress = serde_json::to_value(&allow).unwrap_or_else(|_| serde_json::json!([]));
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
        provision_docker_sandbox(&state.db, model, allow).await?
    } else {
        // Firecracker provisioning is host-specific; record as created/pending.
        svc::set_sandbox_status(&state.db, &model.id, "pending_kvm", None).await?.unwrap_or(model)
    };
    Ok(Json(to_resp(model)))
}

fn validate_egress_entry(entry: &str) -> Result<(), ApiError> {
    let ok = !entry.is_empty()
        && entry.len() <= 253
        && entry
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '/' | '_'));
    if !ok {
        return Err(ApiError::BadRequest(format!("invalid egress allowlist entry: {entry}")));
    }
    Ok(())
}

async fn apply_egress_rules(
    docker: &bollard::Docker,
    container: &str,
    allowlist: &[String],
    sandbox_id: &str,
) -> Result<(), ApiError> {
    // Default-deny egress from the sandbox container IP. Allow only explicit destinations.
    let inspect = docker
        .inspect_container(container, None)
        .await
        .map_err(|e| ApiError::Internal(format!("inspect sandbox for egress: {e}")))?;
    let mut container_ip: Option<String> = None;
    if let Some(net) = inspect.network_settings.and_then(|n| n.networks) {
        for (_name, cfg) in net {
            if let Some(ip) = cfg.ip_address {
                if !ip.is_empty() {
                    container_ip = Some(ip);
                    break;
                }
            }
        }
    }
    let container_ip = container_ip.ok_or_else(|| {
        ApiError::Internal("sandbox has no network IP for egress enforcement".into())
    })?;
    let comment = format!("oxploy-sbx-{sandbox_id}");
    // Insert DROP rule for this container (default deny).
    let out = std::process::Command::new("iptables")
        .args([
            "-I",
            "DOCKER-USER",
            "-s",
            &container_ip,
            "-m",
            "comment",
            "--comment",
            &comment,
            "-j",
            "DROP",
        ])
        .output()
        .map_err(|e| {
            ApiError::Unavailable(format!("iptables unavailable for egress enforcement: {e}"))
        })?;
    if !out.status.success() {
        return Err(ApiError::Unavailable(format!(
            "egress enforcement failed (iptables): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    // Allow established/related.
    let _ = std::process::Command::new("iptables")
        .args([
            "-I",
            "DOCKER-USER",
            "-s",
            &container_ip,
            "-m",
            "conntrack",
            "--ctstate",
            "ESTABLISHED,RELATED",
            "-m",
            "comment",
            "--comment",
            &comment,
            "-j",
            "ACCEPT",
        ])
        .output();
    for dest in allowlist {
        validate_egress_entry(dest)?;
        let mut ips: Vec<String> = Vec::new();
        if dest.parse::<std::net::IpAddr>().is_ok()
            || (dest.contains('/') && dest.split('/').count() == 2)
        {
            // CIDR-like; iptables validates the actual value.
            ips.push(dest.clone());
        } else {
            use std::net::ToSocketAddrs;
            let addrs = format!("{dest}:443").to_socket_addrs().map_err(|e| {
                ApiError::BadRequest(format!("cannot resolve egress allowlist host {dest}: {e}"))
            })?;
            for a in addrs {
                ips.push(a.ip().to_string());
            }
            if ips.is_empty() {
                return Err(ApiError::BadRequest(format!(
                    "egress allowlist host {dest} resolved to no addresses"
                )));
            }
        }
        for ip in ips {
            let out = std::process::Command::new("iptables")
                .args([
                    "-I",
                    "DOCKER-USER",
                    "-s",
                    &container_ip,
                    "-d",
                    &ip,
                    "-m",
                    "comment",
                    "--comment",
                    &comment,
                    "-j",
                    "ACCEPT",
                ])
                .output()
                .map_err(|e| ApiError::Unavailable(format!("iptables unavailable: {e}")))?;
            if !out.status.success() {
                return Err(ApiError::Unavailable(format!(
                    "egress allowlist rule failed for {ip}: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
        }
    }
    Ok(())
}

fn remove_egress_rules(sandbox_id: &str) {
    let comment = format!("oxploy-sbx-{sandbox_id}");
    for _ in 0..64 {
        let list = std::process::Command::new("iptables").args(["-S", "DOCKER-USER"]).output();
        let Ok(list) = list else { break };
        let text = String::from_utf8_lossy(&list.stdout);
        let mut removed = false;
        for line in text.lines() {
            if line.contains(&comment) {
                let del = line.replacen("-A ", "-D ", 1);
                let args: Vec<&str> = del.split_whitespace().collect();
                if !args.is_empty() {
                    let _ = std::process::Command::new("iptables").args(&args).output();
                    removed = true;
                    break;
                }
            }
        }
        if !removed {
            break;
        }
    }
}

async fn provision_docker_sandbox(
    db: &sea_orm::DatabaseConnection,
    model: oxploy_infra::db::entities::sandbox::Model,
    allow: Vec<String>,
) -> Result<oxploy_infra::db::entities::sandbox::Model, ApiError> {
    // Safety: never mount docker socket, never host network, no privileged.
    let docker = bollard::Docker::connect_with_local_defaults()
        .map_err(|e| ApiError::Unavailable(format!("docker unavailable: {e}")))?;
    // Best-effort pull so a fresh node can run the requested image.
    {
        use futures_util::StreamExt;
        let mut pull = docker.create_image(
            Some(
                bollard::query_parameters::CreateImageOptionsBuilder::default()
                    .from_image(&model.image)
                    .build(),
            ),
            None,
            None,
        );
        while let Some(_msg) = pull.next().await {}
    }
    let name = sandbox_name(&model.id);
    let labels = std::collections::HashMap::from([
        ("oxploy.sandbox".to_owned(), "true".to_owned()),
        ("oxploy.sandbox.id".to_owned(), model.id.clone()),
        ("oxploy.sandbox.project_id".to_owned(), model.project_id.clone()),
    ]);

    // Egress: empty allowlist => NetworkMode none (hard deny). Non-empty => bridge
    // with iptables default-deny rules allowing only listed destinations.
    // We use the default bridge and enforce deny-by-source-ip (fail closed).
    let (network_mode, network_disabled) = if allow.is_empty() {
        ("none".to_owned(), Some(true))
    } else {
        ("bridge".to_owned(), Some(false))
    };

    let host_config = bollard::service::HostConfig {
        network_mode: Some(network_mode),
        memory: Some(i64::from(model.memory_mb) * 1024 * 1024),
        nano_cpus: Some(i64::from(model.cpu_limit_millicores) * 1_000_000),
        auto_remove: Some(false),
        privileged: Some(false),
        // No binds, no docker.sock.
        binds: Some(vec![]),
        cap_drop: Some(vec!["ALL".to_owned()]),
        cap_add: Some(vec![
            "CHOWN".to_owned(),
            "DAC_OVERRIDE".to_owned(),
            "FOWNER".to_owned(),
            "SETGID".to_owned(),
            "SETUID".to_owned(),
        ]),
        security_opt: Some(vec!["no-new-privileges:true".to_owned()]),
        pids_limit: Some(512),
        ..Default::default()
    };
    let config = bollard::models::ContainerCreateBody {
        image: Some(model.image.clone()),
        // Keep container alive; timeout is enforced by API deadline + reaper.
        cmd: Some(vec!["sleep".to_owned(), "infinity".to_owned()]),
        labels: Some(labels),
        host_config: Some(host_config),
        network_disabled,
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
        .start_container(&name, None::<bollard::query_parameters::StartContainerOptions>)
        .await
        .map_err(|e| ApiError::Internal(format!("start sandbox container: {e}")))?;

    // Enforce egress allowlist (default-deny). Fail closed on error.
    if !allow.is_empty() {
        if let Err(e) = apply_egress_rules(&docker, &name, &allow, &model.id).await {
            let _ = docker
                .remove_container(
                    &name,
                    Some(
                        bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                            .force(true)
                            .build(),
                    ),
                )
                .await;
            remove_egress_rules(&model.id);
            return Err(e);
        }
    }

    // Record the hard deadline in DB (already set) and keep status running.
    let updated =
        svc::set_sandbox_status(db, &model.id, "running", Some(name)).await?.unwrap_or(model);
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
    /// Allocate a pseudo-TTY for the command.
    #[garde(skip)]
    pub tty: Option<bool>,
}

fn remaining_timeout(
    sbx: &oxploy_infra::db::entities::sandbox::Model,
) -> Result<std::time::Duration, ApiError> {
    if let Some(exp) = sbx.expires_at {
        let now = time::OffsetDateTime::now_utc();
        if exp <= now {
            return Err(ApiError::Conflict("Sandbox expired".into()));
        }
        let rem = exp - now;
        let secs = rem.whole_seconds().max(1) as u64;
        return Ok(std::time::Duration::from_secs(
            secs.min(u64::from(sbx.timeout_seconds.max(1) as u32)),
        ));
    }
    Ok(std::time::Duration::from_secs(u64::from(sbx.timeout_seconds.max(1) as u32)))
}

async fn load_running_sandbox(
    state: &AppState,
    project_id: &str,
    sandbox_id: &str,
) -> Result<oxploy_infra::db::entities::sandbox::Model, ApiError> {
    ensure_project(&state, project_id).await?;
    let Some(sbx) = svc::find_sandbox(&state.db, sandbox_id).await? else {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    };
    if sbx.project_id != project_id {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    }
    if sbx.status != "running" {
        return Err(ApiError::Conflict("Sandbox is not running".into()));
    }
    // Hard timeout: if expired, stop and refuse.
    if let Some(exp) = sbx.expires_at {
        if exp < time::OffsetDateTime::now_utc() {
            let _ = stop_container(&state, &sbx).await;
            return Err(ApiError::Conflict("Sandbox expired".into()));
        }
    }
    Ok(sbx)
}

async fn docker_exec_output(
    container: &str,
    command: &str,
    tty: bool,
    timeout: std::time::Duration,
) -> Result<(String, i64), ApiError> {
    let docker = bollard::Docker::connect_with_local_defaults()
        .map_err(|e| ApiError::Unavailable(format!("docker unavailable: {e}")))?;
    let exec = docker
        .create_exec(
            container,
            bollard::exec::CreateExecOptions::<String> {
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                tty: Some(tty),
                cmd: Some(vec!["sh".to_owned(), "-lc".to_owned(), command.to_owned()]),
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
    let collect = async {
        if let bollard::exec::StartExecResults::Attached { mut output, .. } = started {
            use futures_util::StreamExt;
            while let Some(msg) = output.next().await {
                match msg {
                    Ok(m) => {
                        out.push_str(&m.to_string());
                        if out.len() > 256 * 1024 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        Ok::<(), ApiError>(())
    };
    match tokio::time::timeout(timeout, collect).await {
        Ok(r) => r?,
        Err(_) => {
            // Hard timeout: kill the exec/container process best-effort by stopping container.
            let _ = docker
                .stop_container(
                    container,
                    Some(
                        bollard::query_parameters::StopContainerOptionsBuilder::default()
                            .t(0)
                            .build(),
                    ),
                )
                .await;
            return Err(ApiError::Conflict("Sandbox exec timed out and was killed".into()));
        }
    }
    let inspect = docker
        .inspect_exec(&exec.id)
        .await
        .map_err(|e| ApiError::Internal(format!("exec inspect: {e}")))?;
    let code = inspect.exit_code.unwrap_or(-1);
    Ok((out, code))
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
    let sbx = load_running_sandbox(&state, &project_id, &sandbox_id).await?;
    let container = sbx
        .container_id
        .clone()
        .ok_or_else(|| ApiError::Conflict("Sandbox has no container".into()))?;
    let timeout = remaining_timeout(&sbx)?;
    let (out, code) =
        docker_exec_output(&container, &body.command, body.tty.unwrap_or(false), timeout).await?;
    Ok(Json(
        serde_json::json!({"output": out, "exit_code": code, "tty": body.tty.unwrap_or(false)}),
    ))
}
async fn stop_container(
    state: &AppState,
    sbx: &oxploy_infra::db::entities::sandbox::Model,
) -> Result<(), ApiError> {
    if let Some(container) = &sbx.container_id {
        if let Ok(docker) = bollard::Docker::connect_with_local_defaults() {
            let _ = docker
                .stop_container(
                    container,
                    Some(
                        bollard::query_parameters::StopContainerOptionsBuilder::default()
                            .t(0)
                            .build(),
                    ),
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
            // no per-sandbox network to remove (bridge+iptables enforcement)
        }
    }
    remove_egress_rules(&sbx.id);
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

// --- Files API (AIX-004) ---

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct FileQuery {
    pub path: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteFileRequest {
    pub path: String,
    /// File content as UTF-8 text. For binary use content_base64.
    pub content: Option<String>,
    /// File content as base64.
    pub content_base64: Option<String>,
}

fn validate_sandbox_path(path: &str) -> Result<(), ApiError> {
    if path.is_empty() || path.contains('\0') {
        return Err(ApiError::BadRequest("invalid path".into()));
    }
    if !path.starts_with('/') {
        return Err(ApiError::BadRequest("path must be absolute".into()));
    }
    if path.split('/').any(|c| c == "..") {
        return Err(ApiError::BadRequest("path traversal is not allowed".into()));
    }
    Ok(())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// List files in sandbox.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/sandboxes/{sandbox_id}/files", operation_id = "sandbox_files_list", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path), FileQuery), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_files(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
    Query(q): Query<FileQuery>,
) -> Result<Json<Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    validate_sandbox_path(&q.path)?;
    let sbx = load_running_sandbox(&state, &project_id, &sandbox_id).await?;
    let container = sbx
        .container_id
        .clone()
        .ok_or_else(|| ApiError::Conflict("Sandbox has no container".into()))?;
    let timeout = remaining_timeout(&sbx)?;
    let cmd = format!("ls -la -- {} 2>&1", shell_quote(&q.path));
    let (out, code) = docker_exec_output(&container, &cmd, false, timeout).await?;
    if code != 0 {
        return Err(ApiError::BadRequest(format!("ls failed: {}", out.trim())));
    }
    let entries: Vec<String> = out.lines().map(|l| l.to_owned()).collect();
    Ok(Json(serde_json::json!({"path": q.path, "entries": entries})))
}

/// Read file from sandbox.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/sandboxes/{sandbox_id}/files/read", operation_id = "sandbox_file_read", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path), FileQuery), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn read_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
    Query(q): Query<FileQuery>,
) -> Result<Json<Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    validate_sandbox_path(&q.path)?;
    let sbx = load_running_sandbox(&state, &project_id, &sandbox_id).await?;
    let container = sbx
        .container_id
        .clone()
        .ok_or_else(|| ApiError::Conflict("Sandbox has no container".into()))?;
    let timeout = remaining_timeout(&sbx)?;
    let cmd = format!("base64 -- {} | tr -d '\\n'", shell_quote(&q.path));
    let (out, code) = docker_exec_output(&container, &cmd, false, timeout).await?;
    if code != 0 {
        return Err(ApiError::NotFound(format!("file not found or unreadable: {}", q.path)));
    }
    let b64 = out.trim().to_owned();
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &b64)
        .map_err(|e| ApiError::Internal(format!("base64 decode: {e}")))?;
    let content = String::from_utf8(bytes.clone()).ok();
    Ok(Json(
        serde_json::json!({"path": q.path, "content": content, "content_base64": b64, "size": bytes.len()}),
    ))
}

/// Write file to sandbox.
#[instrument(skip_all)]
#[utoipa::path(put, path = "/projects/{id}/sandboxes/{sandbox_id}/files", operation_id = "sandbox_file_write", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path)), request_body = WriteFileRequest, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn write_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
    Json(body): Json<WriteFileRequest>,
) -> Result<Json<Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    validate_sandbox_path(&body.path)?;
    let bytes: Vec<u8> = if let Some(b64) = body.content_base64 {
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64.trim())
            .map_err(|e| ApiError::BadRequest(format!("invalid base64: {e}")))?
    } else if let Some(text) = body.content {
        text.into_bytes()
    } else {
        return Err(ApiError::BadRequest("content or content_base64 required".into()));
    };
    if bytes.len() > 1024 * 1024 {
        return Err(ApiError::BadRequest("file too large (max 1MiB)".into()));
    }
    let sbx = load_running_sandbox(&state, &project_id, &sandbox_id).await?;
    let container = sbx
        .container_id
        .clone()
        .ok_or_else(|| ApiError::Conflict("Sandbox has no container".into()))?;
    let timeout = remaining_timeout(&sbx)?;
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes);
    let dir = std::path::Path::new(&body.path)
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "/".to_owned());
    let cmd = format!(
        "mkdir -p {} && printf '%s' {} | base64 -d > {}",
        shell_quote(&dir),
        shell_quote(&b64),
        shell_quote(&body.path)
    );
    let (out, code) = docker_exec_output(&container, &cmd, false, timeout).await?;
    if code != 0 {
        return Err(ApiError::Internal(format!("write failed: {}", out.trim())));
    }
    Ok(Json(serde_json::json!({"ok": true, "path": body.path, "size": bytes.len()})))
}
// --- Snapshots (AIX-004) ---

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateSnapshotRequest {
    #[garde(length(min = 1, max = 64))]
    pub name: String,
}

fn snapshot_image_name(sandbox_id: &str, name: &str) -> String {
    let safe: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    let sid: String = sandbox_id.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect();
    format!("oxploy-sbx-snap-{sid}-{safe}:latest")
}

/// Create sandbox snapshot (docker commit).
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/sandboxes/{sandbox_id}/snapshots", operation_id = "sandbox_snapshot_create", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path)), request_body = CreateSnapshotRequest, responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_snapshot(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
    Json(body): Json<CreateSnapshotRequest>,
) -> Result<Json<Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let sbx = load_running_sandbox(&state, &project_id, &sandbox_id).await?;
    let container = sbx
        .container_id
        .clone()
        .ok_or_else(|| ApiError::Conflict("Sandbox has no container".into()))?;
    let image = snapshot_image_name(&sandbox_id, &body.name);
    // Use docker CLI for commit to avoid bollard API version drift.
    let cmd = format!("docker commit {} {}", shell_quote(&container), shell_quote(&image));
    let out = std::process::Command::new("sh")
        .args(["-lc", &cmd])
        .output()
        .map_err(|e| ApiError::Unavailable(format!("docker unavailable: {e}")))?;
    if !out.status.success() {
        return Err(ApiError::Internal(format!(
            "snapshot commit: {}{}",
            String::from_utf8_lossy(&out.stderr).trim(),
            String::from_utf8_lossy(&out.stdout).trim()
        )));
    }
    Ok(Json(
        serde_json::json!({"ok": true, "name": body.name, "image": image, "sandbox_id": sandbox_id}),
    ))
}

/// List sandbox snapshots.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/sandboxes/{sandbox_id}/snapshots", operation_id = "sandbox_snapshot_list", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_snapshots(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(sbx) = svc::find_sandbox(&state.db, &sandbox_id).await? else {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    };
    if sbx.project_id != project_id {
        return Err(ApiError::NotFound("Sandbox not found".into()));
    }
    let sid: String = sandbox_id.chars().filter(|c| c.is_ascii_alphanumeric()).take(16).collect();
    let prefix = format!("oxploy-sbx-snap-{sid}-");
    let out = std::process::Command::new("docker")
        .args(["images", "--format", "{{.Repository}}:{{.Tag}} {{.ID}}"])
        .output()
        .map_err(|e| ApiError::Unavailable(format!("docker unavailable: {e}")))?;
    if !out.status.success() {
        return Err(ApiError::Internal(format!(
            "list images: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let mut snaps: Vec<Value> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut parts = line.split_whitespace();
        let tag = parts.next().unwrap_or_default();
        let id = parts.next().unwrap_or_default();
        if tag.starts_with(&prefix) {
            let name = tag.trim_start_matches(&prefix).trim_end_matches(":latest").to_owned();
            snaps.push(serde_json::json!({"name": name, "image": tag, "id": id}));
        }
    }
    snaps.sort_by(|a, b| {
        a.get("name").and_then(Value::as_str).cmp(&b.get("name").and_then(Value::as_str))
    });
    Ok(Json(serde_json::json!({"items": snaps})))
}

/// Restore sandbox snapshot (recreate container from committed image).
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/sandboxes/{sandbox_id}/snapshots/{name}/restore", operation_id = "sandbox_snapshot_restore", tag = "sandboxes", params(("id" = String, Path), ("sandbox_id" = String, Path), ("name" = String, Path)), responses((status = 200, body = SandboxResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn restore_snapshot(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, sandbox_id, name)): Path<(String, String, String)>,
) -> Result<Json<SandboxResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let sbx = load_running_sandbox(&state, &project_id, &sandbox_id).await?;
    let image = snapshot_image_name(&sandbox_id, &name);
    let docker = bollard::Docker::connect_with_local_defaults()
        .map_err(|e| ApiError::Unavailable(format!("docker unavailable: {e}")))?;
    let inspect = std::process::Command::new("docker")
        .args(["image", "inspect", &image])
        .output()
        .map_err(|e| ApiError::Unavailable(format!("docker unavailable: {e}")))?;
    if !inspect.status.success() {
        return Err(ApiError::NotFound(format!("snapshot {name} not found")));
    }
    // stop/remove current container, then recreate from snapshot image
    if let Some(container) = &sbx.container_id {
        let _ = docker
            .stop_container(
                container,
                Some(
                    bollard::query_parameters::StopContainerOptionsBuilder::default().t(0).build(),
                ),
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
    remove_egress_rules(&sbx.id);
    let allow: Vec<String> =
        serde_json::from_value(sbx.egress_allowlist_json.clone()).unwrap_or_default();
    let name_ctr = sandbox_name(&sbx.id);
    let labels = std::collections::HashMap::from([
        ("oxploy.sandbox".to_owned(), "true".to_owned()),
        ("oxploy.sandbox.id".to_owned(), sbx.id.clone()),
        ("oxploy.sandbox.project_id".to_owned(), sbx.project_id.clone()),
    ]);
    let (network_mode, network_disabled) = if allow.is_empty() {
        ("none".to_owned(), Some(true))
    } else {
        ("bridge".to_owned(), Some(false))
    };
    let host_config = bollard::service::HostConfig {
        network_mode: Some(network_mode),
        memory: Some(i64::from(sbx.memory_mb) * 1024 * 1024),
        nano_cpus: Some(i64::from(sbx.cpu_limit_millicores) * 1_000_000),
        auto_remove: Some(false),
        privileged: Some(false),
        binds: Some(vec![]),
        cap_drop: Some(vec!["ALL".to_owned()]),
        cap_add: Some(vec![
            "CHOWN".to_owned(),
            "DAC_OVERRIDE".to_owned(),
            "FOWNER".to_owned(),
            "SETGID".to_owned(),
            "SETUID".to_owned(),
        ]),
        security_opt: Some(vec!["no-new-privileges:true".to_owned()]),
        pids_limit: Some(512),
        ..Default::default()
    };
    let config = bollard::models::ContainerCreateBody {
        image: Some(image.clone()),
        cmd: Some(vec!["sleep".to_owned(), "infinity".to_owned()]),
        labels: Some(labels),
        host_config: Some(host_config),
        network_disabled,
        ..Default::default()
    };
    let _ = docker
        .create_container(
            Some(
                bollard::query_parameters::CreateContainerOptionsBuilder::default()
                    .name(&name_ctr)
                    .build(),
            ),
            config,
        )
        .await
        .map_err(|e| ApiError::Internal(format!("restore create container: {e}")))?;
    docker
        .start_container(&name_ctr, None::<bollard::query_parameters::StartContainerOptions>)
        .await
        .map_err(|e| ApiError::Internal(format!("restore start container: {e}")))?;
    if !allow.is_empty() {
        if let Err(e) = apply_egress_rules(&docker, &name_ctr, &allow, &sbx.id).await {
            let _ = docker
                .remove_container(
                    &name_ctr,
                    Some(
                        bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                            .force(true)
                            .build(),
                    ),
                )
                .await;
            remove_egress_rules(&sbx.id);
            return Err(e);
        }
    }
    let updated = svc::set_sandbox_status(&state.db, &sbx.id, "running", Some(name_ctr))
        .await?
        .unwrap_or(sbx);
    Ok(Json(to_resp(updated)))
}

// --- Preview gateway (AIX-006) ---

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

fn bad_gateway(msg: impl Into<String>) -> Response {
    (StatusCode::BAD_GATEWAY, msg.into()).into_response()
}

fn preview_denied(msg: &str) -> Response {
    (StatusCode::FORBIDDEN, msg.to_owned()).into_response()
}

fn preview_not_found() -> Response {
    (StatusCode::NOT_FOUND, "Preview not found".to_owned()).into_response()
}

/// Access preview: real HTTP reverse proxy to the sandbox port.
/// Forwards method, path, query and body. Uses docker exec transport (curl/wget
/// inside the sandbox) so no host->container network path is required, preserving
/// isolation (works even with NetworkMode none).
pub async fn access_preview(State(state): State<AppState>, req: Request<Body>) -> Response {
    if !sandboxes_enabled() {
        return preview_denied("Sandbox previews are disabled");
    }
    // Parse /api/v1/sandbox-preview/{preview_id}/{token}[/{rest...}]
    let full_path = req.uri().path().to_owned();
    let prefix = "/sandbox-preview/";
    let Some(pos) = full_path.find(prefix) else {
        return preview_not_found();
    };
    let tail = &full_path[pos + prefix.len()..];
    let mut parts = tail.splitn(3, '/');
    let _preview_id = parts.next().unwrap_or_default();
    let token = parts.next().unwrap_or_default().to_owned();
    let rest = parts.next().unwrap_or_default().to_owned();
    let preview = match svc::find_sandbox_preview_by_token(&state.db, &token).await {
        Ok(Some(v)) => v,
        Ok(None) => return preview_not_found(),
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("db error: {e}")).into_response();
        }
    };
    if !preview.enabled {
        return preview_denied("Preview disabled");
    }
    let sbx = match svc::find_sandbox(&state.db, &preview.sandbox_id).await {
        Ok(Some(v)) => v,
        Ok(None) => return preview_not_found(),
        Err(e) => {
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("db error: {e}")).into_response();
        }
    };
    if sbx.status != "running" {
        return (StatusCode::CONFLICT, "Sandbox is not running".to_owned()).into_response();
    }
    if let Some(exp) = sbx.expires_at {
        if exp < time::OffsetDateTime::now_utc() {
            let _ = stop_container(&state, &sbx).await;
            return (StatusCode::CONFLICT, "Sandbox expired".to_owned()).into_response();
        }
    }
    let Some(container) = sbx.container_id.clone() else {
        return (StatusCode::CONFLICT, "Sandbox has no container".to_owned()).into_response();
    };

    let method = req.method().clone();
    let query = req.uri().query().map(|q| format!("?{q}")).unwrap_or_default();
    let mut path = if rest.is_empty() { "/".to_owned() } else { format!("/{rest}") };
    if !path.starts_with('/') {
        path = format!("/{path}");
    }
    let target_path = format!("{path}{query}");

    let body_bytes = match axum::body::to_bytes(req.into_body(), 1024 * 1024).await {
        Ok(b) => b,
        Err(e) => return (StatusCode::BAD_REQUEST, format!("invalid body: {e}")).into_response(),
    };

    let port = preview.port;
    let m = method.as_str();
    let body_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &body_bytes);
    let script = format!(
        r#"PORT={port}
PATHQ={pathq}
METHOD={method}
BODY_B64={body_b64}
BODY_FILE=$(mktemp)
OUT_FILE=$(mktemp)
HDR_FILE=$(mktemp)
printf '%s' "$BODY_B64" | base64 -d > "$BODY_FILE" 2>/dev/null || true
STATUS=000
CTYPE=""
if command -v curl >/dev/null 2>&1; then
  if [ "$METHOD" = "GET" ] || [ "$METHOD" = "HEAD" ]; then
    STATUS=$(curl -sS -o "$OUT_FILE" -D "$HDR_FILE" -X "$METHOD" "http://127.0.0.1:$PORT$PATHQ" -w '%{{http_code}}' 2>/dev/null) || true
  else
    STATUS=$(curl -sS -o "$OUT_FILE" -D "$HDR_FILE" -X "$METHOD" --data-binary "@$BODY_FILE" "http://127.0.0.1:$PORT$PATHQ" -w '%{{http_code}}' 2>/dev/null) || true
  fi
  CTYPE=$(grep -i '^content-type:' "$HDR_FILE" | tail -1 | sed 's/\r//g' || true)
else
  # busybox wget fallback
  HDRS=$(wget -S -O "$OUT_FILE" "http://127.0.0.1:$PORT$PATHQ" 2>&1 || true)
  printf '%s\n' "$HDRS" > "$HDR_FILE"
  STATUS=$(printf '%s\n' "$HDRS" | grep 'HTTP/' | tail -1 | awk '{{print $2}}')
  CTYPE=$(printf '%s\n' "$HDRS" | grep -i 'Content-Type:' | tail -1 | sed 's/\r//g' || true)
fi
[ -z "$STATUS" ] && STATUS=502
printf '___STATUS___%s___\n' "$STATUS"
printf '___HEADERS___\n'
printf '%s\n' "$CTYPE"
printf '___BODY_B64___\n'
base64 < "$OUT_FILE" | tr -d '\n'
printf '\n'
rm -f "$BODY_FILE" "$HDR_FILE" "$OUT_FILE"
"#,
        port = port,
        pathq = shell_quote(&target_path),
        method = shell_quote(m),
        body_b64 = shell_quote(&body_b64),
    );

    let docker = match bollard::Docker::connect_with_local_defaults() {
        Ok(d) => d,
        Err(e) => return bad_gateway(format!("docker unavailable: {e}")),
    };
    let exec = match docker
        .create_exec(
            &container,
            bollard::exec::CreateExecOptions::<String> {
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                cmd: Some(vec!["sh".to_owned(), "-lc".to_owned(), script]),
                ..Default::default()
            },
        )
        .await
    {
        Ok(e) => e,
        Err(e) => return bad_gateway(format!("proxy exec create: {e}")),
    };
    let started = match docker.start_exec(&exec.id, None).await {
        Ok(s) => s,
        Err(e) => return bad_gateway(format!("proxy exec start: {e}")),
    };
    let mut out = String::new();
    let collect = async {
        if let bollard::exec::StartExecResults::Attached { mut output, .. } = started {
            use futures_util::StreamExt;
            while let Some(msg) = output.next().await {
                match msg {
                    Ok(m) => {
                        out.push_str(&m.to_string());
                        if out.len() > 2 * 1024 * 1024 {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    };
    let _ = tokio::time::timeout(std::time::Duration::from_secs(30), collect).await;

    let status_code = out
        .split("___STATUS___")
        .nth(1)
        .and_then(|s| s.split("___").next())
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(502);
    let content_type =
        out.split("___HEADERS___").nth(1).and_then(|s| s.split("___BODY_B64___").next()).and_then(
            |h| {
                h.lines().find_map(|l| {
                    let ll = l.to_lowercase();
                    if ll.starts_with("content-type:") {
                        Some(l.splitn(2, ':').nth(1).unwrap_or("").trim().to_owned())
                    } else {
                        None
                    }
                })
            },
        );
    let body_b64_out = out.split("___BODY_B64___").nth(1).unwrap_or("").trim();
    let body_out = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, body_b64_out)
        .unwrap_or_else(|_| out.into_bytes());
    let status = StatusCode::from_u16(status_code).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut resp = Response::builder().status(status);
    if let Some(ct) = content_type {
        if !ct.is_empty() {
            resp = resp.header("content-type", ct);
        }
    }
    resp.body(Body::from(body_out)).unwrap_or_else(|_| bad_gateway("proxy response build failed"))
}
