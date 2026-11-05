//! LibSQL database service endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use crate::crypto;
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
use oxploy_infra::db::entities::enums::ApplicationStatus;
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::instrument;

/// Container path of the engine's data directory (databases-backups task 1:
/// the `{app}-data` named volume is bound here so data survives redeploys).
const DATA_VOLUME_PATH: &str = "/var/lib/sqld";

/// Container-internal listen port (databases-backups task 6: publish target
/// when an external port is configured).
const INTERNAL_PORT: u16 = 8080;

/// Response for LibSQL resources.
#[derive(Debug, Serialize)]
pub struct LibsqlResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub database_user: String,
    pub docker_image: String,
    pub application_status: String,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::libsql::Model> for LibsqlResponse {
    fn from(m: oxploy_infra::db::entities::libsql::Model) -> Self {
        Self {
            id: m.libsql_id,
            name: m.name,
            app_name: m.app_name,
            database_user: m.database_user,
            docker_image: m.docker_image,
            application_status: format!("{:?}", m.application_status).to_lowercase(),
            environment_id: m.environment_id,
            server_id: m.server_id,
            created_at: m.created_at,
        }
    }
}

/// List all LibSQL services.
#[instrument(skip_all)]
pub async fn list_libsql(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<LibsqlResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::libsql::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<LibsqlResponse> = result.data.into_iter().map(LibsqlResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a LibSQL service.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateLibsqlRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub database_user: String,
    #[garde(length(min = 1, max = 255))]
    pub database_password: String,
    #[garde(skip)]
    pub description: Option<String>,
    #[garde(skip)]
    pub docker_image: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub environment_id: String,
    /// sqld node role: "primary" (default) or "replica"
    /// (databases-backups task 14).
    #[garde(skip)]
    pub sqld_node: Option<String>,
    /// Primary URL this replica replicates from (task 14).
    #[garde(skip)]
    pub sqld_primary_url: Option<String>,
    /// External gRPC port (task 14).
    #[garde(skip)]
    pub external_grpc_port: Option<i32>,
    /// External admin port (task 14).
    #[garde(skip)]
    pub external_admin_port: Option<i32>,
}

/// Create a new LibSQL service.
#[instrument(skip_all)]
pub async fn create_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateLibsqlRequest>,
) -> Result<Json<LibsqlResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Database)?;
    body.validate()?;
    let docker_image = body
        .docker_image
        .unwrap_or_else(|| "ghcr.io/tursodatabase/libsql-server:latest".to_string());
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.database_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let item = oxploy_infra::db::services::infra::create_libsql(
        &state.db,
        body.name,
        body.app_name,
        body.database_user,
        enc_pw,
        docker_image,
        body.environment_id,
    )
    .await?;

    // databases-backups task 14: primary/replica node + external gRPC/admin
    // ports are second-pass columns (the create service predates them).
    let mut active: oxploy_infra::db::entities::libsql::ActiveModel = item.into();
    if let Some(v) = body.description {
        active.description = sea_orm::Set(Some(v));
    }
    if let Some(node) = body.sqld_node.as_deref() {
        active.sqld_node = sea_orm::Set(match node {
            "primary" => oxploy_infra::db::entities::enums::SqldNode::Primary,
            "replica" => oxploy_infra::db::entities::enums::SqldNode::Replica,
            other => {
                return Err(ApiError::BadRequest(format!(
                    "unknown sqld_node '{other}' (expected primary or replica)"
                )));
            }
        });
    }
    if let Some(v) = body.sqld_primary_url {
        active.sqld_primary_url = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.external_grpc_port {
        active.external_grpc_port = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.external_admin_port {
        active.external_admin_port = sea_orm::Set(Some(v));
    }
    let item = sea_orm::ActiveModelTrait::update(active, &state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to save libsql node config: {e}")))?;
    Ok(Json(LibsqlResponse::from(item)))
}

/// Get a LibSQL service by ID.
#[instrument(skip_all)]
pub async fn get_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<LibsqlResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
    Ok(Json(LibsqlResponse::from(item)))
}

/// Delete a LibSQL service by ID.
///
/// J-4 fix (run 6): tear down the deployed engine container (named
/// `{app_name}`) before deleting the row — a plain row delete leaked the
/// running container on `oxploy-network`.
#[instrument(skip_all)]
pub async fn delete_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Database)?;
    // Missing row → 404 (delete-consistency convention: every DB-row delete
    // handler in the routers returns 404 problem+json on a missing id —
    // none return ok:true-on-missing).
    let item = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
    crate::routers::remove_engine_container(&state.docker, &item.app_name).await;
    oxploy_infra::db::services::infra::delete_libsql(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// The value that makes `sqld` require the stored credentials.
///
/// `sqld` has no user or password variables of its own. It reads basic auth
/// from `SQLD_HTTP_AUTH`, so without this any client could read and write.
fn sqld_http_auth(user: &str, password: &str) -> String {
    use base64::Engine;
    let credentials = format!("{user}:{password}");
    format!("basic:{}", base64::engine::general_purpose::STANDARD.encode(credentials))
}

/// Deploy a LibSQL service.
#[instrument(skip_all)]
pub async fn deploy_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    deploy_libsql_impl(&state, &id).await
}

/// Shared deploy implementation used by both the synchronous deploy endpoint
/// and the deploy-with-logs background job (wiring-fixes task 8).
async fn deploy_libsql_impl(
    state: &AppState,
    id: &str,
) -> Result<Json<serde_json::Value>, ApiError> {
    let item = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;

    oxploy_infra::db::services::infra::update_libsql_status(
        &state.db,
        id,
        ApplicationStatus::Running,
    )
    .await?;

    state.docker.pull_image_blocking(&item.docker_image).await?;

    let mut env: HashMap<String, String> = HashMap::new();
    // databases-backups task 14: honor the stored node role (replicas point
    // at the primary via SQLD_PRIMARY_URL).
    env.insert(
        "SQLD_NODE".into(),
        match item.sqld_node {
            oxploy_infra::db::entities::enums::SqldNode::Primary => "primary",
            oxploy_infra::db::entities::enums::SqldNode::Replica => "replica",
        }
        .into(),
    );
    if let Some(ref url) = item.sqld_primary_url {
        env.insert("SQLD_PRIMARY_URL".into(), url.clone());
    }
    let db_password =
        crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    env.insert("SQLD_HTTP_AUTH".into(), sqld_http_auth(&item.database_user, &db_password));
    if let Some(ref extra_env) = item.env {
        for line in extra_env.lines() {
            if let Some((k, v)) = line.split_once('=') {
                env.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }

    let mut labels: HashMap<String, String> = HashMap::new();
    labels.insert("com.oxploy.type".into(), "libsql".into());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    // databases-backups task 1/6: bind the persistent data volume, attach
    // the shared oxploy-network (so app -> DB DNS resolves), and publish
    // the external port on the host when one is configured.
    let port_bindings: Vec<(u16, u16, &str)> = item
        .external_port
        .and_then(|p| u16::try_from(p).ok())
        .map(|p| vec![(p, INTERNAL_PORT, "tcp")])
        .unwrap_or_default();
    let binds = vec![format!("{}-data:{DATA_VOLUME_PATH}", item.app_name)];
    #[allow(clippy::redundant_clone)]
    match state
        .docker
        .create_and_start_full(
            &item.app_name,
            &item.docker_image,
            env.clone(),
            labels.clone(),
            binds,
            port_bindings.clone(),
            Some(oxploy_domain::compose::OXPLOY_NETWORK),
            None,
            vec![],
        )
        .await
    {
        Ok(container_id) => {
            oxploy_infra::db::services::infra::update_libsql_status(
                &state.db,
                id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({
                "status": "ok",
                "message": "LibSQL deployed",
                "container_id": container_id,
            })))
        }
        Err(e) => {
            // Only remove+recreate on an explicit name conflict (409); any
            // other error surfaces instead of blindly deleting a
            // possibly-healthy container (wiring-fixes task 8).
            let is_conflict = matches!(
                &e,
                oxploy_infra::error::InfraError::Docker(
                    bollard::errors::Error::DockerResponseServerError { status_code: 409, .. }
                )
            );
            if !is_conflict {
                oxploy_infra::db::services::infra::update_libsql_status(
                    &state.db,
                    id,
                    ApplicationStatus::Error,
                )
                .await?;
                return Err(ApiError::Upstream(format!("failed to deploy LibSQL container: {e}")));
            }
            state.docker.remove_container(&item.app_name, true).await?;
            state
                .docker
                .create_and_start_full(
                    &item.app_name,
                    &item.docker_image,
                    env,
                    labels,
                    vec![format!("{}-data:{DATA_VOLUME_PATH}", item.app_name)],
                    port_bindings,
                    Some(oxploy_domain::compose::OXPLOY_NETWORK),
                    None,
                    vec![],
                )
                .await?;
            oxploy_infra::db::services::infra::update_libsql_status(
                &state.db,
                id,
                ApplicationStatus::Done,
            )
            .await?;
            Ok(Json(serde_json::json!({"status": "ok", "message": "LibSQL redeployed"})))
        }
    }
}

/// Stop a LibSQL service.
#[instrument(skip_all)]
pub async fn stop_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;

    state.docker.stop_container(&item.app_name, Some(30)).await?;
    oxploy_infra::db::services::infra::update_libsql_status(
        &state.db,
        &id,
        ApplicationStatus::Idle,
    )
    .await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "LibSQL stopped"})))
}

/// Start a LibSQL service.
#[instrument(skip_all)]
pub async fn start_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;

    state.docker.start_container_by_name(&item.app_name).await?;
    oxploy_infra::db::services::infra::update_libsql_status(
        &state.db,
        &id,
        ApplicationStatus::Done,
    )
    .await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "LibSQL started"})))
}

/// Request body for saving environment variables.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env: Option<String>,
}

/// Save environment variables for a LibSQL service.
#[instrument(skip_all)]
pub async fn save_environment_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    oxploy_infra::db::services::infra::update_libsql_env(&state.db, &id, body.env).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Environment variables saved"})))
}

/// Request body for saving connection / external port settings.
#[derive(Debug, Deserialize)]
pub struct SaveConnectionRequest {
    pub external_port: Option<i32>,
}

/// Save connection details for a LibSQL service.
#[instrument(skip_all)]
pub async fn save_connection_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveConnectionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    // databases-backups task 6 (upstream postgres.ts:195-227): validate the
    // port range, reject ports already published by an application, then
    // redeploy so the published port actually takes effect.
    if let Some(port) = body.external_port
        && !(1..=65535).contains(&port)
    {
        return Err(ApiError::BadRequest(format!(
            "external port {port} must be between 1 and 65535"
        )));
    }
    if let Some(port) = body.external_port {
        use oxploy_infra::db::entities::port;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
        let in_use = port::Entity::find()
            .filter(port::Column::PublishedPort.eq(port))
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("port conflict check failed: {e}")))?;
        if in_use.is_some() {
            return Err(ApiError::BadRequest(format!("port {port} is already in use")));
        }
    }
    oxploy_infra::db::services::infra::update_libsql_external_port(
        &state.db,
        &id,
        body.external_port,
    )
    .await?;
    if body.external_port.is_some() {
        let _ = deploy_libsql_impl(&state, &id).await?;
    }
    Ok(Json(serde_json::json!({"status": "ok", "message": "Connection settings saved"})))
}

/// Request body for changing the application status.
#[derive(Debug, Deserialize)]
pub struct ChangeStatusRequest {
    pub application_status: String,
}

/// Change status of a LibSQL service.
#[instrument(skip_all)]
pub async fn change_status_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangeStatusRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let status = match body.application_status.as_str() {
        "idle" => ApplicationStatus::Idle,
        "running" => ApplicationStatus::Running,
        "done" => ApplicationStatus::Done,
        "error" => ApplicationStatus::Error,
        other => {
            return Err(ApiError::BadRequest(format!(
                "Invalid status '{other}'. Must be one of: idle, running, done, error"
            )));
        }
    };
    oxploy_infra::db::services::infra::update_libsql_status(&state.db, &id, status).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Status updated"})))
}

/// Get stats for a LibSQL service.
#[instrument(skip_all)]
pub async fn stats_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;

    use futures::StreamExt;
    let mut stream = state.docker.stats(&item.app_name);
    if let Some(result) = stream.next().await {
        let stats = result.map_err(|e| ApiError::Upstream(format!("Failed to get stats: {e}")))?;
        let json = serde_json::to_value(&stats)
            .map_err(|e| ApiError::Internal(format!("Failed to serialize stats: {e}")))?;
        Ok(Json(json))
    } else {
        Ok(Json(serde_json::json!({"status": "ok", "message": "No stats available"})))
    }
}

// ---------------------------------------------------------------------------
// Lifecycle operations
// ---------------------------------------------------------------------------

/// Deploy LibSQL with log streaming (creates deployment record + spawns deploy).
#[instrument(skip_all)]
pub async fn deploy_with_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("libsql-deploy-{}", db_entry.app_name),
        format!("{}/deployments/libsql-{id}/log", state.config.data_dir.trim_end_matches('/')),
        None,
        None,
    )
    .await?;

    let bg_state = state.clone();
    let event_bus = state.event_bus.clone();
    let deployment_id = deployment.deployment_id.clone();
    let app_name = db_entry.app_name.clone();
    let deploy_id = id.clone();
    tokio::spawn(async move {
        event_bus
            .broadcast(format!(
                "{{\"type\":\"deploy_start\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\"}}"
            ))
            .await;

        match deploy_libsql_impl(&bg_state, &deploy_id).await {
            Ok(_) => {
                let _ = oxploy_infra::db::services::core::update_deployment_status(
                    &bg_state.db,
                    &deployment_id,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Done,
                )
                .await;
                event_bus
                    .broadcast(format!(
                        "{{\"type\":\"deploy_done\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\"}}"
                    ))
                    .await;
            }
            Err(e) => {
                tracing::error!(deployment_id = %deployment_id, error = ?e, "libsql deploy-with-logs failed");
                let _ = oxploy_infra::db::services::core::update_deployment_status(
                    &bg_state.db,
                    &deployment_id,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                )
                .await;
                event_bus
                    .broadcast(format!(
                        "{{\"type\":\"deploy_error\",\"deploymentId\":\"{deployment_id}\",\"app\":\"{app_name}\",\"error\":\"{e:?}\"}}"
                    ))
                    .await;
            }
        }
    });

    Ok(Json(serde_json::json!({
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

/// Change the LibSQL database password.
#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub new_password: String,
}

#[instrument(skip_all)]
pub async fn change_password(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let existing = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;

    // LibSQL reads auth from SQLD_HTTP_AUTH at startup — no live ALTER.
    // Password change takes effect on next rebuild/redeploy.
    tracing::info!(container = %existing.app_name, "libsql password updated in DB, will apply on next rebuild");

    let mut active: oxploy_infra::db::entities::libsql::ActiveModel = existing.into();
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.new_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    active.database_password = Set(enc_pw);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update password: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Rebuild the LibSQL container (remove and redeploy).
#[instrument(skip_all)]
pub async fn rebuild(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
    let _ = state.docker.stop_container(&db_entry.app_name, Some(5)).await;
    let _ = state.docker.remove_container(&db_entry.app_name, true).await;
    deploy_libsql(auth, State(state), Path(id)).await
}

/// Reload the LibSQL container (stop then start).
#[instrument(skip_all)]
pub async fn reload(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
    state
        .docker
        .stop_container(&db_entry.app_name, Some(10))
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to stop database: {e}")))?;
    state
        .docker
        .start_container_by_name(&db_entry.app_name)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to start database: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Read LibSQL container logs.
#[derive(Debug, Deserialize)]
pub struct ReadLogsParams {
    #[serde(default = "default_tail")]
    pub tail: u64,
    /// Only return log lines emitted after this UNIX timestamp
    /// (databases-backups task 8; upstream postgres.ts `since` param).
    pub since: Option<i64>,
    /// Case-insensitive substring filter (upstream `search` param).
    pub search: Option<String>,
}

fn default_tail() -> u64 {
    100
}

#[instrument(skip_all)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ReadLogsParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
    let log_stream =
        state.docker.container_logs_once(&db_entry.app_name, params.tail, params.since);
    use futures::StreamExt;
    let logs: Vec<String> = log_stream
        .filter_map(|item| async move {
            match item {
                Ok(lo) => Some(lo.to_string()),
                Err(_) => None,
            }
        })
        .take(500)
        .collect()
        .await;
    let mut logs = logs.join("");
    // databases-backups task 8: case-insensitive search filter.
    if let Some(term) = params.search.as_deref().filter(|t| !t.is_empty()) {
        let lower = term.to_lowercase();
        logs = logs
            .lines()
            .filter(|l| l.to_lowercase().contains(&lower))
            .collect::<Vec<_>>()
            .join("\n");
    }
    Ok(Json(serde_json::json!({ "logs": logs })))
}

/// Move the LibSQL database to a different environment.
#[derive(Debug, Deserialize)]
pub struct MoveDatabaseRequest {
    pub target_environment_id: String,
}

#[instrument(skip_all)]
pub async fn move_database(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveDatabaseRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let existing = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;
    use sea_orm::ActiveModelTrait;
    let mut active: oxploy_infra::db::entities::libsql::ActiveModel = existing.into();
    active.environment_id = Set(body.target_environment_id);
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to move database: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Search LibSQL databases.
#[derive(Debug, Deserialize)]
pub struct SearchParams {
    pub q: Option<String>,
}

#[instrument(skip_all)]
pub async fn search(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let all = oxploy_infra::db::services::infra::find_all_libsql(&state.db).await?;
    let filtered: Vec<_> = if let Some(ref q) = params.q {
        all.into_iter().filter(|d| d.name.contains(q) || d.app_name.contains(q)).collect()
    } else {
        all
    };
    let items: Vec<LibsqlResponse> = filtered.into_iter().map(LibsqlResponse::from).collect();
    let total = items.len();
    Ok(Json(serde_json::json!({"items": items, "total": total})))
}

// ---------------------------------------------------------------------------
// Update mutation (databases-backups task 7; upstream postgres.ts:395)
// ---------------------------------------------------------------------------

/// Request body for updating a LibSQL service.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateLibsqlRequest {
    /// Database / service name.
    pub name: Option<String>,
    /// Database login user.
    pub database_user: Option<String>,
    /// Docker image to run.
    pub docker_image: Option<String>,
    /// Free-form description.
    pub description: Option<String>,
    /// Container entrypoint override.
    pub command: Option<String>,
    /// Soft memory reservation (Docker format, e.g. "256m").
    pub memory_reservation: Option<String>,
    /// Hard memory limit (Docker format, e.g. "512m").
    pub memory_limit: Option<String>,
    /// Soft CPU reservation (e.g. "0.25").
    pub cpu_reservation: Option<String>,
    /// Hard CPU limit (e.g. "0.50").
    pub cpu_limit: Option<String>,
    /// sqld node role: "primary" or "replica" (databases-backups task 14).
    pub sqld_node: Option<String>,
    /// Primary URL this replica replicates from (task 14).
    pub sqld_primary_url: Option<String>,
    /// External gRPC port (task 14).
    pub external_grpc_port: Option<i32>,
    /// External admin port (task 14).
    pub external_admin_port: Option<i32>,
    /// Redeploy after persisting the changes.
    #[serde(default)]
    pub redeploy: bool,
}

/// Update a LibSQL service (image, database, resources, node role) and
/// optionally redeploy so the changes take effect.
#[instrument(skip_all)]
pub async fn update_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateLibsqlRequest>,
) -> Result<Json<LibsqlResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let existing = oxploy_infra::db::services::infra::find_libsql_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("libsql {id} not found")))?;

    let mut active: oxploy_infra::db::entities::libsql::ActiveModel = existing.into();
    if let Some(v) = body.name {
        active.name = sea_orm::Set(v);
    }
    if let Some(v) = body.database_user {
        active.database_user = sea_orm::Set(v);
    }
    if let Some(v) = body.docker_image {
        active.docker_image = sea_orm::Set(v);
    }
    if let Some(v) = body.description {
        active.description = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.command {
        active.command = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.memory_reservation {
        active.memory_reservation = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.memory_limit {
        active.memory_limit = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.cpu_reservation {
        active.cpu_reservation = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.cpu_limit {
        active.cpu_limit = sea_orm::Set(Some(v));
    }
    if let Some(node) = body.sqld_node.as_deref() {
        active.sqld_node = sea_orm::Set(match node {
            "primary" => oxploy_infra::db::entities::enums::SqldNode::Primary,
            "replica" => oxploy_infra::db::entities::enums::SqldNode::Replica,
            other => {
                return Err(ApiError::BadRequest(format!(
                    "unknown sqld_node '{other}' (expected primary or replica)"
                )));
            }
        });
    }
    if let Some(v) = body.sqld_primary_url {
        active.sqld_primary_url = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.external_grpc_port {
        active.external_grpc_port = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.external_admin_port {
        active.external_admin_port = sea_orm::Set(Some(v));
    }
    let updated = sea_orm::ActiveModelTrait::update(active, &state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update libsql: {e}")))?;
    if body.redeploy {
        let _ = deploy_libsql_impl(&state, &id).await?;
    }
    Ok(Json(LibsqlResponse::from(updated)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// Regression (P00.S09): `SQLD_DB_USER` and `SQLD_DB_PASS` do not exist in
    /// `sqld`, so stored credentials were never enforced.
    #[test]
    fn sqld_auth_uses_basic_credentials() {
        assert_eq!(sqld_http_auth("app", "s3cret"), "basic:YXBwOnMzY3JldA==");
    }

    // ---------- LibsqlResponse ----------

    #[test]
    fn libsql_response_serialize() {
        let resp = LibsqlResponse {
            id: "libsql-01".into(),
            name: "my-libsql".into(),
            app_name: "my-libsql-app".into(),
            database_user: "admin".into(),
            docker_image: "ghcr.io/tursodatabase/libsql-server:latest".into(),
            application_status: "done".into(),
            environment_id: "env-01".into(),
            server_id: Some("srv-01".into()),
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let val = serde_json::to_value(&resp).unwrap();
        assert_eq!(val["id"], "libsql-01");
        assert_eq!(val["name"], "my-libsql");
        assert_eq!(val["app_name"], "my-libsql-app");
        assert_eq!(val["database_user"], "admin");
        assert_eq!(val["docker_image"], "ghcr.io/tursodatabase/libsql-server:latest");
        assert_eq!(val["application_status"], "done");
        assert_eq!(val["environment_id"], "env-01");
        assert_eq!(val["server_id"], "srv-01");
        assert_eq!(val["created_at"], "2025-01-01T00:00:00Z");
    }

    #[test]
    fn libsql_response_serialize_none_fields() {
        let resp = LibsqlResponse {
            id: "libsql-02".into(),
            name: "libsql".into(),
            app_name: "libsql-app".into(),
            database_user: "user".into(),
            docker_image: "ghcr.io/tursodatabase/libsql-server:latest".into(),
            application_status: "idle".into(),
            environment_id: "env-02".into(),
            server_id: None,
            created_at: "2025-06-01T00:00:00Z".into(),
        };
        let val = serde_json::to_value(&resp).unwrap();
        assert!(val["server_id"].is_null());
    }

    // ---------- CreateLibsqlRequest ----------

    #[test]
    fn create_libsql_request_deserialize_valid() {
        let json = r#"{
            "name": "my-libsql",
            "app_name": "my-libsql-app",
            "database_user": "admin",
            "database_password": "secret123",
            "docker_image": "ghcr.io/tursodatabase/libsql-server:latest",
            "environment_id": "env-01"
        }"#;
        let req: CreateLibsqlRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "my-libsql");
        assert_eq!(req.app_name, "my-libsql-app");
        assert_eq!(req.database_user, "admin");
        assert_eq!(req.database_password, "secret123");
        assert_eq!(req.docker_image, Some("ghcr.io/tursodatabase/libsql-server:latest".into()));
        assert_eq!(req.environment_id, "env-01");
    }

    #[test]
    fn create_libsql_request_deserialize_minimal() {
        let json = r#"{
            "name": "libsql",
            "app_name": "libsql-app",
            "database_user": "u",
            "database_password": "pw",
            "environment_id": "env-01"
        }"#;
        let req: CreateLibsqlRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.docker_image, None);
    }

    #[test]
    fn create_libsql_request_validate_passes() {
        let req = CreateLibsqlRequest {
            description: None,
            name: "my-libsql".into(),
            app_name: "my-libsql-app".into(),
            database_user: "admin".into(),
            database_password: "secret123".into(),
            docker_image: Some("ghcr.io/tursodatabase/libsql-server:latest".into()),
            environment_id: "env-01".into(),
            sqld_node: None,
            sqld_primary_url: None,
            external_grpc_port: None,
            external_admin_port: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_libsql_request_validate_empty_name_fails() {
        let req = CreateLibsqlRequest {
            description: None,
            name: String::new(),
            app_name: "app".into(),
            database_user: "u".into(),
            database_password: "pw".into(),
            docker_image: None,
            environment_id: "env".into(),
            sqld_node: None,
            sqld_primary_url: None,
            external_grpc_port: None,
            external_admin_port: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_libsql_request_validate_name_too_long_fails() {
        let req = CreateLibsqlRequest {
            description: None,
            name: "a".repeat(256),
            app_name: "app".into(),
            database_user: "u".into(),
            database_password: "pw".into(),
            docker_image: None,
            environment_id: "env".into(),
            sqld_node: None,
            sqld_primary_url: None,
            external_grpc_port: None,
            external_admin_port: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_libsql_request_validate_empty_env_id_fails() {
        let req = CreateLibsqlRequest {
            description: None,
            name: "libsql".into(),
            app_name: "app".into(),
            database_user: "u".into(),
            database_password: "pw".into(),
            docker_image: None,
            environment_id: String::new(),
            sqld_node: None,
            sqld_primary_url: None,
            external_grpc_port: None,
            external_admin_port: None,
        };
        assert!(req.validate().is_err());
    }

    // ---------- SaveEnvironmentRequest ----------

    #[test]
    fn save_environment_request_deserialize_with_env() {
        let json = r#"{"env": "KEY=VALUE\nOTHER=VAL2"}"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.env, Some("KEY=VALUE\nOTHER=VAL2".into()));
    }

    #[test]
    fn save_environment_request_deserialize_null_env() {
        let json = r#"{"env": null}"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.env, None);
    }

    #[test]
    fn save_environment_request_deserialize_missing_field() {
        let json = r#"{}"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.env, None);
    }

    // ---------- SaveConnectionRequest ----------

    #[test]
    fn save_connection_request_deserialize_with_port() {
        let json = r#"{"external_port": 8080}"#;
        let req: SaveConnectionRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.external_port, Some(8080));
    }

    #[test]
    fn save_connection_request_deserialize_null_port() {
        let json = r#"{"external_port": null}"#;
        let req: SaveConnectionRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.external_port, None);
    }

    // ---------- ChangeStatusRequest ----------

    #[test]
    fn change_status_request_deserialize() {
        let json = r#"{"application_status": "idle"}"#;
        let req: ChangeStatusRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.application_status, "idle");
    }

    #[test]
    fn change_status_request_roundtrip() {
        for status in ["idle", "running", "done", "error"] {
            let json = format!(r#"{{"application_status": "{status}"}}"#);
            let req: ChangeStatusRequest = serde_json::from_str(&json).unwrap();
            assert_eq!(req.application_status, status);
        }
    }

    // ---------- ChangePasswordRequest ----------

    #[test]
    fn change_password_request_deserialize() {
        let json = r#"{"new_password": "super-secret"}"#;
        let req: ChangePasswordRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.new_password, "super-secret");
    }

    // ---------- ReadLogsParams ----------

    #[test]
    fn read_logs_params_deserialize_with_tail() {
        let json = r#"{"tail": 50}"#;
        let req: ReadLogsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.tail, 50);
    }

    #[test]
    fn create_libsql_request_node_fields_deserialize() {
        let req: CreateLibsqlRequest = serde_json::from_str(
            r#"{"name":"n","app_name":"a","database_user":"u","database_password":"p","environment_id":"e","sqld_node":"replica","sqld_primary_url":"http://p:8080","external_grpc_port":5001,"external_admin_port":6001}"#,
        )
        .unwrap();
        assert_eq!(req.sqld_node.as_deref(), Some("replica"));
        assert_eq!(req.external_grpc_port, Some(5001));
        assert_eq!(req.external_admin_port, Some(6001));
    }

    #[test]
    fn read_logs_params_default_tail() {
        let json = r#"{}"#;
        let req: ReadLogsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.tail, 100);
    }

    // ---------- MoveDatabaseRequest ----------

    #[test]
    fn move_database_request_deserialize() {
        let json = r#"{"target_environment_id": "env-new"}"#;
        let req: MoveDatabaseRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.target_environment_id, "env-new");
    }

    // ---------- SearchParams ----------

    #[test]
    fn search_params_deserialize_with_query() {
        let json = r#"{"q": "libsql"}"#;
        let req: SearchParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, Some("libsql".into()));
    }

    #[test]
    fn search_params_deserialize_null_query() {
        let json = r#"{"q": null}"#;
        let req: SearchParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, None);
    }

    #[test]
    fn search_params_deserialize_missing() {
        let json = r#"{}"#;
        let req: SearchParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, None);
    }
}
