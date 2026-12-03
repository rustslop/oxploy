//! PostgreSQL database service endpoints.

#![allow(missing_docs)]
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
use oxploy_infra::server::ServerContext;
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Container path of the engine's data directory (databases-backups task 1:
/// Container-internal listen port (databases-backups task 6: publish target
/// Response for Postgres resources.
#[derive(Debug, Serialize)]
pub struct PostgresResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub database_name: String,
    pub database_user: String,
    pub description: Option<String>,
    pub docker_image: String,
    pub application_status: String,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub network_id: Option<String>,
    pub command: Option<String>,
    pub args: Option<serde_json::Value>,
    pub cpu_limit: Option<String>,
    pub cpu_reservation: Option<String>,
    pub memory_limit: Option<String>,
    pub memory_reservation: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::postgres::Model> for PostgresResponse {
    fn from(m: oxploy_infra::db::entities::postgres::Model) -> Self {
        Self {
            id: m.postgres_id,
            name: m.name,
            app_name: m.app_name,
            database_name: m.database_name,
            database_user: m.database_user,
            description: m.description,
            docker_image: m.docker_image,
            application_status: format!("{:?}", m.application_status).to_lowercase(),
            environment_id: m.environment_id,
            server_id: m.server_id,
            network_id: m.network_id,
            command: m.command,
            args: m.args,
            cpu_limit: m.cpu_limit,
            cpu_reservation: m.cpu_reservation,
            memory_limit: m.memory_limit,
            memory_reservation: m.memory_reservation,
            created_at: m.created_at,
        }
    }
}

/// List all Postgres services.
#[instrument(skip_all)]
pub async fn list_postgres(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PostgresResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::postgres::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<PostgresResponse> =
        result.data.into_iter().map(PostgresResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a Postgres service.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreatePostgresRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub database_name: String,
    #[garde(length(min = 1, max = 255))]
    pub database_user: String,
    #[garde(length(min = 1, max = 255))]
    pub database_password: String,
    #[garde(length(max = 1000))]
    pub description: Option<String>,
    #[garde(skip)]
    pub docker_image: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub environment_id: String,
    #[garde(skip)]
    #[serde(default)]
    pub server_id: Option<String>,
    #[garde(skip)]
    #[serde(default)]
    pub network_id: Option<String>,
}

/// Create a new Postgres service.
#[instrument(skip_all)]
pub async fn create_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePostgresRequest>,
) -> Result<Json<PostgresResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Database)?;
    body.validate()?;
    let (resolved_server_id, resolved_network_id) =
        super::network::resolve_and_validate_target_network(
            &state.db,
            body.server_id.as_deref(),
            None,
            body.network_id.as_deref(),
        )
        .await?;
    let docker_image = body.docker_image.unwrap_or_else(|| "postgres:16-alpine".to_string());
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.database_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let mut item = oxploy_infra::db::services::infra::create_postgres(
        &state.db,
        body.name,
        body.app_name,
        body.database_name,
        body.database_user,
        enc_pw,
        docker_image,
        body.environment_id,
    )
    .await?;
    if body.description.is_some() || resolved_server_id.is_some() || resolved_network_id.is_some() {
        let mut active: oxploy_infra::db::entities::postgres::ActiveModel = item.into();
        if let Some(desc) = body.description {
            active.description = Set(Some(desc));
        }
        if resolved_server_id.is_some() {
            active.server_id = Set(resolved_server_id);
        }
        if resolved_network_id.is_some() {
            active.network_id = Set(resolved_network_id);
        }
        item = sea_orm::ActiveModelTrait::update(active, &state.db).await?;
    }
    Ok(Json(PostgresResponse::from(item)))
}

/// Get a Postgres service by ID.
#[instrument(skip_all)]
pub async fn get_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PostgresResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    Ok(Json(PostgresResponse::from(item)))
}

/// Delete a Postgres service by ID.
///
/// J-4 fix (run 6): the deployed engine container is named `{app_name}` and
/// kept running on `oxploy-network` after the row was gone. Tear it down
/// (best-effort) before deleting the row.
#[instrument(skip_all)]
pub async fn delete_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Database)?;
    // Missing row → 404 (delete-consistency convention: every DB-row delete
    // handler in the routers returns 404 problem+json on a missing id —
    // none return ok:true-on-missing).
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    crate::routers::remove_engine_container(&state.db, item.server_id.as_deref(), &item.app_name)
        .await;
    oxploy_infra::db::services::infra::delete_postgres(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy a Postgres service.
///
/// Pulls the Docker image, creates (or updates) the container with the
/// appropriate database environment variables, and sets status to "done".
#[instrument(skip_all)]
/// Shared helper to enqueue a managed database container deployment onto the
/// durable `job` queue (P02.S03).
///
/// The deployment record and the job are one transaction: a job the queue
/// does not take leaves no record behind (JOB-022).
pub(crate) async fn enqueue_database_deploy(
    state: &AppState,
    database_type: oxploy_jobs::job::DatabaseDeployType,
    kind_slug: &str,
    database_id: &str,
    app_name: &str,
    server_id: Option<String>,
    actor: oxploy_jobs::queue::Actor,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    use sea_orm::TransactionTrait;

    let log_path = format!(
        "{}/deployments/{kind_slug}-{database_id}/log",
        state.config.data_dir.trim_end_matches('/')
    );
    let tx = state.db.begin().await?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &tx,
        format!("{kind_slug}-deploy-{app_name}"),
        log_path.clone(),
        None,
        None,
    )
    .await?;

    let payload = oxploy_jobs::job::DatabaseDeployJob {
        deployment_id: deployment.deployment_id.clone(),
        database_type,
        database_id: database_id.to_owned(),
        server_id: server_id.clone(),
        data_dir: state.config.data_dir.clone(),
        log_path,
    };
    let db_service_kind = match database_type {
        oxploy_jobs::job::DatabaseDeployType::Postgres => {
            oxploy_domain::service_dependency::ServiceKind::Postgres
        }
        oxploy_jobs::job::DatabaseDeployType::Mysql => {
            oxploy_domain::service_dependency::ServiceKind::Mysql
        }
        oxploy_jobs::job::DatabaseDeployType::Mariadb => {
            oxploy_domain::service_dependency::ServiceKind::Mariadb
        }
        oxploy_jobs::job::DatabaseDeployType::Mongo => {
            oxploy_domain::service_dependency::ServiceKind::Mongo
        }
        oxploy_jobs::job::DatabaseDeployType::Redis => {
            oxploy_domain::service_dependency::ServiceKind::Redis
        }
        oxploy_jobs::job::DatabaseDeployType::Libsql => {
            oxploy_domain::service_dependency::ServiceKind::Libsql
        }
    };
    let cascade = oxploy_jobs::dependencies::dependents_of(
        &state.db,
        &oxploy_domain::service_dependency::ServiceRef::new(db_service_kind, database_id),
    )
    .await
    .map_err(|e| ApiError::Internal(format!("failed to resolve service dependencies: {e}")))?;

    let new_job = oxploy_jobs::queue::NewJob::new(
        oxploy_infra::db::entities::enums::JobKind::DatabaseDeploy,
        &payload,
        server_id.as_deref(),
        actor,
    )
    .map_err(ApiError::from)?
    .with_cascade(&cascade);
    let queued = oxploy_jobs::queue::enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
    tx.commit().await?;

    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "job_id": queued.id,
            "deploymentId": deployment.deployment_id,
            "status": "queued"
        })),
    ))
}

pub async fn deploy_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    enqueue_database_deploy(
        &state,
        oxploy_jobs::job::DatabaseDeployType::Postgres,
        "postgres",
        &id,
        &item.app_name,
        item.server_id,
        crate::routers::actor_of(&auth),
    )
    .await
}

async fn deploy_postgres_impl(
    state: &AppState,
    actor: oxploy_jobs::queue::Actor,
    id: &str,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    enqueue_database_deploy(
        state,
        oxploy_jobs::job::DatabaseDeployType::Postgres,
        "postgres",
        id,
        &item.app_name,
        item.server_id,
        actor,
    )
    .await
}

/// Stop a Postgres service.
#[instrument(skip_all)]
pub async fn stop_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    ctx.docker().stop_container(&item.app_name, Some(30)).await?;
    oxploy_infra::db::services::infra::update_postgres_status(
        &state.db,
        &id,
        ApplicationStatus::Idle,
    )
    .await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "Postgres stopped"})))
}

/// Start a Postgres service.
#[instrument(skip_all)]
pub async fn start_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    ctx.docker().start_container_by_name(&item.app_name).await?;
    oxploy_infra::db::services::infra::update_postgres_status(
        &state.db,
        &id,
        ApplicationStatus::Done,
    )
    .await?;

    Ok(Json(serde_json::json!({"status": "ok", "message": "Postgres started"})))
}

/// Request body for saving environment variables.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env: Option<String>,
}

/// Save environment variables for a Postgres service.
#[instrument(skip_all)]
pub async fn save_environment_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    oxploy_infra::db::services::infra::update_postgres_env(&state.db, &id, body.env).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Environment variables saved"})))
}

/// Request body for saving connection / external port settings.
#[derive(Debug, Deserialize)]
pub struct SaveConnectionRequest {
    pub external_port: Option<i32>,
}

/// Save connection details for a Postgres service.
#[instrument(skip_all)]
pub async fn save_connection_postgres(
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
    oxploy_infra::db::services::infra::update_postgres_external_port(
        &state.db,
        &id,
        body.external_port,
    )
    .await?;
    if body.external_port.is_some() {
        let _ = deploy_postgres_impl(&state, crate::routers::actor_of(&auth), &id).await?;
    }
    Ok(Json(serde_json::json!({"status": "ok", "message": "Connection settings saved"})))
}

/// Request body for changing the application status.
#[derive(Debug, Deserialize)]
pub struct ChangeStatusRequest {
    pub application_status: String,
}

/// Change status of a Postgres service.
#[instrument(skip_all)]
pub async fn change_status_postgres(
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
    oxploy_infra::db::services::infra::update_postgres_status(&state.db, &id, status).await?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Status updated"})))
}

/// Get stats for a Postgres service.
///
/// Returns a single snapshot of container resource usage (CPU, memory, network I/O).
#[instrument(skip_all)]
pub async fn stats_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let item = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

    use futures::StreamExt;
    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    let mut stream = ctx.docker().stats(&item.app_name);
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
// Missing lifecycle operations
// ---------------------------------------------------------------------------

/// Deploy postgres with log streaming (creates deployment record + actually
/// deploys in the background, wiring-fixes task 8).
#[instrument(skip_all)]
pub async fn deploy_with_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    deploy_postgres(auth, State(state), Path(id)).await
}

/// Change the database password.
#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub new_password: String,
}

/// Build the `ALTER USER` statement that changes a database superuser's
/// password (J-19, run 6).
///
/// Targets the container's actual configured user (never a hardcoded
/// `postgres`) and SQL-escapes both values: the role is a `"`-quoted
/// identifier with `""` doubling, the password a `'`-quoted literal with `''`
/// doubling. Pure so the escaping stays unit-testable without a container.
fn build_alter_password_sql(database_user: &str, new_password: &str) -> String {
    let quoted_role = format!("\"{}\"", database_user.replace('"', "\"\""));
    format!("ALTER USER {quoted_role} WITH PASSWORD '{}';", super::sql_quote(new_password))
}

#[instrument(skip_all)]
pub async fn change_password(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let existing = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

    // Execute ALTER USER against the running container, targeting the
    // container's actual configured superuser (J-19 — was hardcoded
    // `postgres`). The SQL is single-quote shell escaped (a `"` in the
    // password must not break the quoted shell string) and `-U` is quoted
    // because the user name is client-controlled. `-d postgres` pins the
    // always-present maintenance database — without it psql would try to
    // connect to a database named after the user (live-verified failure).
    let container = &existing.app_name;
    let sql = build_alter_password_sql(&existing.database_user, &body.new_password);
    let alter_cmd = format!(
        "psql -U {} -d postgres -c {}",
        super::sh_quote(&existing.database_user),
        super::sh_quote(&sql)
    );
    let ctx = ServerContext::resolve(&state.db, existing.server_id.as_deref()).await?;
    let result = ctx.docker().exec_in_container(container, "sh", &alter_cmd).await;

    match result {
        Ok(exec_result) if exec_result.exit_code == 0 => {
            tracing::info!(
                container,
                database_user = %existing.database_user,
                "postgres password changed in running container"
            );
        }
        // J-19: a failed ALTER is surfaced as an honest failure — the stored
        // (encrypted) password is NOT updated, so the row keeps describing
        // the credentials the container actually has.
        Ok(exec_result) => {
            tracing::warn!(
                container,
                database_user = %existing.database_user,
                exit_code = exec_result.exit_code,
                stderr = %exec_result.stderr,
                "ALTER USER failed"
            );
            return Err(ApiError::Upstream(format!(
                "ALTER USER failed in container '{container}' (exit code {}): {}",
                exec_result.exit_code,
                exec_result.stderr.trim()
            )));
        }
        Err(e) => {
            tracing::warn!(
                container,
                database_user = %existing.database_user,
                error = %e,
                "could not exec into container to change password"
            );
            return Err(ApiError::Upstream(format!(
                "could not exec into container '{container}' to change the password: {e}"
            )));
        }
    }

    // Update the stored password so rebuild uses it
    let enc_pw = crypto::encrypt_value(state.encryption_key.as_deref(), &body.new_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let mut active: oxploy_infra::db::entities::postgres::ActiveModel = existing.into();
    active.database_password = Set(enc_pw);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update password: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Rebuild the database container (remove and redeploy).
#[instrument(skip_all)]
pub async fn rebuild(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    let ctx = ServerContext::resolve(&state.db, db_entry.server_id.as_deref()).await?;
    let _ = ctx.docker().stop_container(&db_entry.app_name, Some(5)).await;
    let _ = ctx.docker().remove_container(&db_entry.app_name, true).await;
    deploy_postgres(auth, State(state), Path(id)).await
}

/// Reload the database (restart the container).
#[instrument(skip_all)]
pub async fn reload(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let db_entry = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    let ctx = ServerContext::resolve(&state.db, db_entry.server_id.as_deref()).await?;
    ctx.docker()
        .stop_container(&db_entry.app_name, Some(10))
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to stop database: {e}")))?;
    ctx.docker()
        .start_container_by_name(&db_entry.app_name)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to start database: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Read database container logs.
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
    let db_entry = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    let ctx = ServerContext::resolve(&state.db, db_entry.server_id.as_deref()).await?;
    let log_stream =
        ctx.docker().container_logs_once(&db_entry.app_name, params.tail, params.since);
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

/// Move the database to a different environment.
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
    let existing = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;
    let mut active: oxploy_infra::db::entities::postgres::ActiveModel = existing.into();
    active.environment_id = Set(body.target_environment_id);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to move database: {e}")))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Search postgres databases.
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
    let all = oxploy_infra::db::services::infra::find_all_postgres(&state.db).await?;
    let filtered: Vec<_> = if let Some(ref q) = params.q {
        all.into_iter().filter(|d| d.name.contains(q) || d.app_name.contains(q)).collect()
    } else {
        all
    };
    let items: Vec<PostgresResponse> = filtered.into_iter().map(PostgresResponse::from).collect();
    let total = items.len();
    Ok(Json(serde_json::json!({"items": items, "total": total})))
}

// ---------------------------------------------------------------------------
// Update mutation (databases-backups task 7; upstream postgres.ts:395)
// ---------------------------------------------------------------------------

/// Request body for updating a Postgres service.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdatePostgresRequest {
    /// Database name.
    pub database_name: Option<String>,
    /// Database login user.
    pub database_user: Option<String>,
    /// Docker image to run.
    pub docker_image: Option<String>,
    /// Free-form description.
    pub description: Option<String>,
    /// Container entrypoint override (parsed with shell-word rules).
    pub command: Option<String>,
    /// Extra container args (shell-word string or JSON array of strings).
    pub args: Option<serde_json::Value>,
    /// Soft memory reservation (Docker format, e.g. "256m").
    pub memory_reservation: Option<String>,
    /// Hard memory limit (Docker format, e.g. "512m").
    pub memory_limit: Option<String>,
    /// Soft CPU reservation (e.g. "0.25").
    pub cpu_reservation: Option<String>,
    /// Hard CPU limit (e.g. "0.50").
    pub cpu_limit: Option<String>,
    /// Target server ID.
    pub server_id: Option<String>,
    /// Target managed Docker network ID (set to null or empty string to reset to default).
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub network_id: Option<Option<String>>,
    /// Redeploy after persisting the changes.
    #[serde(default)]
    pub redeploy: bool,
}

/// Update a Postgres service (image, database, resources) and optionally
/// redeploy so the changes take effect.
#[instrument(skip_all)]
pub async fn update_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePostgresRequest>,
) -> Result<Json<PostgresResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    let existing = oxploy_infra::db::services::infra::find_postgres_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))?;

    let requested_network_id = match body.network_id.as_ref() {
        Some(opt) => opt.as_deref(),
        None => existing.network_id.as_deref(),
    };
    let (resolved_server_id, resolved_network_id) =
        super::network::resolve_and_validate_target_network(
            &state.db,
            body.server_id.as_deref(),
            existing.server_id.as_deref(),
            requested_network_id,
        )
        .await?;

    let existing_server_id = existing.server_id.clone();
    let mut active: oxploy_infra::db::entities::postgres::ActiveModel = existing.into();
    if body.server_id.is_some() || resolved_server_id != existing_server_id {
        active.server_id = sea_orm::Set(resolved_server_id);
    }
    if body.network_id.is_some() {
        active.network_id = sea_orm::Set(resolved_network_id);
    }
    if let Some(v) = body.database_name {
        active.database_name = sea_orm::Set(v);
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
        active.command = sea_orm::Set(super::validate_command("command", v)?);
    }
    if let Some(v) = body.args {
        active.args = sea_orm::Set(super::validate_args("args", v)?);
    }
    if let Some(v) = body.memory_reservation {
        active.memory_reservation =
            sea_orm::Set(super::validate_memory_limit("memory_reservation", v)?);
    }
    if let Some(v) = body.memory_limit {
        active.memory_limit = sea_orm::Set(super::validate_memory_limit("memory_limit", v)?);
    }
    if let Some(v) = body.cpu_reservation {
        active.cpu_reservation = sea_orm::Set(super::validate_cpu_limit("cpu_reservation", v)?);
    }
    if let Some(v) = body.cpu_limit {
        active.cpu_limit = sea_orm::Set(super::validate_cpu_limit("cpu_limit", v)?);
    }
    let updated = sea_orm::ActiveModelTrait::update(active, &state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update postgres: {e}")))?;
    if body.redeploy {
        let _ = deploy_postgres_impl(&state, crate::routers::actor_of(&auth), &id).await?;
    }
    Ok(Json(PostgresResponse::from(updated)))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------- PostgresResponse ----------

    #[test]
    fn postgres_response_serialize() {
        let resp = PostgresResponse {
            id: "pg-01".into(),
            name: "my-postgres".into(),
            app_name: "my-postgres-app".into(),
            database_name: "appdb".into(),
            database_user: "admin".into(),
            description: Some("Production database".into()),
            docker_image: "postgres:16-alpine".into(),
            application_status: "done".into(),
            environment_id: "env-01".into(),
            server_id: Some("srv-01".into()),
            network_id: None,
            command: None,
            args: None,
            cpu_limit: None,
            cpu_reservation: None,
            memory_limit: None,
            memory_reservation: None,
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let val = serde_json::to_value(&resp).unwrap();
        assert_eq!(val["id"], "pg-01");
        assert_eq!(val["name"], "my-postgres");
        assert_eq!(val["app_name"], "my-postgres-app");
        assert_eq!(val["database_name"], "appdb");
        assert_eq!(val["database_user"], "admin");
        assert_eq!(val["description"], "Production database");
        assert_eq!(val["docker_image"], "postgres:16-alpine");
        assert_eq!(val["application_status"], "done");
        assert_eq!(val["environment_id"], "env-01");
        assert_eq!(val["server_id"], "srv-01");
        assert_eq!(val["created_at"], "2025-01-01T00:00:00Z");
    }

    #[test]
    fn postgres_response_serialize_none_fields() {
        let resp = PostgresResponse {
            id: "pg-02".into(),
            name: "pg".into(),
            app_name: "pg-app".into(),
            database_name: "db".into(),
            database_user: "user".into(),
            description: None,
            docker_image: "postgres:16-alpine".into(),
            application_status: "idle".into(),
            environment_id: "env-02".into(),
            server_id: None,
            network_id: None,
            command: None,
            args: None,
            cpu_limit: None,
            cpu_reservation: None,
            memory_limit: None,
            memory_reservation: None,
            created_at: "2025-06-01T00:00:00Z".into(),
        };
        let val = serde_json::to_value(&resp).unwrap();
        assert!(val["description"].is_null());
        assert!(val["server_id"].is_null());
    }

    // ---------- J-19: change_password ALTER SQL (user resolution + escaping) ----------

    #[test]
    fn alter_password_sql_targets_the_configured_database_user() {
        let sql = build_alter_password_sql("a2user", "F2c2NewPass123!");
        assert!(
            sql.starts_with(r#"ALTER USER "a2user" WITH PASSWORD '"#),
            "must ALTER the container's real configured user, got: {sql}"
        );
        assert!(!sql.contains(r#""postgres""#));
        assert!(sql.ends_with("';"));
    }

    #[test]
    fn alter_password_sql_escapes_adversarial_password_and_role() {
        // Password metachars must stay inside the SQL string literal.
        let sql = build_alter_password_sql("a2user", "p'w\"; touch /tmp/x; #");
        assert!(sql.contains(r#"WITH PASSWORD 'p''w"; touch /tmp/x; #';"#), "got: {sql}");
        // Embedded double quotes in the role must be `""`-doubled.
        let sql2 = build_alter_password_sql("us\"er", "pw");
        assert!(sql2.contains(r#"ALTER USER "us""er" WITH PASSWORD 'pw';"#), "got: {sql2}");
    }

    // ---------- CreatePostgresRequest ----------

    #[test]
    fn create_postgres_request_deserialize_valid() {
        let json = r#"{
            "name": "my-postgres",
            "app_name": "my-postgres-app",
            "database_name": "appdb",
            "database_user": "admin",
            "database_password": "secret123",
            "description": "A database",
            "docker_image": "postgres:16-alpine",
            "environment_id": "env-01"
        }"#;
        let req: CreatePostgresRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "my-postgres");
        assert_eq!(req.app_name, "my-postgres-app");
        assert_eq!(req.database_name, "appdb");
        assert_eq!(req.database_user, "admin");
        assert_eq!(req.database_password, "secret123");
        assert_eq!(req.description, Some("A database".into()));
        assert_eq!(req.docker_image, Some("postgres:16-alpine".into()));
        assert_eq!(req.environment_id, "env-01");
    }

    #[test]
    fn create_postgres_request_deserialize_minimal() {
        let json = r#"{
            "name": "pg",
            "app_name": "pg-app",
            "database_name": "db",
            "database_user": "u",
            "database_password": "pw",
            "environment_id": "env-01"
        }"#;
        let req: CreatePostgresRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.description, None);
        assert_eq!(req.docker_image, None);
    }

    #[test]
    fn create_postgres_request_validate_passes() {
        let req = CreatePostgresRequest {
            name: "my-postgres".into(),
            app_name: "my-postgres-app".into(),
            database_name: "appdb".into(),
            database_user: "admin".into(),
            database_password: "secret123".into(),
            description: Some("A database".into()),
            docker_image: Some("postgres:16-alpine".into()),
            environment_id: "env-01".into(),
            server_id: None,
            network_id: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_postgres_request_validate_empty_name_fails() {
        let req = CreatePostgresRequest {
            name: String::new(),
            app_name: "app".into(),
            database_name: "db".into(),
            database_user: "u".into(),
            database_password: "pw".into(),
            description: None,
            docker_image: None,
            environment_id: "env".into(),
            server_id: None,
            network_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_postgres_request_validate_name_too_long_fails() {
        let req = CreatePostgresRequest {
            name: "a".repeat(256),
            app_name: "app".into(),
            database_name: "db".into(),
            database_user: "u".into(),
            database_password: "pw".into(),
            description: None,
            docker_image: None,
            environment_id: "env".into(),
            server_id: None,
            network_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_postgres_request_validate_empty_env_id_fails() {
        let req = CreatePostgresRequest {
            name: "pg".into(),
            app_name: "app".into(),
            database_name: "db".into(),
            database_user: "u".into(),
            database_password: "pw".into(),
            description: None,
            docker_image: None,
            environment_id: String::new(),
            server_id: None,
            network_id: None,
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
        let json = r#"{"external_port": 5432}"#;
        let req: SaveConnectionRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.external_port, Some(5432));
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
    fn read_logs_params_since_and_search() {
        let req: ReadLogsParams =
            serde_json::from_str(r#"{"since": 1690000000, "search": "FATAL"}"#).unwrap();
        assert_eq!(req.since, Some(1690000000));
        assert_eq!(req.search.as_deref(), Some("FATAL"));
        let req: ReadLogsParams = serde_json::from_str(r#"{}"#).unwrap();
        assert_eq!(req.since, None);
        assert_eq!(req.search, None);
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
        let json = r#"{"q": "postgres"}"#;
        let req: SearchParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, Some("postgres".into()));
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
