//! Resource clone and cross-server move endpoints (P05.S09: APP-005, APP-006, DBS-024).
//!
//! Covers applications, compose stacks, and the managed database engines: the six that
//! have a table of their own (PostgreSQL, MySQL, MariaDB, MongoDB, Redis, LibSQL) and the eight
//! whose rows are in `engine_database` (P07.S08, P07.S11): KeyDB, Dragonfly, ClickHouse, SQLite,
//! Valkey, PostGIS, TimescaleDB and RustFS.
//!
//! - **Clone** copies config, environment, mounts (with non-colliding volume
//!   names), middleware/patches, and optionally volume data (`copy_volume_data`);
//!   domains are cleared to avoid host conflicts. Without volume copy, cloning
//!   completes synchronously (`201 Created`); with volume copy it enqueues a
//!   durable `resource_transfer` job (`202 Accepted`).
//! - **Move** enqueues a resumable `resource_transfer` job (`202 Accepted`) that
//!   stops the source, streams volumes via `tar` over SSH with SHA-256 tree
//!   checksums, starts and verifies the target, atomically switches the DB
//!   pointer, and only then removes the source. Any failure or cancellation
//!   before verification leaves the source intact and restarts it.

#![allow(missing_docs)]

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::transfer::{
    CopiedVolumeRecord, TransferOperation, TransferPhase, TransferResourceKind, TransferStatus,
    canonical_server_id, derive_clone_app_name, derive_clone_display_name,
    derive_cloned_volume_name, validate_move_servers,
};
use oxploy_infra::databases::{Engine, TransferableStore, find_engine_database_of_kind};
use oxploy_infra::db::entities::enums::{
    ApplicationStatus, JobKind, MountType, ServerStatus, ServerTypeEnum, ServiceType,
};
use oxploy_infra::db::entities::{
    application, application_server, compose, engine_database, job, libsql, mariadb, mongo, mount,
    mysql, patch, port, postgres, redirect, redis, resource_transfer, security, server,
};
use oxploy_infra::db::services::core::{
    find_application_by_id, find_compose_by_id, find_environment_by_id, generate_id,
};
use oxploy_infra::db::services::infra::{
    find_active_resource_transfer_for, find_libsql_by_id, find_mariadb_by_id, find_mongo_by_id,
    find_mysql_by_id, find_postgres_by_id, find_redis_by_id, find_resource_transfer_by_id,
};
use oxploy_infra::server::ServerContext;
use oxploy_jobs::job::ResourceTransferJob;
use oxploy_jobs::queue::{NewJob, enqueue_in};
use sea_orm::sea_query::Expr;
use sea_orm::sea_query::extension::postgres::PgExpr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseTransaction, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;

const fn default_true() -> bool {
    true
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

const fn resource_type_of(kind: TransferResourceKind) -> ResourceType {
    match kind {
        TransferResourceKind::Application => ResourceType::Application,
        TransferResourceKind::Compose => ResourceType::Compose,
        TransferResourceKind::Redis
        | TransferResourceKind::Keydb
        | TransferResourceKind::Dragonfly
        | TransferResourceKind::Valkey => ResourceType::Redis,
        TransferResourceKind::Postgres
        | TransferResourceKind::Mysql
        | TransferResourceKind::Mariadb
        | TransferResourceKind::Mongo
        | TransferResourceKind::Libsql
        | TransferResourceKind::Clickhouse
        | TransferResourceKind::Sqlite
        | TransferResourceKind::Postgis
        | TransferResourceKind::Timescaledb
        | TransferResourceKind::Rustfs => ResourceType::Database,
    }
}

const fn to_service_type(kind: TransferResourceKind) -> ServiceType {
    match kind {
        TransferResourceKind::Application => ServiceType::Application,
        TransferResourceKind::Compose => ServiceType::Compose,
        TransferResourceKind::Postgres => ServiceType::Postgres,
        TransferResourceKind::Mysql => ServiceType::Mysql,
        TransferResourceKind::Mariadb => ServiceType::Mariadb,
        TransferResourceKind::Mongo => ServiceType::Mongo,
        TransferResourceKind::Redis => ServiceType::Redis,
        TransferResourceKind::Libsql => ServiceType::Libsql,
        // The row names its engine, so one service type serves the eight.
        TransferResourceKind::Keydb
        | TransferResourceKind::Dragonfly
        | TransferResourceKind::Clickhouse
        | TransferResourceKind::Sqlite
        | TransferResourceKind::Valkey
        | TransferResourceKind::Postgis
        | TransferResourceKind::Timescaledb
        | TransferResourceKind::Rustfs => ServiceType::EngineDatabase,
    }
}

// ---------------------------------------------------------------------------
// Request / response types
// ---------------------------------------------------------------------------

/// Request body for per-resource `POST /{resource}/{id}/clone`.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CloneResourceRequest {
    /// Display name for the cloned resource (defaults to `"{source} (copy)"`).
    pub name: Option<String>,
    /// Explicit unique `app_name` for the clone (otherwise derived automatically).
    pub app_name: Option<String>,
    /// Target environment ID (defaults to the source resource's environment).
    pub target_environment_id: Option<String>,
    /// Target server ID (`None` keeps source server; `"local"` / `""` selects the local host).
    pub target_server_id: Option<String>,
    /// Optional managed Docker network ID on the target server.
    pub target_network_id: Option<String>,
    /// When `true`, also stream volume data from source to target in a background job.
    #[serde(default)]
    pub copy_volume_data: bool,
}

/// Request body for generic `POST /transfers/clone`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct GenericCloneRequest {
    pub resource_type: String,
    pub resource_id: String,
    pub name: Option<String>,
    pub app_name: Option<String>,
    pub target_environment_id: Option<String>,
    pub target_server_id: Option<String>,
    pub target_network_id: Option<String>,
    #[serde(default)]
    pub copy_volume_data: bool,
}

/// Request body for per-resource `POST /{resource}/{id}/move-server`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct MoveServerRequest {
    /// Target server ID (`None`, `""`, or `"local"` targets the local Oxploy host).
    pub target_server_id: Option<String>,
    /// Copy Docker volumes and bind mounts via `tar` over SSH (default `true`).
    #[serde(default = "default_true")]
    pub copy_volume_data: bool,
    /// Delete named Docker volumes on the source server after verification (default `true`).
    #[serde(default = "default_true")]
    pub remove_source_data: bool,
}

/// Request body for generic `POST /transfers/move`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct GenericMoveRequest {
    pub resource_type: String,
    pub resource_id: String,
    pub target_server_id: Option<String>,
    #[serde(default = "default_true")]
    pub copy_volume_data: bool,
    #[serde(default = "default_true")]
    pub remove_source_data: bool,
}

/// Request body for `POST /compose/{id}/move-stateless` (CMP-023).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct MoveStatelessRequest {
    /// Target server ID (`None`, `""`, or `"local"` targets the local Oxploy host).
    pub target_server_id: Option<String>,
}

/// Response returned by clone endpoints.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CloneResourceResponse {
    pub resource_type: String,
    pub source_id: String,
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub domains_cleared: bool,
    pub mounts_copied: usize,
    pub copy_volume_data: bool,
    pub status: String,
    pub transfer_id: Option<String>,
    pub job_id: Option<String>,
}

/// API representation of a `resource_transfer` row.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TransferResponse {
    pub id: String,
    pub operation: String,
    pub resource_type: String,
    pub source_id: String,
    pub source_app_name: String,
    pub source_server_id: Option<String>,
    pub target_server_id: Option<String>,
    pub target_id: Option<String>,
    pub target_app_name: Option<String>,
    pub copy_volume_data: bool,
    pub remove_source_data: bool,
    pub status: String,
    pub phase: String,
    pub source_intact: bool,
    pub resumable: bool,
    pub copied_volumes: Vec<CopiedVolumeRecord>,
    pub log_path: Option<String>,
    pub error: Option<String>,
    pub job_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl TransferResponse {
    fn from_model(m: resource_transfer::Model, job_id: Option<String>) -> Self {
        let phase = TransferPhase::parse(&m.phase).unwrap_or(TransferPhase::Pending);
        let status = TransferStatus::parse(&m.status).unwrap_or(TransferStatus::Queued);
        let copied_volumes = m
            .copied_volumes
            .as_ref()
            .and_then(|v| serde_json::from_value::<Vec<CopiedVolumeRecord>>(v.clone()).ok())
            .unwrap_or_default();
        Self {
            id: m.transfer_id,
            operation: m.operation,
            resource_type: m.resource_type,
            source_id: m.source_id,
            source_app_name: m.source_app_name,
            source_server_id: m.source_server_id,
            target_server_id: m.target_server_id,
            target_id: m.target_id,
            target_app_name: m.target_app_name,
            copy_volume_data: m.copy_volumes,
            remove_source_data: m.remove_source_data,
            status: m.status,
            phase: m.phase,
            source_intact: phase.is_before_verify(),
            resumable: status.is_resumable(),
            copied_volumes,
            log_path: m.log_path,
            error: m.error,
            job_id,
            created_at: m.created_at.to_string(),
            updated_at: m.updated_at.to_string(),
        }
    }
}

/// Query parameters for `GET /transfers`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListTransfersQuery {
    pub resource_type: Option<String>,
    pub resource_id: Option<String>,
    pub operation: Option<String>,
    pub status: Option<String>,
    pub page: Option<usize>,
    pub per_page: Option<usize>,
}

/// Response for `GET /transfers/{id}/logs`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TransferLogsResponse {
    pub transfer_id: String,
    pub logs: String,
}

// ---------------------------------------------------------------------------
// Per-resource Clone routes
// ---------------------------------------------------------------------------

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/clone",
    operation_id = "transfer_clone_application",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(
        &auth,
        &state,
        TransferResourceKind::Application,
        &id,
        body.map_or_default(|Json(b)| b),
    )
    .await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/clone",
    operation_id = "transfer_clone_compose",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(
        &auth,
        &state,
        TransferResourceKind::Compose,
        &id,
        body.map_or_default(|Json(b)| b),
    )
    .await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/clone",
    operation_id = "transfer_clone_postgres",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_postgres(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(
        &auth,
        &state,
        TransferResourceKind::Postgres,
        &id,
        body.map_or_default(|Json(b)| b),
    )
    .await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mysql/{id}/clone",
    operation_id = "transfer_clone_mysql",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_mysql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(
        &auth,
        &state,
        TransferResourceKind::Mysql,
        &id,
        body.map_or_default(|Json(b)| b),
    )
    .await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mariadb/{id}/clone",
    operation_id = "transfer_clone_mariadb",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_mariadb(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(
        &auth,
        &state,
        TransferResourceKind::Mariadb,
        &id,
        body.map_or_default(|Json(b)| b),
    )
    .await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mongo/{id}/clone",
    operation_id = "transfer_clone_mongo",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_mongo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(
        &auth,
        &state,
        TransferResourceKind::Mongo,
        &id,
        body.map_or_default(|Json(b)| b),
    )
    .await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/redis/{id}/clone",
    operation_id = "transfer_clone_redis",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_redis(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(
        &auth,
        &state,
        TransferResourceKind::Redis,
        &id,
        body.map_or_default(|Json(b)| b),
    )
    .await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/libsql/{id}/clone",
    operation_id = "transfer_clone_libsql",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_libsql(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(
        &auth,
        &state,
        TransferResourceKind::Libsql,
        &id,
        body.map_or_default(|Json(b)| b),
    )
    .await
}

/// `POST /{engine}/{id}/clone` for an engine whose rows are in `engine_database` (P07.S08,
/// P07.S11).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/keydb/{id}/clone",
    operation_id = "transfer_clone_engine_database",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = CloneResourceRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_engine_database<S: TransferableStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<CloneResourceRequest>>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    clone_resource_impl(&auth, &state, S::KIND, &id, body.map_or_default(|Json(b)| b)).await
}

/// `POST /{engine}/{id}/move-server` for an engine whose rows are in `engine_database` (P07.S08,
/// P07.S11).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/keydb/{id}/move-server",
    operation_id = "transfer_move_engine_database_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_engine_database_server<S: TransferableStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, S::KIND, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/transfers/clone",
    operation_id = "transfer_clone_resource",
    tag = "transfer",
    request_body = GenericCloneRequest,
    responses((status = OK, body = CloneResourceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clone_resource(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GenericCloneRequest>,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    let kind = parse_resource_kind(&body.resource_type)?;
    clone_resource_impl(
        &auth,
        &state,
        kind,
        &body.resource_id,
        CloneResourceRequest {
            name: body.name,
            app_name: body.app_name,
            target_environment_id: body.target_environment_id,
            target_server_id: body.target_server_id,
            target_network_id: body.target_network_id,
            copy_volume_data: body.copy_volume_data,
        },
    )
    .await
}

// ---------------------------------------------------------------------------
// Per-resource Move-Server routes
// ---------------------------------------------------------------------------

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/move-server",
    operation_id = "transfer_move_application_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_application_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, TransferResourceKind::Application, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/move-server",
    operation_id = "transfer_move_compose_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_compose_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, TransferResourceKind::Compose, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/move-server",
    operation_id = "transfer_move_postgres_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_postgres_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, TransferResourceKind::Postgres, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mysql/{id}/move-server",
    operation_id = "transfer_move_mysql_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_mysql_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, TransferResourceKind::Mysql, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mariadb/{id}/move-server",
    operation_id = "transfer_move_mariadb_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_mariadb_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, TransferResourceKind::Mariadb, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mongo/{id}/move-server",
    operation_id = "transfer_move_mongo_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_mongo_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, TransferResourceKind::Mongo, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/redis/{id}/move-server",
    operation_id = "transfer_move_redis_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_redis_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, TransferResourceKind::Redis, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/libsql/{id}/move-server",
    operation_id = "transfer_move_libsql_server",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveServerRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_libsql_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveServerRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    move_resource_impl(&auth, &state, TransferResourceKind::Libsql, &id, body).await
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/transfers/move",
    operation_id = "transfer_move_resource",
    tag = "transfer",
    request_body = GenericMoveRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_resource(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GenericMoveRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    let kind = parse_resource_kind(&body.resource_type)?;
    move_resource_impl(
        &auth,
        &state,
        kind,
        &body.resource_id,
        MoveServerRequest {
            target_server_id: body.target_server_id,
            copy_volume_data: body.copy_volume_data,
            remove_source_data: body.remove_source_data,
        },
    )
    .await
}

// ---------------------------------------------------------------------------
// Transfer inspection, logs, resume, and cancel routes
// ---------------------------------------------------------------------------

/// `GET /transfers` — paginated list of resource transfers, newest first.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/transfers",
    operation_id = "transfer_list_transfers",
    tag = "transfer",
    params(ListTransfersQuery),
    responses((status = OK, body = PaginatedResponse<TransferResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_transfers(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListTransfersQuery>,
) -> Result<Json<PaginatedResponse<TransferResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let params = PaginationParams {
        page: query.page.unwrap_or(1).clamp(1, crate::pagination::MAX_PAGE),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };

    let mut select = resource_transfer::Entity::find();
    if let Some(ref rt) = query.resource_type {
        let parsed = parse_resource_kind(rt)?;
        select = select.filter(resource_transfer::Column::ResourceType.eq(parsed.as_str()));
    }
    if let Some(ref rid) = query.resource_id {
        select = select.filter(resource_transfer::Column::SourceId.eq(rid.as_str()));
    }
    if let Some(ref op) = query.operation {
        let parsed = TransferOperation::parse(op)
            .map_err(|e| super::field_validation_error("operation", e.to_string()))?;
        select = select.filter(resource_transfer::Column::Operation.eq(parsed.as_str()));
    }
    if let Some(ref st) = query.status {
        let parsed = TransferStatus::parse(st)
            .map_err(|e| super::field_validation_error("status", e.to_string()))?;
        select = select.filter(resource_transfer::Column::Status.eq(parsed.as_str()));
    }

    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    if !visible.unrestricted() {
        let mine: Vec<TransferResponse> = select
            .order_by_desc(resource_transfer::Column::CreatedAt)
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|row| visible.service(&row.source_id))
            .map(|row| TransferResponse::from_model(row, None))
            .collect();
        let total = mine.len();
        return Ok(Json(PaginatedResponse::from_slice(mine, &params, total)));
    }

    let total = select.clone().count(&state.db).await?;
    let page_u64 = u64::try_from(params.page).unwrap_or(1);
    let per_page_u64 = u64::try_from(params.per_page).unwrap_or(50);
    let rows = select
        .order_by_desc(resource_transfer::Column::CreatedAt)
        .offset(page_u64.saturating_sub(1) * per_page_u64)
        .limit(per_page_u64)
        .all(&state.db)
        .await?;

    let items = rows.into_iter().map(|r| TransferResponse::from_model(r, None)).collect();
    let total_usize = usize::try_from(total).unwrap_or(usize::MAX);
    Ok(Json(PaginatedResponse::new(items, &params, total_usize)))
}

/// `GET /transfers/{id}` — inspect a transfer's phase, checkpoints, and status.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/transfers/{id}",
    operation_id = "transfer_get_transfer",
    tag = "transfer",
    params(("id" = String, Path)),
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_transfer(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TransferResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let row = transfer_for(&auth, &state.db, &id, Action::Read).await?;
    let latest_job = find_latest_transfer_job_id(&state.db, &id).await?;
    Ok(Json(TransferResponse::from_model(row, latest_job)))
}

/// `GET /transfers/{id}/logs` — read the transfer log output.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/transfers/{id}/logs",
    operation_id = "transfer_read_transfer_logs",
    tag = "transfer",
    params(("id" = String, Path)),
    responses((status = OK, body = TransferLogsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_transfer_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TransferLogsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let row = transfer_for(&auth, &state.db, &id, Action::Read).await?;
    let logs = match row.log_path {
        Some(ref path) if !path.is_empty() => match tokio::fs::read_to_string(path).await {
            Ok(content) => content,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                return Err(ApiError::Internal(format!("failed to read transfer log: {e}")));
            }
        },
        _ => String::new(),
    };
    Ok(Json(TransferLogsResponse { transfer_id: id, logs }))
}

/// `POST /transfers/{id}/resume` — resume a failed, cancelled, or interrupted transfer.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/transfers/{id}/resume",
    operation_id = "transfer_resume_transfer",
    tag = "transfer",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn resume_transfer(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    let row = transfer_for(&auth, &state.db, &id, Action::Execute).await?;
    let kind = parse_resource_kind(&row.resource_type)?;
    let res_type = resource_type_of(kind);
    auth.require_permission(Action::Update, res_type)?;
    auth.require_permission(Action::Execute, res_type)?;

    let status = TransferStatus::parse(&row.status)
        .map_err(|e| ApiError::Internal(format!("corrupt transfer status: {e}")))?;
    if !status.is_resumable() {
        return Err(ApiError::Conflict(format!(
            "transfer {id} is '{}' and cannot be resumed",
            row.status
        )));
    }

    if let Some(active) =
        find_active_resource_transfer_for(&state.db, &row.resource_type, &row.source_id).await?
    {
        return Err(ApiError::Conflict(format!(
            "another transfer ({}) is already active for {} {}",
            active.transfer_id, row.resource_type, row.source_id
        )));
    }

    let payload = ResourceTransferJob {
        transfer_id: row.transfer_id.clone(),
        operation: row.operation.clone(),
        resource_type: row.resource_type.clone(),
        app_name: row.source_app_name.clone(),
        data_dir: state.config.data_dir.clone(),
    };

    let tx = state.db.begin().await?;
    let mut active: resource_transfer::ActiveModel = row.into();
    active.status = Set(TransferStatus::Queued.as_str().to_owned());
    active.error = Set(None);
    active.updated_at = Set(OffsetDateTime::now_utc());
    let updated = active.update(&tx).await?;

    let new_job = NewJob::new(
        JobKind::ResourceTransfer,
        &payload,
        updated.target_server_id.as_deref(),
        super::actor_of(&auth),
    )
    .map_err(ApiError::from)?;
    let queued = enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
    tx.commit().await?;

    Ok((StatusCode::ACCEPTED, Json(TransferResponse::from_model(updated, Some(queued.id)))))
}

/// `POST /transfers/{id}/cancel` — cancel an active transfer through the job queue.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/transfers/{id}/cancel",
    operation_id = "transfer_cancel_transfer",
    tag = "transfer",
    params(("id" = String, Path)),
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn cancel_transfer(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TransferResponse>, ApiError> {
    let row = transfer_for(&auth, &state.db, &id, Action::Execute).await?;
    let kind = parse_resource_kind(&row.resource_type)?;
    auth.require_permission(Action::Execute, resource_type_of(kind))?;

    let status = TransferStatus::parse(&row.status)
        .map_err(|e| ApiError::Internal(format!("corrupt transfer status: {e}")))?;
    if !status.is_active() {
        return Err(ApiError::Conflict(format!(
            "transfer {id} is '{}' and is not active",
            row.status
        )));
    }

    let Some(job_id) = find_latest_transfer_job_id(&state.db, &id).await? else {
        let mut active: resource_transfer::ActiveModel = row.into();
        active.status = Set(TransferStatus::Cancelled.as_str().to_owned());
        active.error = Set(Some("cancelled before execution".to_owned()));
        active.updated_at = Set(OffsetDateTime::now_utc());
        let updated = active.update(&state.db).await?;
        return Ok(Json(TransferResponse::from_model(updated, None)));
    };

    let outcome = oxploy_jobs::tasks::cancel(&state.db, &job_id).await?;
    if matches!(outcome, Some(oxploy_jobs::tasks::CancelOutcome::Cancelled { .. })) {
        let mut active: resource_transfer::ActiveModel = row.into();
        active.status = Set(TransferStatus::Cancelled.as_str().to_owned());
        active.error = Set(Some("cancelled while queued".to_owned()));
        active.updated_at = Set(OffsetDateTime::now_utc());
        let updated = active.update(&state.db).await?;
        return Ok(Json(TransferResponse::from_model(updated, Some(job_id))));
    }

    let fresh = find_resource_transfer_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("transfer {id} not found")))?;
    Ok(Json(TransferResponse::from_model(fresh, Some(job_id))))
}

// ---------------------------------------------------------------------------
// Clone implementation (all 8 resource kinds)
// ---------------------------------------------------------------------------

struct ClonedMeta {
    source_id: String,
    source_app_name: String,
    source_server_id: Option<String>,
    new_id: String,
    new_name: String,
    new_app_name: String,
    environment_id: String,
    target_server_id: Option<String>,
    mounts_copied: usize,
    original_replicas: i32,
}

async fn require_target_server(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    server_id: &str,
) -> Result<(), ApiError> {
    match canonical_server_id(Some(server_id)) {
        Some(server_id) => super::ownership::server(auth, db, &server_id).await.map(drop),
        None => Ok(()),
    }
}

async fn transfer_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<resource_transfer::Model, ApiError> {
    let missing = || ApiError::NotFound(format!("transfer {id} not found"));
    let row = find_resource_transfer_by_id(db, id).await?.ok_or_else(missing)?;
    super::ownership::any_service(auth, db, &row.source_id, action).await.map_err(|error| {
        match error {
            ApiError::NotFound(_) => missing(),
            other => other,
        }
    })?;
    Ok(row)
}

async fn clone_resource_impl(
    auth: &AuthUser,
    state: &AppState,
    kind: TransferResourceKind,
    id: &str,
    req: CloneResourceRequest,
) -> Result<(StatusCode, Json<CloneResourceResponse>), ApiError> {
    let res_type = resource_type_of(kind);
    auth.require_permission(Action::Read, res_type)?;
    auth.require_permission(Action::Create, res_type)?;

    if let Some(server_id) = req.target_server_id.as_deref().filter(|id| !id.is_empty()) {
        require_target_server(auth, &state.db, server_id).await?;
    }
    let source_action =
        if req.target_environment_id.is_some() { Action::Read } else { Action::Create };
    super::ownership::any_service(auth, &state.db, id, source_action).await?;
    if let Some(ref env_id) = req.target_environment_id {
        super::ownership::environment(auth, &state.db, env_id, Action::Create).await?;
        find_environment_by_id(&state.db, env_id).await?.ok_or_else(|| {
            super::field_validation_error(
                "target_environment_id",
                format!("environment {env_id} not found"),
            )
        })?;
    }

    let suffix: String =
        generate_id().chars().rev().take(8).collect::<String>().to_ascii_lowercase();

    let (source_server_id, source_name, source_app_name, source_env_id, source_replicas) =
        load_source_basics(&state.db, kind, id).await?;

    let target_server_id = match req.target_server_id.as_deref() {
        Some(raw) => canonical_server_id(Some(raw)),
        None => canonical_server_id(source_server_id.as_deref()),
    };
    validate_target_deploy_server(&state.db, target_server_id.as_deref()).await?;

    let (_, validated_network_id) = super::network::resolve_and_validate_target_network(
        &state.db,
        req.target_server_id.as_deref(),
        source_server_id.as_deref(),
        req.target_network_id.as_deref(),
    )
    .await?;

    let display_name = derive_clone_display_name(&source_name, req.name.as_deref());
    let new_app_name = derive_clone_app_name(&source_app_name, req.app_name.as_deref(), &suffix)
        .map_err(|e| super::field_validation_error("app_name", e.to_string()))?;
    let target_env_id = req.target_environment_id.unwrap_or(source_env_id);
    let same_server = canonical_server_id(source_server_id.as_deref()) == target_server_id;

    let tx = state.db.begin().await?;

    let new_id = generate_id();
    clone_primary_row(
        &tx,
        kind,
        id,
        &new_id,
        &display_name,
        &new_app_name,
        &target_env_id,
        target_server_id.clone(),
        validated_network_id,
        same_server,
    )
    .await?;

    // Copy mounts (rewriting named Docker volumes so the clone never shares live source data).
    // Domains are intentionally NOT copied so hostnames never conflict.
    let mounts_copied =
        clone_mounts(&tx, kind, id, &new_id, &source_app_name, &new_app_name, &suffix).await?;

    if kind == TransferResourceKind::Application {
        clone_application_extras(&tx, id, &new_id, same_server).await?;
    } else if kind == TransferResourceKind::Compose {
        clone_compose_patches(&tx, id, &new_id).await?;
    }

    let meta = ClonedMeta {
        source_id: id.to_owned(),
        source_app_name,
        source_server_id,
        new_id,
        new_name: display_name,
        new_app_name,
        environment_id: target_env_id,
        target_server_id,
        mounts_copied,
        original_replicas: source_replicas,
    };

    if req.copy_volume_data {
        let transfer_id = generate_id();
        let log_path =
            format!("{}/transfers/{transfer_id}.log", state.config.data_dir.trim_end_matches('/'));
        let now = OffsetDateTime::now_utc();
        resource_transfer::ActiveModel {
            transfer_id: Set(transfer_id.clone()),
            operation: Set(TransferOperation::Clone.as_str().to_owned()),
            resource_type: Set(kind.as_str().to_owned()),
            source_id: Set(meta.source_id.clone()),
            source_app_name: Set(meta.source_app_name.clone()),
            source_server_id: Set(canonical_server_id(meta.source_server_id.as_deref())),
            target_server_id: Set(meta.target_server_id.clone()),
            target_id: Set(Some(meta.new_id.clone())),
            target_app_name: Set(Some(meta.new_app_name.clone())),
            copy_volumes: Set(true),
            remove_source_data: Set(false),
            status: Set(TransferStatus::Queued.as_str().to_owned()),
            phase: Set(TransferPhase::Pending.as_str().to_owned()),
            copied_volumes: Set(Some(serde_json::json!([]))),
            log_path: Set(Some(log_path)),
            error: Set(None),
            original_replicas: Set(meta.original_replicas),
            suffix: Set(suffix),
            environment_id: Set(Some(meta.environment_id.clone())),
            created_at: Set(now),
            updated_at: Set(now),
        }
        .insert(&tx)
        .await?;

        let job_payload = ResourceTransferJob {
            transfer_id: transfer_id.clone(),
            operation: TransferOperation::Clone.as_str().to_owned(),
            resource_type: kind.as_str().to_owned(),
            app_name: meta.source_app_name.clone(),
            data_dir: state.config.data_dir.clone(),
        };
        let new_job = NewJob::new(
            JobKind::ResourceTransfer,
            &job_payload,
            meta.target_server_id.as_deref(),
            super::actor_of(auth),
        )
        .map_err(ApiError::from)?;
        let queued = enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
        tx.commit().await?;

        return Ok((
            StatusCode::ACCEPTED,
            Json(CloneResourceResponse {
                resource_type: kind.as_str().to_owned(),
                source_id: meta.source_id,
                id: meta.new_id,
                name: meta.new_name,
                app_name: meta.new_app_name,
                environment_id: meta.environment_id,
                server_id: meta.target_server_id,
                domains_cleared: true,
                mounts_copied: meta.mounts_copied,
                copy_volume_data: true,
                status: TransferStatus::Queued.as_str().to_owned(),
                transfer_id: Some(transfer_id),
                job_id: Some(queued.id),
            }),
        ));
    }

    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(CloneResourceResponse {
            resource_type: kind.as_str().to_owned(),
            source_id: meta.source_id,
            id: meta.new_id,
            name: meta.new_name,
            app_name: meta.new_app_name,
            environment_id: meta.environment_id,
            server_id: meta.target_server_id,
            domains_cleared: true,
            mounts_copied: meta.mounts_copied,
            copy_volume_data: false,
            status: TransferStatus::Completed.as_str().to_owned(),
            transfer_id: None,
            job_id: None,
        }),
    ))
}

// ---------------------------------------------------------------------------
// Move-server implementation (all 8 resource kinds)
// ---------------------------------------------------------------------------

/// Queue the move of an application, a compose or a database to another
/// server (`POST /{kind}/{id}/move-server`), which this answers before any of
/// it runs.
///
/// The job switches the row of the application or the compose once the target
/// is verified, and from then the records of its enabled domains whose host a
/// zone of a DNS provider covers follow the server it is on (DNS-014): the job
/// has that done through `managed_dns::move_followup`, and each outcome is
/// logged and answered by nothing.
async fn move_resource_impl(
    auth: &AuthUser,
    state: &AppState,
    kind: TransferResourceKind,
    id: &str,
    req: MoveServerRequest,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    let res_type = resource_type_of(kind);
    auth.require_permission(Action::Update, res_type)?;
    auth.require_permission(Action::Execute, res_type)?;

    super::ownership::any_service(auth, &state.db, id, Action::Update).await?;
    if let Some(server_id) = req.target_server_id.as_deref().filter(|id| !id.is_empty()) {
        require_target_server(auth, &state.db, server_id).await?;
    }
    let (source_server_id, _name, app_name, env_id, replicas) =
        load_source_basics(&state.db, kind, id).await?;
    let source_canon = canonical_server_id(source_server_id.as_deref());
    let target_canon = canonical_server_id(req.target_server_id.as_deref());
    validate_move_servers(source_canon.as_deref(), target_canon.as_deref())
        .map_err(|e| super::field_validation_error("target_server_id", e.to_string()))?;
    validate_target_deploy_server(&state.db, target_canon.as_deref()).await?;

    // Reject moving an application's primary server onto a server already attached in application_server.
    if kind == TransferResourceKind::Application
        && let Some(ref target_id) = target_canon
        && application_server::Entity::find_by_id((id.to_owned(), target_id.clone()))
            .one(&state.db)
            .await?
            .is_some()
    {
        return Err(super::field_validation_error(
            "target_server_id",
            format!("application {id} is already deployed to server {target_id}"),
        ));
    }

    if let Some(active) = find_active_resource_transfer_for(&state.db, kind.as_str(), id).await? {
        return Err(ApiError::Conflict(format!(
            "transfer {} is already {} for {} {id}",
            active.transfer_id, active.status, kind
        )));
    }

    enqueue_move(
        auth,
        state,
        MovePlan {
            kind,
            id: id.to_owned(),
            app_name,
            source_server_id: source_canon,
            target_server_id: target_canon,
            environment_id: env_id,
            original_replicas: replicas,
            copy_volumes: req.copy_volume_data,
            remove_source_data: req.remove_source_data,
        },
    )
    .await
}

/// A move ready to be queued: its request is validated.
struct MovePlan {
    kind: TransferResourceKind,
    id: String,
    app_name: String,
    source_server_id: Option<String>,
    target_server_id: Option<String>,
    environment_id: String,
    /// The replica count the source is started again with when the move
    /// fails before the target is verified.
    original_replicas: i32,
    copy_volumes: bool,
    remove_source_data: bool,
}

/// Record a move and queue its `resource_transfer` job, in one transaction.
async fn enqueue_move(
    auth: &AuthUser,
    state: &AppState,
    plan: MovePlan,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    let MovePlan {
        kind,
        id,
        app_name,
        source_server_id: source_canon,
        target_server_id: target_canon,
        environment_id: env_id,
        original_replicas: replicas,
        copy_volumes,
        remove_source_data,
    } = plan;

    let transfer_id = generate_id();
    let log_path =
        format!("{}/transfers/{transfer_id}.log", state.config.data_dir.trim_end_matches('/'));
    let now = OffsetDateTime::now_utc();

    let tx = state.db.begin().await?;
    let inserted = resource_transfer::ActiveModel {
        transfer_id: Set(transfer_id.clone()),
        operation: Set(TransferOperation::Move.as_str().to_owned()),
        resource_type: Set(kind.as_str().to_owned()),
        source_id: Set(id),
        source_app_name: Set(app_name.clone()),
        source_server_id: Set(source_canon),
        target_server_id: Set(target_canon.clone()),
        target_id: Set(None),
        target_app_name: Set(None),
        copy_volumes: Set(copy_volumes),
        remove_source_data: Set(remove_source_data),
        status: Set(TransferStatus::Queued.as_str().to_owned()),
        phase: Set(TransferPhase::Pending.as_str().to_owned()),
        copied_volumes: Set(Some(serde_json::json!([]))),
        log_path: Set(Some(log_path)),
        error: Set(None),
        original_replicas: Set(replicas),
        suffix: Set(String::new()),
        environment_id: Set(Some(env_id)),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&tx)
    .await?;

    let payload = ResourceTransferJob {
        transfer_id,
        operation: TransferOperation::Move.as_str().to_owned(),
        resource_type: kind.as_str().to_owned(),
        app_name,
        data_dir: state.config.data_dir.clone(),
    };
    let new_job = NewJob::new(
        JobKind::ResourceTransfer,
        &payload,
        target_canon.as_deref(),
        super::actor_of(auth),
    )
    .map_err(ApiError::from)?;
    let queued = enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
    tx.commit().await?;

    Ok((StatusCode::ACCEPTED, Json(TransferResponse::from_model(inserted, Some(queued.id)))))
}

/// The named volumes of a compose stack, from its file and from its server
/// (CMP-023).
///
/// The file counts when Oxploy holds it: every volume it declares at the top
/// level, and every mount of a volume a service makes. The server counts
/// always: a volume Docker labeled with the project, or with the stack.
async fn named_volumes(
    db: &sea_orm::DatabaseConnection,
    compose_id: &str,
    app_name: &str,
    server_id: Option<&str>,
) -> Result<Vec<String>, ApiError> {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;
    use std::collections::BTreeSet;

    let compose = find_compose_by_id(db, compose_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
    let mut volumes = BTreeSet::new();
    if matches!(compose.source_type, SourceTypeCompose::Raw) {
        match oxploy_jobs::compose_builder::named_volumes(&compose.compose_file) {
            Ok(declared) => volumes.extend(declared),
            Err(e) => {
                return Err(super::field_validation_error(
                    "volumes",
                    format!(
                        "a stateless move has to know whether the compose declares a named volume: {e}"
                    ),
                ));
            }
        }
    }

    let ctx = ServerContext::resolve(db, server_id).await?;
    let on_server = async {
        let mut found = Vec::new();
        for label in ["com.docker.compose.project", "com.docker.stack.namespace"] {
            found.extend(ctx.docker().list_volumes_by_label(label, app_name).await?);
        }
        Ok::<Vec<String>, ApiError>(found)
    }
    .await;
    ctx.close().await;
    volumes.extend(on_server?);
    Ok(volumes.into_iter().collect())
}

/// `POST /compose/{id}/move-stateless`: move a compose stack that has no
/// named volume to another server (CMP-023).
///
/// Nothing of the stack is copied and nothing on the source server is deleted
/// but its containers: the job of `/move-server` runs with both off. A stack
/// with a named volume, in the file Oxploy holds or on its server, is a `422`
/// that names the volumes, and nothing is queued; such a stack moves with
/// `POST /compose/{id}/move-server`, which streams its volumes to the target.
/// The records of the domains of the stack follow the server it moves to as
/// they do after `/move-server` (DNS-014).
#[instrument(skip_all, fields(compose_id = %id))]
#[utoipa::path(
    post,
    path = "/compose/{id}/move-stateless",
    operation_id = "transfer_move_compose_stateless",
    tag = "transfer",
    params(("id" = String, Path)),
    request_body = MoveStatelessRequest,
    responses((status = OK, body = TransferResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_compose_stateless(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveStatelessRequest>,
) -> Result<(StatusCode, Json<TransferResponse>), ApiError> {
    let res_type = ResourceType::Compose;
    auth.require_permission(Action::Update, res_type)?;
    auth.require_permission(Action::Execute, res_type)?;

    super::ownership::compose(&auth, &state.db, &id, Action::Update).await?;
    if let Some(server_id) = body.target_server_id.as_deref().filter(|id| !id.is_empty()) {
        require_target_server(&auth, &state.db, server_id).await?;
    }
    let (source_server_id, _name, app_name, env_id, _) =
        load_source_basics(&state.db, TransferResourceKind::Compose, &id).await?;
    let source_canon = canonical_server_id(source_server_id.as_deref());
    let target_canon = canonical_server_id(body.target_server_id.as_deref());

    validate_move_servers(source_canon.as_deref(), target_canon.as_deref())
        .map_err(|e| super::field_validation_error("target_server_id", e.to_string()))?;
    validate_target_deploy_server(&state.db, target_canon.as_deref()).await?;
    let volumes = named_volumes(&state.db, &id, &app_name, source_canon.as_deref()).await?;
    if !volumes.is_empty() {
        return Err(super::field_validation_error(
            "volumes",
            format!(
                "compose {app_name} has named volume(s) and cannot move without them: {}. Move \
                 it with POST /compose/{id}/move-server, which streams its volumes to the \
                 target",
                volumes.join(", ")
            ),
        ));
    }
    if let Some(active) = find_active_resource_transfer_for(&state.db, "compose", &id).await? {
        return Err(ApiError::Conflict(format!(
            "transfer {} is already {} for compose {id}",
            active.transfer_id, active.status
        )));
    }

    enqueue_move(
        &auth,
        &state,
        MovePlan {
            kind: TransferResourceKind::Compose,
            id,
            app_name,
            source_server_id: source_canon,
            target_server_id: target_canon,
            environment_id: env_id,
            original_replicas: 1,
            copy_volumes: false,
            remove_source_data: false,
        },
    )
    .await
}

// ---------------------------------------------------------------------------
// Helpers for cloning entities, mounts, and validating servers
// ---------------------------------------------------------------------------

fn parse_resource_kind(raw: &str) -> Result<TransferResourceKind, ApiError> {
    TransferResourceKind::parse(raw)
        .map_err(|e| super::field_validation_error("resource_type", e.to_string()))
}

async fn validate_target_deploy_server(
    db: &sea_orm::DatabaseConnection,
    server_id: Option<&str>,
) -> Result<(), ApiError> {
    let Some(sid) = server_id else {
        return Ok(());
    };
    let srv = server::Entity::find_by_id(sid.to_owned()).one(db).await?.ok_or_else(|| {
        super::field_validation_error("target_server_id", format!("server {sid} not found"))
    })?;
    if srv.server_status != ServerStatus::Active {
        return Err(super::field_validation_error(
            "target_server_id",
            format!("target server '{}' is not active", srv.name),
        ));
    }
    if srv.server_type != ServerTypeEnum::Deploy {
        return Err(super::field_validation_error(
            "target_server_id",
            format!("target server '{}' is a build server and cannot host deployments", srv.name),
        ));
    }
    Ok(())
}

async fn load_source_basics(
    db: &sea_orm::DatabaseConnection,
    kind: TransferResourceKind,
    id: &str,
) -> Result<(Option<String>, String, String, String, i32), ApiError> {
    let nf = || ApiError::NotFound(format!("{} {id} not found", kind.as_str()));
    match kind {
        TransferResourceKind::Application => {
            let r = find_application_by_id(db, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, r.replicas))
        }
        TransferResourceKind::Compose => {
            let r = find_compose_by_id(db, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, 1))
        }
        TransferResourceKind::Postgres => {
            let r = find_postgres_by_id(db, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, r.replicas))
        }
        TransferResourceKind::Mysql => {
            let r = find_mysql_by_id(db, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, r.replicas))
        }
        TransferResourceKind::Mariadb => {
            let r = find_mariadb_by_id(db, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, r.replicas))
        }
        TransferResourceKind::Mongo => {
            let r = find_mongo_by_id(db, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, r.replicas))
        }
        TransferResourceKind::Redis => {
            let r = find_redis_by_id(db, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, r.replicas))
        }
        TransferResourceKind::Libsql => {
            let r = find_libsql_by_id(db, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, r.replicas))
        }
        // The eight engines in `engine_database` (P07.S08, P07.S11): KeyDB, Dragonfly, ClickHouse,
        // SQLite, Valkey, PostGIS, TimescaleDB and RustFS. The table has no replicas column: a
        // database is one container.
        _ => {
            let r = find_engine_database_of_kind(db, kind, id).await?.ok_or_else(nf)?;
            Ok((r.server_id, r.name, r.app_name, r.environment_id, 1))
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn clone_primary_row(
    tx: &DatabaseTransaction,
    kind: TransferResourceKind,
    source_id: &str,
    new_id: &str,
    display_name: &str,
    new_app_name: &str,
    target_env_id: &str,
    target_server_id: Option<String>,
    explicit_network_id: Option<String>,
    same_server: bool,
) -> Result<(), ApiError> {
    let now = now_rfc3339();
    let nf = || ApiError::NotFound(format!("{} {source_id} not found", kind.as_str()));

    match kind {
        TransferResourceKind::Application => {
            let mut m = application::Entity::find_by_id(source_id.to_owned())
                .one(tx)
                .await?
                .ok_or_else(nf)?;
            m.application_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.application_status = ApplicationStatus::Idle;
            m.refresh_token = None;
            m.manual_webhook_secret_github = None;
            m.manual_webhook_secret_gitlab = None;
            m.manual_webhook_secret_gitea = None;
            m.manual_webhook_secret_bitbucket = None;
            m.manual_webhook_secret_azure = None;
            m.manual_webhook_secret_soft_serve = None;
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if same_server {
                m.custom_container_name = None;
            } else {
                m.network_ids = None;
            }
            m.created_at = now.clone();
            m.updated_at = now;
            let active: application::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
        TransferResourceKind::Compose => {
            let mut m =
                compose::Entity::find_by_id(source_id.to_owned()).one(tx).await?.ok_or_else(nf)?;
            m.compose_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.compose_status = ApplicationStatus::Idle;
            m.refresh_token = None;
            m.suffix = String::new();
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if !same_server {
                m.service_networks = None;
            }
            // The clone has deployed nothing, so no service of it is known to
            // be running: its first deploy under only_if_changed is a full one
            // (CMP-018).
            m.service_hashes = None;
            m.created_at = now.clone();
            m.updated_at = now;
            let active: compose::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
        TransferResourceKind::Postgres => {
            let mut m =
                postgres::Entity::find_by_id(source_id.to_owned()).one(tx).await?.ok_or_else(nf)?;
            m.postgres_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.application_status = ApplicationStatus::Idle;
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if same_server {
                m.external_port = None;
            } else {
                m.network_ids = None;
            }
            m.created_at = now;
            let active: postgres::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
        TransferResourceKind::Mysql => {
            let mut m =
                mysql::Entity::find_by_id(source_id.to_owned()).one(tx).await?.ok_or_else(nf)?;
            m.mysql_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.application_status = ApplicationStatus::Idle;
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if same_server {
                m.external_port = None;
            } else {
                m.network_ids = None;
            }
            m.created_at = now;
            let active: mysql::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
        TransferResourceKind::Mariadb => {
            let mut m =
                mariadb::Entity::find_by_id(source_id.to_owned()).one(tx).await?.ok_or_else(nf)?;
            m.mariadb_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.application_status = ApplicationStatus::Idle;
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if same_server {
                m.external_port = None;
            } else {
                m.network_ids = None;
            }
            m.created_at = now;
            let active: mariadb::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
        TransferResourceKind::Mongo => {
            let mut m =
                mongo::Entity::find_by_id(source_id.to_owned()).one(tx).await?.ok_or_else(nf)?;
            m.mongo_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.application_status = ApplicationStatus::Idle;
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if same_server {
                m.external_port = None;
            } else {
                m.network_ids = None;
            }
            m.created_at = now;
            let active: mongo::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
        TransferResourceKind::Redis => {
            let mut m =
                redis::Entity::find_by_id(source_id.to_owned()).one(tx).await?.ok_or_else(nf)?;
            m.redis_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.application_status = ApplicationStatus::Idle;
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if same_server {
                m.external_port = None;
            } else {
                m.network_ids = None;
            }
            m.created_at = now;
            let active: redis::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
        TransferResourceKind::Libsql => {
            let mut m =
                libsql::Entity::find_by_id(source_id.to_owned()).one(tx).await?.ok_or_else(nf)?;
            m.libsql_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.application_status = ApplicationStatus::Idle;
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if same_server {
                m.external_port = None;
                m.external_grpc_port = None;
                m.external_admin_port = None;
            } else {
                m.network_ids = None;
            }
            m.created_at = now;
            let active: libsql::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
        _ => {
            // The same query as `find_engine_database`, on the transaction the clone runs in.
            let mut m = match Engine::of_transfer_kind(kind) {
                Some(engine) => engine_database::Entity::find_by_id(source_id.to_owned())
                    .filter(engine_database::Column::Engine.eq(engine.slug()))
                    .one(tx)
                    .await?
                    .ok_or_else(nf)?,
                None => return Err(nf()),
            };
            m.engine_database_id = new_id.to_owned();
            m.name = display_name.to_owned();
            m.app_name = new_app_name.to_owned();
            m.application_status = ApplicationStatus::Idle;
            m.environment_id = target_env_id.to_owned();
            m.server_id = target_server_id;
            m.network_id =
                explicit_network_id.or_else(|| same_server.then_some(m.network_id).flatten());
            if same_server {
                m.external_port = None;
            }
            m.created_at = now;
            let active: engine_database::ActiveModel = m.into();
            active.reset_all().insert(tx).await?;
        }
    }

    Ok(())
}

async fn clone_mounts(
    tx: &DatabaseTransaction,
    kind: TransferResourceKind,
    source_id: &str,
    new_id: &str,
    source_app_name: &str,
    new_app_name: &str,
    suffix: &str,
) -> Result<usize, ApiError> {
    let service_type = to_service_type(kind);
    let col = match kind {
        TransferResourceKind::Application => mount::Column::ApplicationId,
        TransferResourceKind::Compose => mount::Column::ComposeId,
        TransferResourceKind::Postgres => mount::Column::PostgresId,
        TransferResourceKind::Mysql => mount::Column::MysqlId,
        TransferResourceKind::Mariadb => mount::Column::MariadbId,
        TransferResourceKind::Mongo => mount::Column::MongoId,
        TransferResourceKind::Redis => mount::Column::RedisId,
        TransferResourceKind::Libsql => mount::Column::LibsqlId,
        _ => mount::Column::EngineDatabaseId,
    };
    let rows = mount::Entity::find()
        .filter(mount::Column::ServiceType.eq(service_type))
        .filter(col.eq(source_id))
        .all(tx)
        .await?;

    let count = rows.len();
    for mut m in rows {
        m.mount_id = generate_id();
        if m.mount_type == MountType::Volume
            && let Some(ref src_vol) = m.volume_name
        {
            m.volume_name =
                Some(derive_cloned_volume_name(src_vol, source_app_name, new_app_name, suffix));
        }
        m.application_id = None;
        m.compose_id = None;
        m.postgres_id = None;
        m.mysql_id = None;
        m.mariadb_id = None;
        m.mongo_id = None;
        m.redis_id = None;
        m.libsql_id = None;
        m.engine_database_id = None;
        match kind {
            TransferResourceKind::Application => m.application_id = Some(new_id.to_owned()),
            TransferResourceKind::Compose => m.compose_id = Some(new_id.to_owned()),
            TransferResourceKind::Postgres => m.postgres_id = Some(new_id.to_owned()),
            TransferResourceKind::Mysql => m.mysql_id = Some(new_id.to_owned()),
            TransferResourceKind::Mariadb => m.mariadb_id = Some(new_id.to_owned()),
            TransferResourceKind::Mongo => m.mongo_id = Some(new_id.to_owned()),
            TransferResourceKind::Redis => m.redis_id = Some(new_id.to_owned()),
            TransferResourceKind::Libsql => m.libsql_id = Some(new_id.to_owned()),
            _ => m.engine_database_id = Some(new_id.to_owned()),
        }
        let active: mount::ActiveModel = m.into();
        active.reset_all().insert(tx).await?;
    }
    Ok(count)
}

async fn clone_application_extras(
    tx: &DatabaseTransaction,
    source_id: &str,
    new_id: &str,
    same_server: bool,
) -> Result<(), ApiError> {
    let now = now_rfc3339();

    // Ports are copied only across servers to avoid host published_port collisions.
    if !same_server {
        let ports =
            port::Entity::find().filter(port::Column::ApplicationId.eq(source_id)).all(tx).await?;
        for mut p in ports {
            p.port_id = generate_id();
            p.application_id = new_id.to_owned();
            let active: port::ActiveModel = p.into();
            active.reset_all().insert(tx).await?;
        }
    }

    let redirects = redirect::Entity::find()
        .filter(redirect::Column::ApplicationId.eq(source_id))
        .all(tx)
        .await?;
    for mut r in redirects {
        r.redirect_id = generate_id();
        r.application_id = new_id.to_owned();
        r.created_at = now.clone();
        let active: redirect::ActiveModel = r.into();
        active.reset_all().insert(tx).await?;
    }

    let securities = security::Entity::find()
        .filter(security::Column::ApplicationId.eq(source_id))
        .all(tx)
        .await?;
    for mut s in securities {
        s.security_id = generate_id();
        s.application_id = new_id.to_owned();
        s.created_at = now.clone();
        let active: security::ActiveModel = s.into();
        active.reset_all().insert(tx).await?;
    }

    let patches =
        patch::Entity::find().filter(patch::Column::ApplicationId.eq(source_id)).all(tx).await?;
    for mut p in patches {
        p.patch_id = generate_id();
        p.application_id = Some(new_id.to_owned());
        p.created_at = now.clone();
        p.updated_at = Some(now.clone());
        let active: patch::ActiveModel = p.into();
        active.reset_all().insert(tx).await?;
    }

    Ok(())
}

async fn clone_compose_patches(
    tx: &DatabaseTransaction,
    source_id: &str,
    new_id: &str,
) -> Result<(), ApiError> {
    let now = now_rfc3339();
    let patches =
        patch::Entity::find().filter(patch::Column::ComposeId.eq(source_id)).all(tx).await?;
    for mut p in patches {
        p.patch_id = generate_id();
        p.compose_id = Some(new_id.to_owned());
        p.created_at = now.clone();
        p.updated_at = Some(now.clone());
        let active: patch::ActiveModel = p.into();
        active.reset_all().insert(tx).await?;
    }
    Ok(())
}

async fn find_latest_transfer_job_id(
    db: &sea_orm::DatabaseConnection,
    transfer_id: &str,
) -> Result<Option<String>, ApiError> {
    let row = job::Entity::find()
        .filter(job::Column::Kind.eq(JobKind::ResourceTransfer))
        .filter(Expr::col(job::Column::Payload).cast_json_field("transfer_id").eq(transfer_id))
        .order_by_desc(job::Column::CreatedAt)
        .one(db)
        .await?;
    Ok(row.map(|j| j.id))
}
