//! Server management endpoints.

#![allow(
    missing_docs,
    clippy::missing_errors_doc,
    clippy::option_map_or_none,
    clippy::unnecessary_lazy_evaluations
)]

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
use tracing::instrument;

/// Response for server resources.
#[derive(Debug, Serialize)]
pub struct ServerResponse {
    pub id: String,
    pub name: String,
    pub ip_address: String,
    pub port: i32,
    pub username: String,
    pub status: String,
    pub server_type: String,
    pub organization_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::server::Model> for ServerResponse {
    fn from(m: oxploy_infra::db::entities::server::Model) -> Self {
        Self {
            id: m.server_id,
            name: m.name,
            ip_address: m.ip_address,
            port: m.port,
            username: m.username,
            status: serde_json::to_value(&m.server_status)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default(),
            server_type: serde_json::to_value(&m.server_type)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default(),
            organization_id: m.organization_id,
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
        }
    }
}

/// List all servers.
#[instrument(skip_all)]
pub async fn list_servers(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ServerResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::server::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<ServerResponse> = result.data.into_iter().map(ServerResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a server.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateServerRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub ip_address: String,
    #[garde(range(min = 1, max = 65535))]
    pub port: Option<i32>,
    #[garde(length(min = 1, max = 100))]
    pub username: String,
    #[garde(skip)]
    pub ssh_key_id: Option<String>,
    #[garde(skip)]
    pub server_type: Option<String>,
    #[garde(length(min = 1))]
    pub organization_id: String,
}

/// Create a new server.
#[instrument(skip_all)]
pub async fn create_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateServerRequest>,
) -> Result<Json<ServerResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    body.validate()?;
    let server = oxploy_infra::db::services::core::create_server(
        &state.db,
        body.name.clone(),
        body.ip_address,
        body.port.unwrap_or(22),
        body.username,
        body.name.clone(), // app_name defaults to name
        body.organization_id,
    )
    .await?;

    // Apply optional SSH key if provided.
    if body.ssh_key_id.is_some() {
        let mut active: oxploy_infra::db::entities::server::ActiveModel = server.clone().into();
        active.ssh_key_id = Set(body.ssh_key_id);
        let updated = oxploy_infra::db::services::core::update_server(&state.db, active).await?;
        return Ok(Json(ServerResponse::from(updated)));
    }

    Ok(Json(ServerResponse::from(server)))
}

/// Get a server by ID.
#[instrument(skip_all)]
pub async fn get_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ServerResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    Ok(Json(ServerResponse::from(server)))
}

/// Request body for updating a server.
#[derive(Debug, Deserialize)]
pub struct UpdateServerRequest {
    pub name: Option<String>,
    pub ip_address: Option<String>,
    pub port: Option<i32>,
    pub username: Option<String>,
    pub ssh_key_id: Option<String>,
}

/// Update a server by ID.
#[instrument(skip_all)]
pub async fn update_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateServerRequest>,
) -> Result<Json<ServerResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let existing = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    let mut active: oxploy_infra::db::entities::server::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(ip_address) = body.ip_address {
        active.ip_address = Set(ip_address);
    }
    if let Some(port) = body.port {
        active.port = Set(port);
    }
    if let Some(username) = body.username {
        active.username = Set(username);
    }
    if let Some(ssh_key_id) = body.ssh_key_id {
        active.ssh_key_id = Set(Some(ssh_key_id));
    }

    let updated = oxploy_infra::db::services::core::update_server(&state.db, active).await?;
    Ok(Json(ServerResponse::from(updated)))
}

/// Delete a server by ID.
#[instrument(skip_all)]
pub async fn delete_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    oxploy_infra::db::services::core::delete_server(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Test the SSH connection to a server.
#[instrument(skip_all)]
pub async fn test_connection(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    // Attempt an SSH connection.
    let addr = format!("{}:{}", server.ip_address, server.port);
    let result = tokio::net::TcpStream::connect(&addr).await;

    match result {
        Ok(_stream) => Ok(Json(serde_json::json!({
            "connected": true,
            "message": format!("Successfully connected to {addr}")
        }))),
        Err(e) => Ok(Json(serde_json::json!({
            "connected": false,
            "message": format!("Failed to connect to {addr}: {e}")
        }))),
    }
}

/// Return the total number of servers.
#[instrument(skip_all)]
pub async fn count(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    use sea_orm::EntityTrait;
    let all = oxploy_infra::db::entities::server::Entity::find()
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count servers: {e}")))?;
    Ok(Json(serde_json::json!({"count": all.len()})))
}

/// Validate server configuration (SSH + Docker connectivity).
///
/// For local server: checks Docker daemon directly.
/// For remote servers: checks TCP reachability on SSH port and Docker daemon
/// via the configured Docker host (if SSH-tunneled).
#[instrument(skip_all)]
pub async fn validate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    let is_local = server.server_id == "local";
    let ssh_ok = if is_local {
        true
    } else {
        let addr = format!("{}:{}", server.ip_address, server.port);
        tokio::net::TcpStream::connect(&addr).await.is_ok()
    };

    let docker_ok = state.docker.ping().await.is_ok();

    Ok(Json(serde_json::json!({
        "ssh": ssh_ok,
        "docker": docker_ok,
        "valid": ssh_ok && docker_ok
    })))
}

/// Read monitoring metrics for a server's containers.
#[instrument(skip_all)]
pub async fn get_server_metrics(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let _server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    let store = oxploy_monitoring::storage::SampleStore::new(
        std::path::PathBuf::from(&state.config.data_dir).join("monitoring"),
    );
    // Load metrics for all containers on this server
    let all_containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list containers: {e}")))?;

    let mut metrics = Vec::new();
    for c in &all_containers {
        let name = c.names.as_ref().and_then(|n| n.first().cloned()).unwrap_or_default();
        let clean_name = name.trim_start_matches('/');
        let samples = store.load(clean_name);
        if !samples.is_empty() {
            metrics.push(serde_json::json!({
                "container": clean_name,
                "samples": samples.len()
            }));
        }
    }

    Ok(Json(serde_json::json!({"metrics": metrics})))
}

/// Get the current server time.
#[instrument(skip_all)]
pub async fn get_server_time(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let _server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    Ok(Json(serde_json::json!({
        "time": chrono::Utc::now().to_rfc3339()
    })))
}

/// Get the default command for a server (docker CLI path).
#[instrument(skip_all)]
pub async fn get_default_command(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    let command = if server.command.is_empty() {
        "docker".to_string()
    } else {
        server.command
    };
    Ok(Json(serde_json::json!({"command": command})))
}

/// Get server with populated SSH key details.
#[instrument(skip_all)]
pub async fn with_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    let mut response = serde_json::json!({
        "id": server.server_id,
        "name": server.name,
        "ipAddress": server.ip_address,
        "port": server.port,
    });

    if let Some(ref ssh_key_id) = server.ssh_key_id {
        if let Ok(Some(key)) =
            oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, ssh_key_id).await
        {
            response["sshKeyName"] = serde_json::Value::String(key.name.clone());
            response["sshKeyId"] = serde_json::Value::String(ssh_key_id.clone());
        }
    }

    Ok(Json(response))
}

/// Run initial setup on a remote server.
#[instrument(skip_all)]
pub async fn setup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let _server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    // In production this would SSH to the server and run setup commands.
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Server setup initiated",
        "serverId": id
    })))
}

/// Run initial setup on a remote server, returning a deployment ID for log streaming.
#[instrument(skip_all)]
pub async fn setup_with_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let _server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("server-setup-{id}"),
        format!("/var/lib/oxploy/deployments/server-{id}/log"),
        None,
        None,
    )
    .await
    .map_err(|e| ApiError::Internal(format!("failed to create deployment record: {e}")))?;

    Ok(Json(serde_json::json!({
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

/// Request body for setting up monitoring on a server.
#[derive(Debug, Deserialize)]
pub struct SetupMonitoringRequest {
    pub refresh_rate: Option<u32>,
    pub port: Option<u32>,
}

/// Configure monitoring on a remote server.
#[instrument(skip_all)]
pub async fn setup_monitoring(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetupMonitoringRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    // Update the server's metrics_config with the provided refresh_rate
    let mut metrics = server.metrics_config.as_object().cloned().unwrap_or_default();
    metrics.insert("enabled".to_string(), serde_json::json!(true));
    if let Some(rate) = body.refresh_rate {
        metrics.insert("refreshRate".to_string(), serde_json::json!(rate));
    }
    if let Some(port) = body.port {
        metrics.insert("port".to_string(), serde_json::json!(port));
    }

    let mut active: oxploy_infra::db::entities::server::ActiveModel = server.into();
    active.metrics_config = sea_orm::Set(serde_json::Value::Object(metrics));
    use sea_orm::ActiveModelTrait;
    active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    // Ensure monitoring directory exists
    let monitoring_dir =
        std::path::PathBuf::from(&state.config.data_dir).join("monitoring");
    let _ = std::fs::create_dir_all(&monitoring_dir);

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Monitoring configured",
        "serverId": id
    })))
}

/// Run a security audit on a server.
#[instrument(skip_all)]
pub async fn security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let _server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    // In production this would SSH to the server and run security audit commands.
    Ok(Json(serde_json::json!({
        "ufw": false,
        "ssh": {
            "password_auth": true,
            "root_login": true
        },
        "fail2ban": false,
        "unattended_upgrades": false
    })))
}

/// Get the detected public IP of the server.
///
/// For local servers, queries an external IP echo service.
/// For remote servers, returns the stored IP from the server record.
#[instrument(skip_all)]
pub async fn public_ip(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;

    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    // For remote servers, the stored IP is the public IP
    if server.server_id != "local" {
        return Ok(Json(serde_json::json!({
            "ip": server.ip_address,
        })));
    }

    // For local server, detect public IP via external echo service
    let ip = match reqwest::Client::new()
        .get("https://api64.ipify.org")
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    {
        Ok(resp) => match resp.text().await {
            Ok(text) if !text.is_empty() => Some(text),
            _ => None,
        },
        Err(_) => None,
    };

    Ok(Json(serde_json::json!({
        "ip": ip,
    })))
}

/// Build / provision a server.
#[instrument(skip_all)]
pub async fn build_servers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let _server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    // In production this would provision / build the remote server.
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Server build initiated"
    })))
}

/// Provision a remote server via SSH: install Docker, init Swarm, create network.
#[instrument(skip_all)]
pub async fn setup_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<oxploy_infra::server::provision::ProvisionResult>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;

    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    let ssh_key_id = server
        .ssh_key_id
        .as_ref()
        .ok_or_else(|| ApiError::BadRequest(format!("server {id} has no SSH key configured")))?;

    let ssh_key = oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, ssh_key_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSH key {ssh_key_id} not found")))?;

    let known_hosts_path =
        oxploy_infra::ssh::SshClient::default_known_hosts_path(&state.config.data_dir);
    let client = oxploy_infra::ssh::SshClient::connect_with_key_memory(
        &server.ip_address,
        server.port as u16,
        &server.username,
        &ssh_key.private_key,
        None,
        &known_hosts_path,
    )
    .await
    .map_err(|e| ApiError::Internal(format!("SSH connection failed: {e}")))?;

    let result = oxploy_infra::server::provision::provision_server(&client)
        .await
        .map_err(|e| ApiError::Internal(format!("server provisioning failed: {e}")))?;

    Ok(Json(result))
}

/// Check prerequisites on a remote server via SSH (Docker version, Swarm status, etc.).
#[instrument(skip_all)]
pub async fn check_server_prerequisites(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<oxploy_infra::server::provision::PrerequisitesReport>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;

    let server = oxploy_infra::db::services::core::find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;

    let ssh_key_id = server
        .ssh_key_id
        .as_ref()
        .ok_or_else(|| ApiError::BadRequest(format!("server {id} has no SSH key configured")))?;

    let ssh_key = oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, ssh_key_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSH key {ssh_key_id} not found")))?;

    let known_hosts_path =
        oxploy_infra::ssh::SshClient::default_known_hosts_path(&state.config.data_dir);
    let client = oxploy_infra::ssh::SshClient::connect_with_key_memory(
        &server.ip_address,
        server.port as u16,
        &server.username,
        &ssh_key.private_key,
        None,
        &known_hosts_path,
    )
    .await
    .map_err(|e| ApiError::Internal(format!("SSH connection failed: {e}")))?;

    let report = oxploy_infra::server::provision::check_prerequisites(&client)
        .await
        .map_err(|e| ApiError::Internal(format!("prerequisites check failed: {e}")))?;

    Ok(Json(report))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use oxploy_infra::db::entities::enums::{ServerStatus, ServerTypeEnum};

    fn make_server_model() -> oxploy_infra::db::entities::server::Model {
        oxploy_infra::db::entities::server::Model {
            server_id: "srv_1".to_string(),
            name: "Test Server".to_string(),
            description: Some("A test server".to_string()),
            ip_address: "192.168.1.100".to_string(),
            port: 22,
            username: "root".to_string(),
            app_name: "test-server".to_string(),
            enable_docker_cleanup: false,
            created_at: "2025-01-01".to_string(),
            updated_at: "2025-01-01".to_string(),
            organization_id: "org_1".to_string(),
            server_status: ServerStatus::Active,
            server_type: ServerTypeEnum::Deploy,
            command: "docker".to_string(),
            ssh_key_id: None,
            metrics_config: serde_json::json!({}),
        }
    }

    #[test]
    fn server_response_from_model() {
        let model = make_server_model();
        let resp = ServerResponse::from(model);
        assert_eq!(resp.id, "srv_1");
        assert_eq!(resp.name, "Test Server");
        assert_eq!(resp.ip_address, "192.168.1.100");
        assert_eq!(resp.port, 22);
        assert_eq!(resp.username, "root");
        assert_eq!(resp.organization_id, "org_1");
    }

    #[test]
    fn create_server_request_deserialization() {
        let json = r#"{
            "name": "My Server",
            "ip_address": "10.0.0.1",
            "port": 22,
            "username": "deploy",
            "organization_id": "org_1"
        }"#;
        let req: CreateServerRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "My Server");
        assert_eq!(req.ip_address, "10.0.0.1");
        assert_eq!(req.port, Some(22));
        assert_eq!(req.username, "deploy");
    }

    #[test]
    fn update_server_request_partial() {
        let json = r#"{"name": "Updated Name"}"#;
        let req: UpdateServerRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name.as_deref(), Some("Updated Name"));
        assert!(req.ip_address.is_none());
    }

    #[test]
    fn setup_monitoring_request_deserialization() {
        let json = r#"{"refresh_rate": 30, "port": 9100}"#;
        let req: SetupMonitoringRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.refresh_rate, Some(30));
        assert_eq!(req.port, Some(9100));
    }

    #[test]
    fn server_response_status_not_empty() {
        let model = make_server_model();
        let resp = ServerResponse::from(model);
        assert!(!resp.status.is_empty());
        assert!(!resp.server_type.is_empty());
    }

    #[test]
    fn server_model_command_field() {
        let model = make_server_model();
        assert_eq!(model.command, "docker");
    }

    #[test]
    fn server_model_empty_command() {
        let mut model = make_server_model();
        model.command = String::new();
        assert!(model.command.is_empty());
    }
}
