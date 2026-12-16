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
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::ai_gateway as svc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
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

fn network_name(id: &str) -> String {
    let short: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(32)
        .collect();
    format!("oxsbx-{short}")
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
        provision_docker_sandbox(model, allow).await?
    } else {
        // Firecracker provisioning is host-specific; record as created/pending.
        svc::set_sandbox_status(&state.db, &model.id, "pending_kvm", None)
            .await?
            .unwrap_or(model)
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
    let container_ip = container_ip
        .ok_or_else(|| ApiError::Internal("sandbox has no network IP for egress enforcement".into()))?;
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
        .map_err(|e| ApiError::Unavailable(format!("iptables unavailable for egress enforcement: {e}")))?;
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
        if dest.parse::<std::net::IpAddr>().is_ok() || dest.contains('/') {
            ips.push(dest.clone());
        } else {
            use std::net::ToSocketAddrs;
            let addrs = format!("{dest}:443")
                .to_socket_addrs()
                .map_err(|e| ApiError::BadRequest(format!("cannot resolve egress allowlist host {dest}: {e}")))?;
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

    // Egress: empty allowlist => NetworkMode none (hard deny). Non-empty => dedicated
    // bridge network with iptables default-deny rules allowing only listed destinations.
    let (network_mode, network_disabled, net_name) = if allow.is_empty() {
        ("none".to_owned(), Some(true), None)
    } else {
        let net = network_name(&model.id);
        // Create dedicated network for this sandbox.
        let _ = docker
            .create_network(bollard::models::NetworkCreateRequest {
                name: net.clone(),
                driver: Some("bridge".to_owned()),
                labels: Some(labels.clone()),
                ..Default::default()
            })
            .await
            .map_err(|e| ApiError::Internal(format!("create sandbox network: {e}")))?;
        (net.clone(), Some(false), Some(net))
    };

    let host_config = bollard::models::HostConfig {
        network_mode: Some(network_mode),
        memory: Some(i64::from(model.memory_mb) * 1024 * 1024),
        nano_cpus: Some(i64::from(model.cpu_limit_millicores) * 1_000_000),
        auto_remove: Some(false),
        privileged: Some(false),
        // No binds, no docker.sock.
        binds: Some(vec![]),
        cap_drop: Some(vec!["ALL".to_owned()]),
        cap_add: Some(vec!["CHOWN".to_owned(), "DAC_OVERRIDE".to_owned(), "FOWNER".to_owned(), "SETGID".to_owned(), "SETUID".to_owned()]),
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
            if let Some(net) = net_name {
                let _ = docker.remove_network(&net).await;
            }
            remove_egress_rules(&model.id);
            return Err(e);
        }
    }

    // Record the hard deadline in DB (already set) and keep status running.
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
    /// Allocate a pseudo-TTY for the command.
    #[garde(skip)]
    pub tty: Option<bool>,
}

fn remaining_timeout(sbx: &oxploy_infra::db::entities::sandbox::Model) -> Result<std::time::Duration, ApiError> {
    if let Some(exp) = sbx.expires_at {
        let now = time::OffsetDateTime::now_utc();
        if exp <= now {
            return Err(ApiError::Conflict("Sandbox expired".into()));
        }
        let rem = exp - now;
        let secs = rem.whole_seconds().max(1) as u64;
        return Ok(std::time::Duration::from_secs(secs.min(u64::from(sbx.timeout_seconds.max(1) as u32))));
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
                    Some(bollard::query_parameters::StopContainerOptionsBuilder::default().t(0).build()),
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
    let (out, code) = docker_exec_output(&container, &body.command, body.tty.unwrap_or(false), timeout).await?;
    Ok(Json(serde_json::json!({"output": out, "exit_code": code, "tty": body.tty.unwrap_or(false)})))
}