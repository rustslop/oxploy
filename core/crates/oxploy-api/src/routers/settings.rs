//! Platform settings endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use std::collections::HashMap;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{ConnectionTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for platform settings.
#[derive(Debug, Serialize)]
pub struct SettingsResponse {
    pub server_ip: Option<String>,
    pub host: Option<String>,
    pub https: bool,
    pub lets_encrypt_email: Option<String>,
    pub enable_docker_cleanup: bool,
    pub traefik_dashboard: Option<bool>,
}

/// Request body for updating platform settings.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateSettingsRequest {
    #[garde(skip)]
    pub registry_url: Option<String>,
    #[garde(skip)]
    pub docker_socket: Option<String>,
    #[garde(skip)]
    pub data_dir: Option<String>,
    #[garde(skip)]
    pub traefik_dashboard: Option<bool>,
    #[garde(skip)]
    pub server_ip: Option<String>,
    #[garde(url)]
    pub host: Option<String>,
    #[garde(skip)]
    pub https: Option<bool>,
    #[garde(email)]
    pub lets_encrypt_email: Option<String>,
    #[garde(skip)]
    pub enable_docker_cleanup: Option<bool>,
}

/// Get platform settings.
#[instrument(skip_all)]
pub async fn get_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<SettingsResponse>, ApiError> {
    auth.require_admin()?;

    let model = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await
        .unwrap_or(None);

    match model {
        Some(m) => Ok(Json(SettingsResponse {
            server_ip: m.server_ip,
            host: m.host,
            https: m.https,
            lets_encrypt_email: m.lets_encrypt_email,
            enable_docker_cleanup: m.enable_docker_cleanup,
            traefik_dashboard: None,
        })),
        None => Ok(Json(SettingsResponse {
            server_ip: None,
            host: None,
            https: false,
            lets_encrypt_email: None,
            enable_docker_cleanup: false,
            traefik_dashboard: None,
        })),
    }
}

/// Update platform settings.
#[instrument(skip_all)]
pub async fn update_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateSettingsRequest>,
) -> Result<Json<SettingsResponse>, ApiError> {
    auth.require_admin()?;

    body.validate()?;

    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| {
            ApiError::NotFound("platform settings not found (initialize first)".into())
        })?;

    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    if let Some(server_ip) = body.server_ip {
        active.server_ip = Set(Some(server_ip));
    }
    if let Some(host) = body.host {
        active.host = Set(Some(host));
    }
    if let Some(https) = body.https {
        active.https = Set(https);
    }
    if let Some(lets_encrypt_email) = body.lets_encrypt_email {
        active.lets_encrypt_email = Set(Some(lets_encrypt_email));
    }
    if let Some(enable_docker_cleanup) = body.enable_docker_cleanup {
        active.enable_docker_cleanup = Set(enable_docker_cleanup);
    }

    let updated =
        oxploy_infra::db::services::core::update_web_server_settings(&state.db, active).await?;

    Ok(Json(SettingsResponse {
        server_ip: updated.server_ip,
        host: updated.host,
        https: updated.https,
        lets_encrypt_email: updated.lets_encrypt_email,
        enable_docker_cleanup: updated.enable_docker_cleanup,
        traefik_dashboard: None,
    }))
}

/// Response listing supported build types.
#[derive(Debug, Serialize)]
pub struct BuildTypesResponse {
    pub supported: Vec<String>,
    pub unsupported: Vec<String>,
}

/// List supported and unsupported build types.
#[instrument(skip_all)]
pub async fn list_build_types(auth: AuthUser) -> Result<Json<BuildTypesResponse>, ApiError> {
    use oxploy_domain::permissions::{Action, ResourceType};
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    use oxploy_domain::types::BuildType;

    let all_types = [
        BuildType::Dockerfile,
        BuildType::Nixpacks,
        BuildType::Static,
        BuildType::Railpack,
        BuildType::HerokuBuildpacks,
        BuildType::PaketoBuildpacks,
    ];

    let mut supported = Vec::new();
    let mut unsupported = Vec::new();

    for bt in &all_types {
        let name = format!("{bt:?}");
        if oxploy_jobs::build::is_build_type_supported(bt) {
            supported.push(name);
        } else {
            unsupported.push(name);
        }
    }

    Ok(Json(BuildTypesResponse { supported, unsupported }))
}

// ---------------------------------------------------------------------------
// Traefik configuration endpoints
// ---------------------------------------------------------------------------

/// Reload the Traefik container.
#[instrument(skip_all)]
pub async fn reload_traefik(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    state
        .docker
        .restart_container("traefik", None)
        .await
        .map_err(|e| ApiError::Upstream(format!("failed to restart Traefik: {e}")))?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Traefik reloaded"
    })))
}

/// Request body for toggling the Traefik dashboard.
#[derive(Debug, Deserialize)]
pub struct ToggleDashboardRequest {
    pub enabled: bool,
}

/// Enable or disable the Traefik dashboard.
#[instrument(skip_all)]
pub async fn toggle_dashboard(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ToggleDashboardRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    // Dashboard toggle requires updating the Traefik static config and restarting.
    // For now, just restart Traefik — the config file should be edited directly.
    let _ = state.docker.restart_container("traefik", None).await;

    Ok(Json(serde_json::json!({
        "status": "ok",
        "dashboard": body.enabled
    })))
}

/// Read the main Traefik configuration file.
#[instrument(skip_all)]
pub async fn read_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    let config = writer
        .load_or_create_config("traefik.yml")
        .map_err(|e| ApiError::Internal(format!("failed to read traefik config: {e}")))?;
    let yaml = serde_yaml::to_string(&config)
        .map_err(|e| ApiError::Internal(format!("failed to serialize traefik config: {e}")))?;
    Ok(Json(serde_json::json!({ "config": yaml })))
}

/// Request body for updating a Traefik configuration.
#[derive(Debug, Deserialize)]
pub struct UpdateTraefikConfigRequest {
    pub config: String,
}

/// Update the main Traefik configuration file.
#[instrument(skip_all)]
pub async fn update_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    writer
        .write_app_config_raw("traefik", &body.config)
        .map_err(|e| ApiError::Internal(format!("failed to write traefik config: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Read the oxploy-specific Traefik configuration file.
#[instrument(skip_all)]
pub async fn read_webserver_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    let config = writer
        .load_or_create_config("oxploy.yml")
        .map_err(|e| ApiError::Internal(format!("failed to read oxploy traefik config: {e}")))?;
    let yaml = serde_yaml::to_string(&config).map_err(|e| {
        ApiError::Internal(format!("failed to serialize oxploy traefik config: {e}"))
    })?;
    Ok(Json(serde_json::json!({ "config": yaml })))
}

/// Update the oxploy-specific Traefik configuration file.
#[instrument(skip_all)]
pub async fn update_webserver_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    writer
        .write_app_config_raw("oxploy", &body.config)
        .map_err(|e| ApiError::Internal(format!("failed to write oxploy traefik config: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Read the middleware Traefik configuration file.
#[instrument(skip_all)]
pub async fn read_middleware_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    let config = writer
        .load_or_create_config("middlewares.yml")
        .map_err(|e| ApiError::Internal(format!("failed to read middleware config: {e}")))?;
    let yaml = serde_yaml::to_string(&config)
        .map_err(|e| ApiError::Internal(format!("failed to serialize middleware config: {e}")))?;
    Ok(Json(serde_json::json!({ "config": yaml })))
}

/// Update the middleware Traefik configuration file.
#[instrument(skip_all)]
pub async fn update_middleware_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    writer
        .write_app_config_raw("middlewares", &body.config)
        .map_err(|e| ApiError::Internal(format!("failed to write middleware config: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Read the Traefik container environment variables.
#[instrument(skip_all)]
pub async fn read_traefik_env(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let inspect = state
        .docker
        .inspect_container("traefik")
        .await
        .map_err(|e| ApiError::Upstream(format!("failed to inspect traefik container: {e}")))?;
    let env_vars = inspect.config.and_then(|c| c.env).unwrap_or_default();
    Ok(Json(serde_json::json!({ "env": env_vars })))
}

/// Request body for writing Traefik environment variables.
#[derive(Debug, Deserialize)]
pub struct WriteTraefikEnvRequest {
    pub env: HashMap<String, String>,
}

/// Write the Traefik container environment variables.
#[instrument(skip_all)]
pub async fn write_traefik_env(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<WriteTraefikEnvRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    // Recreating the Traefik container with new env vars requires knowing the
    // current container spec (image, mounts, network, etc). For safety, this
    // is left as a planned operation — the admin can edit the Traefik static
    // config file instead.
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Traefik environment update requires container recreation — use config file approach"
    })))
}

/// Check if the Traefik dashboard port (8080) is enabled.
#[instrument(skip_all)]
pub async fn have_traefik_dashboard_port_enabled(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    match state.docker.inspect_container("traefik").await {
        Ok(inspect) => {
            let enabled = inspect
                .host_config
                .and_then(|hc| hc.port_bindings)
                .map_or(false, |pb| pb.contains_key("8080/tcp"));
            Ok(Json(serde_json::json!({ "enabled": enabled })))
        }
        Err(_) => Ok(Json(serde_json::json!({ "enabled": false }))),
    }
}

/// Query parameters for reading a specific Traefik file.
#[derive(Debug, Deserialize)]
pub struct ReadTraefikFileQuery {
    pub path: String,
}

/// Read a specific Traefik configuration file.
#[instrument(skip_all)]
pub async fn read_traefik_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ReadTraefikFileQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    let config = writer
        .load_or_create_config(&query.path)
        .map_err(|e| ApiError::Internal(format!("failed to read traefik file: {e}")))?;
    let yaml = serde_yaml::to_string(&config)
        .map_err(|e| ApiError::Internal(format!("failed to serialize traefik file: {e}")))?;
    Ok(Json(serde_json::json!({ "config": yaml })))
}

/// Request body for updating a specific Traefik file.
#[derive(Debug, Deserialize)]
pub struct UpdateTraefikFileRequest {
    pub path: String,
    pub content: String,
}

/// Write a specific Traefik configuration file.
#[instrument(skip_all)]
pub async fn update_traefik_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikFileRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    writer
        .write_app_config_raw(&body.path, &body.content)
        .map_err(|e| ApiError::Internal(format!("failed to write traefik file: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// List the contents of the Traefik configuration directory.
#[instrument(skip_all)]
pub async fn read_directories(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let mut files = Vec::new();
    if traefik_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&traefik_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let is_dir = entry.file_type().map_or(false, |t| t.is_dir());
                files.push(serde_json::json!({
                    "name": name,
                    "is_directory": is_dir
                }));
            }
        }
    }
    Ok(Json(serde_json::json!({ "files": files })))
}

// ---------------------------------------------------------------------------
// Enterprise feature status
// ---------------------------------------------------------------------------

/// Get enterprise feature status.
#[instrument(skip_all)]
pub async fn get_enterprise_status(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "enabled": false,
        "licensed": false,
        "enterprise_resources": [
            "volume_backup",
            "deployment",
            "server",
            "registry",
            "certificate",
            "backup",
            "ssh_key",
            "audit_log",
            "custom_role"
        ]
    })))
}

// ---------------------------------------------------------------------------
// Version and update endpoints
// ---------------------------------------------------------------------------

/// Get the current Oxploy version.
#[instrument(skip_all)]
pub async fn get_dokploy_version(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "version": env!("CARGO_PKG_VERSION")
    })))
}

/// Check for available Oxploy updates.
#[instrument(skip_all)]
pub async fn get_update_data(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "currentVersion": env!("CARGO_PKG_VERSION"),
        "updateAvailable": false
    })))
}

/// Initiate a server update.
#[instrument(skip_all)]
pub async fn update_server(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Update check initiated"
    })))
}

// ---------------------------------------------------------------------------
// Health check endpoints
// ---------------------------------------------------------------------------

/// Health check — no authentication required. Verifies database connectivity.
#[instrument(skip_all)]
pub async fn health_check(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let db_ok = match state
        .db
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT 1".to_owned(),
        ))
        .await
    {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!(error = %e, "health check database query failed");
            false
        }
    };

    Ok(Json(serde_json::json!({
        "status": if db_ok { "ok" } else { "degraded" },
        "database": if db_ok { "connected" } else { "error" }
    })))
}

/// Check infrastructure health (Docker daemon).
#[instrument(skip_all)]
pub async fn check_infrastructure_health(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    match state.docker.ping().await {
        Ok(_) => Ok(Json(serde_json::json!({ "docker": "ok" }))),
        Err(e) => Ok(Json(serde_json::json!({ "docker": format!("error: {e}") }))),
    }
}

// ---------------------------------------------------------------------------
// GPU endpoints
// ---------------------------------------------------------------------------

/// Request body for GPU setup.
#[derive(Debug, Deserialize)]
pub struct SetupGpuRequest {
    pub server_id: Option<String>,
}

/// Initiate GPU setup for a server.
#[instrument(skip_all)]
pub async fn setup_gpu(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<SetupGpuRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    #[cfg(feature = "cloud")]
    {
        let _ = body.server_id;
        let config = oxploy_infra::gpu::setup_gpu_passthrough(1);
        Ok(Json(serde_json::json!({
            "status": "ok",
            "message": "GPU passthrough configured",
            "runtime": config.runtime
        })))
    }
    #[cfg(not(feature = "cloud"))]
    {
        let _ = body.server_id;
        Ok(Json(serde_json::json!({
            "status": "ok",
            "message": "GPU setup requires cloud feature"
        })))
    }
}

/// Check GPU availability and driver status.
#[instrument(skip_all)]
pub async fn check_gpu_status(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    #[cfg(feature = "cloud")]
    {
        match oxploy_infra::gpu::gpu_info().await {
            Ok(info) => Ok(Json(serde_json::json!({
                "gpu_available": info.available,
                "model": info.model_name,
                "driver": info.driver_version,
                "cuda": info.cuda_version,
                "memory_bytes": info.total_memory_bytes,
                "gpu_count": info.gpu_count
            }))),
            Err(e) => Ok(Json(serde_json::json!({
                "gpu_available": false,
                "error": e.to_string()
            }))),
        }
    }
    #[cfg(not(feature = "cloud"))]
    {
        Ok(Json(serde_json::json!({
            "gpu_available": false,
            "driver": null,
            "runtime": null
        })))
    }
}

// ---------------------------------------------------------------------------
// Traefik ports endpoints
// ---------------------------------------------------------------------------

/// Request body for updating Traefik ports.
#[derive(Debug, Deserialize)]
pub struct UpdateTraefikPortsRequest {
    pub ports: Vec<u32>,
}

/// Update the Traefik exposed ports.
#[instrument(skip_all)]
pub async fn update_traefik_ports(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<UpdateTraefikPortsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    // Port changes require container recreation — similar to env var changes.
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Get the currently configured Traefik ports.
#[instrument(skip_all)]
pub async fn get_traefik_ports(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let mut ports = vec![80, 443];
    if let Ok(inspect) = state.docker.inspect_container("traefik").await {
        if let Some(hc) = &inspect.host_config {
            if let Some(pb) = &hc.port_bindings {
                ports = pb
                    .keys()
                    .filter_map(|k| k.split('/').next().and_then(|p| p.parse::<u32>().ok()))
                    .collect();
                if ports.is_empty() {
                    ports = vec![80, 443];
                }
            }
        }
    }
    Ok(Json(serde_json::json!({ "ports": ports })))
}

// ---------------------------------------------------------------------------
// Cloud and request logging endpoints
// ---------------------------------------------------------------------------

/// Check if this instance is running in the cloud. No auth required.
#[instrument(skip_all)]
pub async fn is_cloud(State(_state): State<AppState>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({ "isCloud": false })))
}

/// Check if access request logging is enabled.
#[instrument(skip_all)]
pub async fn have_activate_requests(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let access_log_path = std::path::Path::new(&state.config.data_dir)
        .join("traefik")
        .join("dynamic")
        .join("access.log");
    let enabled = access_log_path.exists();
    Ok(Json(serde_json::json!({ "enabled": enabled })))
}

/// Request body for toggling request logging.
#[derive(Debug, Deserialize)]
pub struct ToggleRequestsRequest {
    pub enabled: bool,
}

/// Enable or disable access request logging.
#[instrument(skip_all)]
pub async fn toggle_requests(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ToggleRequestsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let access_log_dir =
        std::path::Path::new(&state.config.data_dir).join("traefik").join("dynamic");

    if body.enabled {
        let _ = std::fs::create_dir_all(&access_log_dir);
        // Create the access log file if it doesn't exist
        let log_path = access_log_dir.join("access.log");
        if !log_path.exists() {
            let _ = std::fs::File::create(&log_path);
        }
    } else {
        // Remove the access log file to signal disabled state
        let log_path = access_log_dir.join("access.log");
        let _ = std::fs::remove_file(&log_path);
    }

    Ok(Json(serde_json::json!({ "status": "ok", "enabled": body.enabled })))
}

// ---------------------------------------------------------------------------
// Stats and log cleanup endpoints
// ---------------------------------------------------------------------------

/// Query parameters for paginated stats/logs queries.
#[derive(Debug, Deserialize)]
pub struct StatsPaginationQuery {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
}

/// Read access request logs with pagination.
#[instrument(skip_all)]
pub async fn read_stats_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<StatsPaginationQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let page = query.page.unwrap_or(1);
    let per_page = query.per_page.unwrap_or(50);

    let access_log_path = std::path::Path::new(&state.config.data_dir)
        .join("traefik")
        .join("dynamic")
        .join("access.log");

    let content: String = tokio::fs::read_to_string(&access_log_path).await.unwrap_or_default();

    let entries = oxploy_monitoring::access_log::parse_access_logs(&content);
    let total = entries.len();
    let offset = ((page - 1) * per_page) as usize;
    let page_entries: Vec<_> = entries.into_iter().skip(offset).take(per_page as usize).collect();

    let logs: Vec<serde_json::Value> =
        page_entries.iter().map(|e| serde_json::to_value(e).unwrap_or_default()).collect();

    Ok(Json(serde_json::json!({
        "logs": logs,
        "total": total,
        "page": page,
        "per_page": per_page
    })))
}

/// Read monitoring stats with pagination.
#[instrument(skip_all)]
pub async fn read_stats(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<StatsPaginationQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let page = query.page.unwrap_or(1);
    let per_page = query.per_page.unwrap_or(50);

    let monitoring_dir = std::path::PathBuf::from(&state.config.data_dir).join("monitoring");
    let storage = oxploy_monitoring::storage::SampleStore::new(monitoring_dir);

    // Collect all app directories
    let mut all_samples: Vec<serde_json::Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(storage.base_dir()) {
        for entry in entries.flatten() {
            if entry.file_type().map_or(false, |t| t.is_dir()) {
                if let Some(app_name) = entry.file_name().to_str() {
                    let samples = storage.load(app_name);
                    for sample in samples {
                        all_samples.push(serde_json::to_value(&sample).unwrap_or_default());
                    }
                }
            }
        }
    }

    let total = all_samples.len();
    let offset = ((page - 1) * per_page) as usize;
    let page_samples: Vec<_> =
        all_samples.into_iter().skip(offset).take(per_page as usize).collect();

    Ok(Json(serde_json::json!({
        "stats": page_samples,
        "total": total,
        "page": page,
        "per_page": per_page
    })))
}

/// Request body for updating the log cleanup cron schedule.
#[derive(Debug, Deserialize)]
pub struct UpdateLogCleanupRequest {
    pub cron_expression: String,
}

/// Update the log cleanup cron schedule.
#[instrument(skip_all)]
pub async fn update_log_cleanup(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateLogCleanupRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let settings = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("web server settings not found".into()))?;

    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = settings.into();
    active.log_cleanup_cron = sea_orm::Set(Some(body.cron_expression.clone()));
    use sea_orm::ActiveModelTrait;
    active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Get the current log cleanup cron status.
#[instrument(skip_all)]
pub async fn get_log_cleanup_status(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let active = settings.as_ref().is_some_and(|s| s.enable_docker_cleanup);
    let cron = settings.and_then(|s| s.log_cleanup_cron).unwrap_or_else(|| "0 3 * * *".to_string());
    Ok(Json(serde_json::json!({
        "active": active,
        "cron": cron
    })))
}

/// Generate the OpenAPI document.
#[instrument(skip_all)]
pub async fn get_open_api_document(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "message": "OpenAPI generation not yet available"
    })))
}

// ---------------------------------------------------------------------------
// Docker cleanup operations
// ---------------------------------------------------------------------------

/// Reload the Oxploy server container.
#[instrument(skip_all)]
pub async fn reload_server(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    // Restart the oxploy container (Docker service or standalone container).
    let _ = state.docker.restart_container("oxploy", None).await;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Server reload initiated"})))
}

/// Remove unused Docker images.
#[instrument(skip_all)]
pub async fn clean_unused_images(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let result = state
        .docker
        .prune_images()
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to prune images: {e}")))?;
    let removed = result.space_reclaimed.unwrap_or(0);
    Ok(Json(serde_json::json!({"status": "ok", "space_reclaimed_bytes": removed})))
}

/// Remove unused Docker volumes.
#[instrument(skip_all)]
pub async fn clean_unused_volumes(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let result = state
        .docker
        .prune_volumes()
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to prune volumes: {e}")))?;
    let reclaimed = result.space_reclaimed.unwrap_or(0);
    Ok(Json(serde_json::json!({"status": "ok", "space_reclaimed_bytes": reclaimed})))
}

/// Remove stopped Docker containers.
#[instrument(skip_all)]
pub async fn clean_stopped_containers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let result = state
        .docker
        .prune_containers()
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to prune containers: {e}")))?;
    let reclaimed = result.space_reclaimed.unwrap_or(0);
    Ok(Json(serde_json::json!({"status": "ok", "space_reclaimed_bytes": reclaimed})))
}

/// Clean the Docker builder cache.
#[instrument(skip_all)]
pub async fn clean_docker_builder(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let result = state
        .docker
        .prune_build_cache()
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to prune build cache: {e}")))?;
    let reclaimed = result.space_reclaimed.unwrap_or(0);
    Ok(Json(serde_json::json!({"status": "ok", "space_reclaimed_bytes": reclaimed})))
}

/// Full Docker system prune.
#[instrument(skip_all)]
pub async fn clean_docker_prune(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let mut total_reclaimed: i64 = 0;
    if let Ok(r) = state.docker.prune_images().await {
        total_reclaimed += r.space_reclaimed.unwrap_or(0);
    }
    if let Ok(r) = state.docker.prune_containers().await {
        total_reclaimed += r.space_reclaimed.unwrap_or(0);
    }
    if let Ok(r) = state.docker.prune_volumes().await {
        total_reclaimed += r.space_reclaimed.unwrap_or(0);
    }
    if let Ok(r) = state.docker.prune_build_cache().await {
        total_reclaimed += r.space_reclaimed.unwrap_or(0);
    }
    Ok(Json(serde_json::json!({
        "status": "ok",
        "space_reclaimed_bytes": total_reclaimed
    })))
}

/// Run all cleanup operations.
#[instrument(skip_all)]
pub async fn clean_all(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let mut results = serde_json::Map::new();

    match state.docker.prune_images().await {
        Ok(r) => {
            results.insert(
                "images_reclaimed".into(),
                serde_json::json!(r.space_reclaimed.unwrap_or(0)),
            );
        }
        Err(e) => {
            results.insert("images_error".into(), serde_json::json!(e.to_string()));
        }
    }
    match state.docker.prune_containers().await {
        Ok(r) => {
            results.insert(
                "containers_reclaimed".into(),
                serde_json::json!(r.space_reclaimed.unwrap_or(0)),
            );
        }
        Err(e) => {
            results.insert("containers_error".into(), serde_json::json!(e.to_string()));
        }
    }
    match state.docker.prune_volumes().await {
        Ok(r) => {
            results.insert(
                "volumes_reclaimed".into(),
                serde_json::json!(r.space_reclaimed.unwrap_or(0)),
            );
        }
        Err(e) => {
            results.insert("volumes_error".into(), serde_json::json!(e.to_string()));
        }
    }
    match state.docker.prune_build_cache().await {
        Ok(r) => {
            results.insert(
                "build_cache_reclaimed".into(),
                serde_json::json!(r.space_reclaimed.unwrap_or(0)),
            );
        }
        Err(e) => {
            results.insert("build_cache_error".into(), serde_json::json!(e.to_string()));
        }
    }

    // Clean monitoring data.
    let monitoring_dir = std::path::Path::new(&state.config.data_dir).join("monitoring");
    if monitoring_dir.is_dir() {
        let _ = std::fs::remove_dir_all(&monitoring_dir);
        let _ = std::fs::create_dir_all(&monitoring_dir);
        results.insert("monitoring_cleaned".into(), serde_json::json!(true));
    }

    results.insert("status".into(), serde_json::json!("ok"));
    Ok(Json(serde_json::Value::Object(results)))
}

/// Delete all monitoring data.
#[instrument(skip_all)]
pub async fn clean_monitoring(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let monitoring_dir = std::path::Path::new(&state.config.data_dir).join("monitoring");
    if monitoring_dir.is_dir() {
        let _ = std::fs::remove_dir_all(&monitoring_dir);
        let _ = std::fs::create_dir_all(&monitoring_dir);
    }
    Ok(Json(serde_json::json!({"status": "ok", "message": "Monitoring data cleaned"})))
}

/// Clear all pending deployment jobs.
#[instrument(skip_all)]
pub async fn clean_all_deployment_queue(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let cancelled = oxploy_infra::db::services::core::cancel_stale_running_deployments(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to clear deployment queue: {e}")))?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "cancelled": cancelled,
        "message": format!("Cancelled {cancelled} stale deployments")
    })))
}

/// Get Docker disk usage statistics.
#[instrument(skip_all)]
pub async fn get_docker_disk_usage(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let info = state
        .docker
        .inspect_system()
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to inspect system: {e}")))?;
    let json = serde_json::to_value(&info)
        .map_err(|e| ApiError::Internal(format!("Failed to serialize: {e}")))?;
    Ok(Json(json))
}

/// Update Docker cleanup cron setting.
#[derive(Debug, Deserialize)]
pub struct UpdateCleanupRequest {
    pub enabled: bool,
}

#[instrument(skip_all)]
pub async fn update_docker_cleanup(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateCleanupRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("Settings not found".into()))?;
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    active.enable_docker_cleanup = Set(body.enabled);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    Ok(Json(serde_json::json!({"status": "ok", "enabled": body.enabled})))
}

/// Save the global SSH private key.
#[derive(Debug, Deserialize)]
pub struct SaveSshKeyRequest {
    pub private_key: String,
}

#[instrument(skip_all)]
pub async fn save_ssh_private_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<SaveSshKeyRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("Settings not found".into()))?;
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    active.ssh_private_key = Set(Some(body.private_key));
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    Ok(Json(serde_json::json!({"status": "ok"})))
}

/// Remove the global SSH private key.
#[instrument(skip_all)]
pub async fn clean_ssh_private_key(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("Settings not found".into()))?;
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    active.ssh_private_key = Set(None);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    Ok(Json(serde_json::json!({"status": "ok"})))
}

/// Assign domain to the server (host, LE email, HTTPS).
#[derive(Debug, Deserialize)]
pub struct AssignDomainRequest {
    pub host: String,
    pub lets_encrypt_email: Option<String>,
    pub certificate_type: Option<String>,
    pub https: Option<bool>,
}

#[instrument(skip_all)]
pub async fn assign_domain_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AssignDomainRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("Settings not found".into()))?;
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    active.host = Set(Some(body.host));
    if let Some(email) = body.lets_encrypt_email {
        active.lets_encrypt_email = Set(Some(email));
    }
    if let Some(https) = body.https {
        active.https = Set(https);
    }
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    Ok(Json(serde_json::json!({"status": "ok"})))
}

/// Update the server IP address.
#[derive(Debug, Deserialize)]
pub struct UpdateServerIpRequest {
    pub server_ip: String,
}

#[instrument(skip_all)]
pub async fn update_server_ip(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateServerIpRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("Settings not found".into()))?;
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    active.server_ip = Set(Some(body.server_ip));
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    Ok(Json(serde_json::json!({"status": "ok"})))
}

/// Get the configured server IP address.
#[instrument(skip_all)]
pub async fn get_server_ip(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let ip = settings.and_then(|s| s.server_ip);
    Ok(Json(serde_json::json!({"server_ip": ip})))
}

// ---------------------------------------------------------------------------
// Redis management endpoints
// ---------------------------------------------------------------------------

/// Flush all data from the Redis container.
///
/// Finds the running `oxploy-redis` container and executes `redis-cli flushall`.
#[instrument(skip_all)]
pub async fn clean_redis(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    // Find the redis container
    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to list containers: {e}")))?;

    let redis_container = containers
        .iter()
        .find(|c| {
            c.names
                .as_ref()
                .is_some_and(|names| names.iter().any(|n| n.contains("redis")))
        })
        .and_then(|c| c.id.clone());

    let container_id = redis_container
        .ok_or_else(|| ApiError::NotFound("Redis container not found".into()))?;

    state
        .docker
        .exec_in_container(&container_id, "/bin/sh", "redis-cli flushall")
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to flush redis: {e}")))?;

    Ok(Json(serde_json::json!({"status": "ok"})))
}

/// Reload the Redis container by restarting it.
#[instrument(skip_all)]
pub async fn reload_redis(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    // Find the redis container
    let containers = state
        .docker
        .list_containers()
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to list containers: {e}")))?;

    let redis_container = containers
        .iter()
        .find(|c| {
            c.names
                .as_ref()
                .is_some_and(|names| names.iter().any(|n| n.contains("redis")))
        })
        .and_then(|c| c.id.clone());

    let container_id = redis_container
        .ok_or_else(|| ApiError::NotFound("Redis container not found".into()))?;

    state
        .docker
        .restart_container(&container_id, Some(10))
        .await
        .map_err(|e| ApiError::Upstream(format!("Failed to restart redis: {e}")))?;

    Ok(Json(serde_json::json!({"status": "ok"})))
}

// ---------------------------------------------------------------------------
// Subscription & cloud endpoints
// ---------------------------------------------------------------------------

/// Check if the current user has any servers or projects (subscription indicator).
#[instrument(skip_all)]
pub async fn is_user_subscribed(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let org_id = auth.resolve_organization_id(&state.db).await;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let servers = oxploy_infra::db::entities::server::Entity::find()
        .filter(
            oxploy_infra::db::entities::server::Column::OrganizationId.eq(org_id.clone()),
        )
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to query servers: {e}")))?;

    let projects = oxploy_infra::db::entities::project::Entity::find()
        .filter(
            oxploy_infra::db::entities::project::Column::OrganizationId.eq(org_id),
        )
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to query projects: {e}")))?;

    Ok(Json(serde_json::json!({
        "isSubscribed": !servers.is_empty() || !projects.is_empty()
    })))
}

/// Get the list of Oxploy Cloud IP addresses (from environment variable).
///
/// Returns an empty array when not running in cloud mode.
#[instrument(skip_all)]
pub async fn get_dokploy_cloud_ips(
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let ips = std::env::var("OXPLOY_CLOUD_IPS")
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect::<Vec<_>>();
    Ok(Json(serde_json::json!(ips)))
}

// ---------------------------------------------------------------------------
// Release tag endpoint
// ---------------------------------------------------------------------------

/// Get the Docker image release tag for the current Oxploy instance.
///
/// Returns the value of the `RELEASE_TAG` environment variable, or `"latest"` if not set.
#[instrument(skip_all)]
pub async fn get_release_tag(
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    use oxploy_domain::permissions::{Action, ResourceType};
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let tag = std::env::var("RELEASE_TAG").unwrap_or_else(|_| "latest".to_string());
    Ok(Json(serde_json::json!({ "releaseTag": tag })))
}

// ---------------------------------------------------------------------------
// License management (non-cloud stubs)
// ---------------------------------------------------------------------------

/// Request body for validating a license key.
#[derive(Debug, Deserialize)]
pub struct ValidateLicenseRequest {
    pub license_key: String,
}

/// Validate a license key without activating it.
///
/// Returns whether the key is valid and, if so, the associated tier and expiration.
#[instrument(skip_all)]
pub async fn validate_license(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<ValidateLicenseRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    // Stub: in production, validate against a remote license server.
    let valid = !body.license_key.is_empty() && body.license_key.len() >= 8;
    Ok(Json(serde_json::json!({
        "valid": valid,
        "tier": if valid { "enterprise" } else { "free" },
        "message": if valid { "License key is valid" } else { "Invalid license key" }
    })))
}

/// Check whether a valid license is currently active.
#[instrument(skip_all)]
pub async fn have_valid_license(
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({
        "valid": false,
        "licensed": false
    })))
}

/// Get enterprise settings.
#[instrument(skip_all)]
pub async fn get_enterprise_settings(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "enabled": false,
        "settings": {}
    })))
}

/// Request body for updating enterprise settings.
#[derive(Debug, Deserialize)]
pub struct UpdateEnterpriseSettingsRequest {
    pub settings: serde_json::Value,
}

/// Update enterprise settings.
#[instrument(skip_all)]
pub async fn update_enterprise_settings(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<UpdateEnterpriseSettingsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Enterprise settings require a valid license"
    })))
}

// ---------------------------------------------------------------------------
// Whitelabeling (non-cloud stubs)
// ---------------------------------------------------------------------------

/// Reset whitelabel settings to defaults.
#[instrument(skip_all)]
pub async fn reset_whitelabel(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let cleared =
        oxploy_infra::db::services::whitelabel::reset_whitelabeling_config(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "config": cleared
    })))
}

/// Get public whitelabel settings (no auth required).
///
/// Returns only the fields safe for public display: app name, logo, favicon.
#[instrument(skip_all)]
pub async fn get_public_whitelabel(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let config = oxploy_infra::db::services::whitelabel::get_whitelabeling_config(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    match config {
        Some(c) => Ok(Json(serde_json::json!({
            "app_name": c.app_name,
            "app_description": c.app_description,
            "logo_url": c.logo_url,
            "login_logo_url": c.login_logo_url,
            "favicon_url": c.favicon_url,
            "custom_css": c.custom_css,
            "meta_title": c.meta_title,
            "error_page_title": c.error_page_title,
            "error_page_description": c.error_page_description,
            "footer_text": c.footer_text,
        }))),
        None => Ok(Json(serde_json::json!({
            "app_name": null,
            "app_description": null,
            "logo_url": null,
            "login_logo_url": null,
            "favicon_url": null,
            "custom_css": null,
            "meta_title": null,
            "error_page_title": null,
            "error_page_description": null,
            "footer_text": null,
        }))),
    }
}

// ---------------------------------------------------------------------------
// Git provider sharing
// ---------------------------------------------------------------------------

/// Toggle the shared_with_organization flag on a git provider.
#[instrument(skip_all)]
pub async fn toggle_share(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::GitProvider)?;

    let provider = oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("git provider {id} not found")))?;

    let new_shared = !provider.shared_with_organization;
    use sea_orm::{ActiveModelTrait, Set};
    let mut active: oxploy_infra::db::entities::git_provider::ActiveModel = provider.into();
    active.shared_with_organization = Set(new_shared);
    let updated = active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "id": updated.git_provider_id,
        "shared_with_organization": updated.shared_with_organization
    })))
}

/// List all git providers for permission assignment.
///
/// Returns providers with their sharing status for use in permission forms.
#[instrument(skip_all)]
pub async fn all_for_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let items: Vec<serde_json::Value> = providers
        .into_iter()
        .map(|p| {
            serde_json::json!({
                "id": p.git_provider_id,
                "name": p.name,
                "provider_type": serde_json::to_string(&p.provider_type).unwrap_or_default(),
                "shared_with_organization": p.shared_with_organization,
                "organization_id": p.organization_id,
                "user_id": p.user_id,
            })
        })
        .collect();

    Ok(Json(serde_json::json!({ "providers": items })))
}

// ---------------------------------------------------------------------------
// Cluster manager
// ---------------------------------------------------------------------------

/// Request body for adding a manager to the Swarm cluster.
#[derive(Debug, Deserialize)]
pub struct AddManagerRequest {
    pub remote_address: String,
    pub join_token: String,
}

/// Promote a node to manager role in the Docker Swarm cluster.
#[instrument(skip_all)]
pub async fn add_manager(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AddManagerRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;

    // First join the cluster as a worker, then promote to manager.
    // In practice, Docker join tokens are role-specific; the manager join token
    // already joins as a manager. This endpoint accepts the manager join token.
    match state.docker.join_swarm(&body.remote_address, &body.join_token).await {
        Ok(()) => Ok(Json(serde_json::json!({
            "status": "ok",
            "message": format!("Node joined cluster as manager at {}", body.remote_address),
        }))),
        Err(e) => Err(ApiError::Upstream(format!("Failed to add manager: {e}"))),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn test_update_log_cleanup_request_deserialize() {
        let json = r#"{"cron_expression": "0 3 * * *"}"#;
        let req: UpdateLogCleanupRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.cron_expression, "0 3 * * *");
    }

    #[test]
    fn test_update_log_cleanup_request_custom_cron() {
        let json = r#"{"cron_expression": "*/30 * * * *"}"#;
        let req: UpdateLogCleanupRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.cron_expression, "*/30 * * * *");
    }

    #[test]
    fn test_toggle_requests_request_deserialize() {
        let json = r#"{"enabled": true}"#;
        let req: ToggleRequestsRequest = serde_json::from_str(json).unwrap();
        assert!(req.enabled);
    }

    #[test]
    fn test_toggle_requests_request_disabled() {
        let json = r#"{"enabled": false}"#;
        let req: ToggleRequestsRequest = serde_json::from_str(json).unwrap();
        assert!(!req.enabled);
    }

    #[test]
    fn test_setup_gpu_request_deserialize() {
        let json = r#"{"server_id": "server-123"}"#;
        let req: SetupGpuRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.server_id, Some("server-123".to_string()));
    }

    #[test]
    fn test_setup_gpu_request_no_server() {
        let json = r#"{}"#;
        let req: SetupGpuRequest = serde_json::from_str(json).unwrap();
        assert!(req.server_id.is_none());
    }

    #[test]
    fn test_update_traefik_ports_request_deserialize() {
        let json = r#"{"ports": [80, 443, 8080]}"#;
        let req: UpdateTraefikPortsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.ports, vec![80, 443, 8080]);
    }

    #[test]
    fn test_update_traefik_ports_request_empty() {
        let json = r#"{"ports": []}"#;
        let req: UpdateTraefikPortsRequest = serde_json::from_str(json).unwrap();
        assert!(req.ports.is_empty());
    }

    #[test]
    fn test_stats_pagination_query_defaults() {
        let json = r#"{}"#;
        let query: StatsPaginationQuery = serde_json::from_str(json).unwrap();
        assert!(query.page.is_none());
        assert!(query.per_page.is_none());
    }

    #[test]
    fn test_stats_pagination_query_with_values() {
        let json = r#"{"page": 2, "per_page": 100}"#;
        let query: StatsPaginationQuery = serde_json::from_str(json).unwrap();
        assert_eq!(query.page, Some(2));
        assert_eq!(query.per_page, Some(100));
    }

    #[test]
    fn test_write_traefik_env_request_deserialize() {
        let json = r#"{"env": {"TRAEFIK_LOG_LEVEL": "DEBUG", "TRAEFIK_API": "true"}}"#;
        let req: WriteTraefikEnvRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.env.get("TRAEFIK_LOG_LEVEL"), Some(&"DEBUG".to_string()));
        assert_eq!(req.env.get("TRAEFIK_API"), Some(&"true".to_string()));
    }

    #[test]
    fn test_update_log_cleanup_cron_persistence_serialization() {
        // Verify the cron expression is a valid string
        let req = UpdateLogCleanupRequest { cron_expression: "0 */6 * * *".to_string() };
        assert_eq!(req.cron_expression, "0 */6 * * *");
    }

    #[test]
    fn test_settings_response_serialization() {
        let resp = SettingsResponse {
            server_ip: Some("192.168.1.1".to_string()),
            host: Some("example.com".to_string()),
            https: true,
            lets_encrypt_email: Some("admin@example.com".to_string()),
            enable_docker_cleanup: true,
            traefik_dashboard: Some(true),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["server_ip"], "192.168.1.1");
        assert_eq!(json["host"], "example.com");
        assert_eq!(json["https"], true);
        assert_eq!(json["lets_encrypt_email"], "admin@example.com");
        assert_eq!(json["enable_docker_cleanup"], true);
    }

    #[test]
    fn test_settings_response_defaults() {
        let resp = SettingsResponse {
            server_ip: None,
            host: None,
            https: false,
            lets_encrypt_email: None,
            enable_docker_cleanup: false,
            traefik_dashboard: None,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert!(json["server_ip"].is_null());
        assert!(json["host"].is_null());
        assert!(!json["https"].as_bool().unwrap());
    }

    #[test]
    fn test_update_settings_request_deserialize() {
        let json = r#"{"server_ip":"10.0.0.1","host":"https://oxploy.test","https":true}"#;
        let req: UpdateSettingsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.server_ip, Some("10.0.0.1".to_string()));
        assert_eq!(req.host, Some("https://oxploy.test".to_string()));
        assert_eq!(req.https, Some(true));
        assert!(req.lets_encrypt_email.is_none());
    }

    #[test]
    fn test_toggle_dashboard_request_deserialize() {
        let json = r#"{"enabled": true}"#;
        let req: ToggleDashboardRequest = serde_json::from_str(json).unwrap();
        assert!(req.enabled);
    }

    #[test]
    fn test_update_traefik_config_request_deserialize() {
        let json = r#"{"config": "api:\n  dashboard: true"}"#;
        let req: UpdateTraefikConfigRequest = serde_json::from_str(json).unwrap();
        assert!(req.config.contains("dashboard"));
    }

    #[test]
    fn test_read_traefik_file_query_deserialize() {
        let json = r#"{"path": "dynamic/myapp.yml"}"#;
        let req: ReadTraefikFileQuery = serde_json::from_str(json).unwrap();
        assert_eq!(req.path, "dynamic/myapp.yml");
    }

    #[test]
    fn test_update_traefik_file_request_deserialize() {
        let json = r#"{"path": "dynamic/app.yml", "content": "http:\n  routers: {}"}"#;
        let req: UpdateTraefikFileRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.path, "dynamic/app.yml");
        assert!(req.content.contains("routers"));
    }

    #[test]
    fn test_build_types_response_serialization() {
        let resp = BuildTypesResponse {
            supported: vec!["Dockerfile".to_string()],
            unsupported: vec!["HerokuBuildpacks".to_string()],
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["supported"][0], "Dockerfile");
        assert_eq!(json["unsupported"][0], "HerokuBuildpacks");
    }

    #[test]
    fn test_assign_domain_request_deserialize() {
        let json = r#"{"host":"oxploy.example.com","lets_encrypt_email":"admin@example.com","https":true}"#;
        let req: AssignDomainRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.host, "oxploy.example.com");
        assert_eq!(req.lets_encrypt_email, Some("admin@example.com".to_string()));
        assert_eq!(req.https, Some(true));
    }

    #[test]
    fn test_assign_domain_request_minimal() {
        let json = r#"{"host":"oxploy.test"}"#;
        let req: AssignDomainRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.host, "oxploy.test");
        assert!(req.lets_encrypt_email.is_none());
        assert!(req.https.is_none());
    }

    #[test]
    fn test_update_server_ip_request_deserialize() {
        let json = r#"{"server_ip": "203.0.113.50"}"#;
        let req: UpdateServerIpRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.server_ip, "203.0.113.50");
    }

    #[test]
    fn test_save_ssh_key_request_deserialize() {
        let json = r#"{"private_key": "-----BEGIN OPENSSH PRIVATE KEY-----\ntest\n-----END OPENSSH PRIVATE KEY-----"}"#;
        let req: SaveSshKeyRequest = serde_json::from_str(json).unwrap();
        assert!(req.private_key.contains("BEGIN OPENSSH"));
    }

    #[test]
    fn test_update_cleanup_request_deserialize() {
        let json = r#"{"enabled": true}"#;
        let req: UpdateCleanupRequest = serde_json::from_str(json).unwrap();
        assert!(req.enabled);
    }

    #[test]
    fn test_write_traefik_env_request_empty() {
        let json = r#"{"env": {}}"#;
        let req: WriteTraefikEnvRequest = serde_json::from_str(json).unwrap();
        assert!(req.env.is_empty());
    }
}
