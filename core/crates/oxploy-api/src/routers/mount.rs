//! Volume/file mount configuration endpoints.

#![allow(missing_docs, clippy::match_same_arms)]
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
use oxploy_infra::db::entities::enums::{MountType, ServiceType};
use oxploy_infra::db::services::infra::MountCreateInput;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for mount resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MountResponse {
    pub id: String,
    pub mount_type: String,
    pub host_path: Option<String>,
    pub volume_name: Option<String>,
    pub file_path: Option<String>,
    pub content: Option<String>,
    pub service_type: String,
    pub mount_path: String,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub postgres_id: Option<String>,
    pub mysql_id: Option<String>,
    pub mariadb_id: Option<String>,
    pub mongo_id: Option<String>,
    pub redis_id: Option<String>,
    pub libsql_id: Option<String>,
    pub engine_database_id: Option<String>,
    /// Whether previews use this volume or file itself, not a copy of their own.
    pub share_with_previews: bool,
}

impl From<oxploy_infra::db::entities::mount::Model> for MountResponse {
    fn from(m: oxploy_infra::db::entities::mount::Model) -> Self {
        Self {
            id: m.mount_id,
            mount_type: format!("{:?}", m.mount_type).to_lowercase(),
            host_path: m.host_path,
            volume_name: m.volume_name,
            file_path: m.file_path,
            content: m.content,
            service_type: format!("{:?}", m.service_type).to_lowercase(),
            mount_path: m.mount_path,
            application_id: m.application_id,
            compose_id: m.compose_id,
            postgres_id: m.postgres_id,
            mysql_id: m.mysql_id,
            mariadb_id: m.mariadb_id,
            mongo_id: m.mongo_id,
            redis_id: m.redis_id,
            libsql_id: m.libsql_id,
            engine_database_id: m.engine_database_id,
            share_with_previews: m.share_with_previews,
        }
    }
}

/// Scoping query for the mounts list (J-17, run 6; extended in P04.S01 to
/// support `service_type` + `service_id` across all database and app kinds).
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListMountsQuery {
    /// Scope to one application.
    pub application_id: Option<String>,
    /// Scope to one compose service.
    pub compose_id: Option<String>,
    /// Scope by service type (`application`, `compose`, `postgres`, `mysql`,
    /// `mariadb`, `mongo`, `redis`, `libsql`, or `engine_database` for a KeyDB,
    /// Dragonfly, ClickHouse, SQLite, Valkey, PostGIS, TimescaleDB or RustFS
    /// database).
    pub service_type: Option<String>,
    /// Scope by parent service ID (paired with `service_type`).
    pub service_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListMountsQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

fn parse_mount_type(raw: &str) -> Result<MountType, ApiError> {
    match raw {
        "bind" => Ok(MountType::Bind),
        "volume" => Ok(MountType::Volume),
        "file" => Ok(MountType::File),
        other => Err(super::field_validation_error(
            "mount_type",
            format!("unknown mount_type '{other}' (expected one of bind, volume, file)"),
        )),
    }
}

fn parse_service_type(raw: &str) -> Result<ServiceType, ApiError> {
    match raw {
        "application" => Ok(ServiceType::Application),
        "postgres" => Ok(ServiceType::Postgres),
        "mysql" => Ok(ServiceType::Mysql),
        "mariadb" => Ok(ServiceType::Mariadb),
        "mongo" => Ok(ServiceType::Mongo),
        "redis" => Ok(ServiceType::Redis),
        "compose" => Ok(ServiceType::Compose),
        "libsql" => Ok(ServiceType::Libsql),
        // The eight engines whose rows are in `engine_database` (P07.S08, P07.S11): the mount
        // names its database in `engine_database_id`, and an engine's own name is taken for the
        // type.
        "engine_database" | "keydb" | "dragonfly" | "clickhouse" | "sqlite" | "valkey"
        | "postgis" | "timescaledb" | "rustfs" => Ok(ServiceType::EngineDatabase),
        other => Err(super::field_validation_error(
            "service_type",
            format!(
                "unknown service_type '{other}' (expected one of application, compose, postgres, mysql, mariadb, mongo, redis, libsql, engine_database)"
            ),
        )),
    }
}

/// List mounts, optionally scoped by application, compose, or service type + ID.
async fn mount_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<oxploy_infra::db::entities::mount::Model, ApiError> {
    let label = format!("mount {id}");
    let row = oxploy_infra::db::services::infra::find_mount_by_id(db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("{label} not found")))?;
    super::ownership::mount_owner(&row).require(auth, db, action, &label).await?;
    Ok(row)
}

async fn require_input(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    input: &MountCreateInput,
) -> Result<(), ApiError> {
    let named = [
        &input.application_id,
        &input.compose_id,
        &input.postgres_id,
        &input.mysql_id,
        &input.mariadb_id,
        &input.mongo_id,
        &input.redis_id,
        &input.libsql_id,
        &input.engine_database_id,
    ]
    .into_iter()
    .find_map(|id| id.as_deref());
    match named {
        Some(id) => super::ownership::any_service(auth, db, id, Action::Create).await,
        None if super::ownership::instance_wide(auth) => Ok(()),
        None => Err(ApiError::BadRequest("the id of the mounted service is required".to_owned())),
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/mounts",
    operation_id = "mount_list_mounts",
    tag = "mount",
    params(ListMountsQuery),
    responses((status = OK, body = PaginatedResponse<MountResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_mounts(
    auth: AuthUser,
    Query(query): Query<ListMountsQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let params = query.pagination();
    let named = query
        .service_id
        .as_deref()
        .or(query.application_id.as_deref())
        .or(query.compose_id.as_deref());
    if let Some(id) = named {
        super::ownership::any_service(&auth, &state.db, id, Action::Read).await?;
    }
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    let rows = if let (Some(st), Some(sid)) = (query.service_type, query.service_id) {
        let parsed = parse_service_type(&st)?;
        oxploy_infra::db::services::infra::find_mounts_by_service(&state.db, parsed, &sid).await?
    } else if let Some(app_id) = query.application_id {
        oxploy_infra::db::entities::mount::Entity::find()
            .filter(oxploy_infra::db::entities::mount::Column::ApplicationId.eq(app_id))
            .all(&state.db)
            .await?
    } else if let Some(compose_id) = query.compose_id {
        oxploy_infra::db::entities::mount::Entity::find()
            .filter(oxploy_infra::db::entities::mount::Column::ComposeId.eq(compose_id))
            .all(&state.db)
            .await?
    } else if !visible.unrestricted() {
        oxploy_infra::db::entities::mount::Entity::find()
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|row| super::ownership::mount_owner(row).visible(&auth, &visible))
            .collect()
    } else {
        oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::mount::Entity>(
            &state.db,
            params.page as u64,
            params.limit(),
        )
        .await?
        .data
    };
    let total = rows.len();
    let items: Vec<MountResponse> = rows.into_iter().map(MountResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a mount.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateMountRequest {
    #[garde(length(min = 1, max = 255))]
    pub mount_type: String,
    #[garde(length(min = 1, max = 255))]
    pub service_type: String,
    #[garde(length(min = 1, max = 500))]
    pub mount_path: String,
    #[garde(skip)]
    pub application_id: Option<String>,
    #[garde(skip)]
    pub compose_id: Option<String>,
    #[garde(skip)]
    pub postgres_id: Option<String>,
    #[garde(skip)]
    pub mysql_id: Option<String>,
    #[garde(skip)]
    pub mariadb_id: Option<String>,
    #[garde(skip)]
    pub mongo_id: Option<String>,
    #[garde(skip)]
    pub redis_id: Option<String>,
    #[garde(skip)]
    pub libsql_id: Option<String>,
    /// With `service_type` `engine_database`: the KeyDB, Dragonfly, ClickHouse, SQLite, Valkey,
    /// PostGIS, TimescaleDB or RustFS database.
    #[garde(skip)]
    pub engine_database_id: Option<String>,
    #[garde(length(max = 500))]
    pub host_path: Option<String>,
    #[garde(length(max = 255))]
    pub volume_name: Option<String>,
    #[garde(length(max = 500))]
    pub file_path: Option<String>,
    #[garde(skip)]
    pub content: Option<String>,
    /// Let previews use this volume or file itself, not a copy of their own.
    #[serde(default)]
    #[garde(skip)]
    pub share_with_previews: bool,
}

/// Request body for creating multiple mounts in one request.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BulkCreateMountsRequest {
    #[garde(length(min = 1, max = 100), dive)]
    pub mounts: Vec<CreateMountRequest>,
}

/// Request body for deleting multiple mounts by ID.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BulkDeleteMountsRequest {
    #[garde(length(min = 1, max = 100))]
    pub ids: Vec<String>,
}

fn build_mount_input(body: CreateMountRequest) -> Result<MountCreateInput, ApiError> {
    let mount_type = parse_mount_type(&body.mount_type)?;
    let service_type = parse_service_type(&body.service_type)?;
    Ok(MountCreateInput {
        mount_type,
        service_type,
        mount_path: body.mount_path,
        application_id: matches!(service_type, ServiceType::Application)
            .then_some(body.application_id.clone())
            .flatten(),
        compose_id: matches!(service_type, ServiceType::Compose)
            .then_some(body.compose_id)
            .flatten(),
        postgres_id: matches!(service_type, ServiceType::Postgres)
            .then(|| body.postgres_id.or_else(|| body.application_id.clone()))
            .flatten(),
        mysql_id: matches!(service_type, ServiceType::Mysql)
            .then(|| body.mysql_id.or_else(|| body.application_id.clone()))
            .flatten(),
        mariadb_id: matches!(service_type, ServiceType::Mariadb)
            .then(|| body.mariadb_id.or_else(|| body.application_id.clone()))
            .flatten(),
        mongo_id: matches!(service_type, ServiceType::Mongo)
            .then(|| body.mongo_id.or_else(|| body.application_id.clone()))
            .flatten(),
        redis_id: matches!(service_type, ServiceType::Redis)
            .then(|| body.redis_id.or_else(|| body.application_id.clone()))
            .flatten(),
        libsql_id: matches!(service_type, ServiceType::Libsql)
            .then(|| body.libsql_id.or(body.application_id))
            .flatten(),
        engine_database_id: matches!(service_type, ServiceType::EngineDatabase)
            .then_some(body.engine_database_id)
            .flatten(),
        host_path: body.host_path,
        volume_name: body.volume_name,
        file_path: body.file_path,
        content: body.content,
        share_with_previews: body.share_with_previews,
    })
}

/// Create a new mount.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mounts",
    operation_id = "mount_create_mount",
    tag = "mount",
    request_body = CreateMountRequest,
    responses((status = OK, body = MountResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateMountRequest>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    let input = build_mount_input(body)?;
    require_input(&auth, &state.db, &input).await?;
    let item =
        oxploy_infra::db::services::infra::create_mount_for_service(&state.db, input).await?;
    Ok(Json(MountResponse::from(item)))
}

/// Create multiple mounts in a single request.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mounts/bulk",
    operation_id = "mount_bulk_create_mounts",
    tag = "mount",
    request_body = BulkCreateMountsRequest,
    responses((status = OK, body = Vec<MountResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn bulk_create_mounts(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<BulkCreateMountsRequest>,
) -> Result<Json<Vec<MountResponse>>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    let inputs: Vec<MountCreateInput> =
        body.mounts.into_iter().map(build_mount_input).collect::<Result<Vec<_>, _>>()?;
    for input in &inputs {
        require_input(&auth, &state.db, input).await?;
    }
    let mut created = Vec::with_capacity(inputs.len());
    for input in inputs {
        let item =
            oxploy_infra::db::services::infra::create_mount_for_service(&state.db, input).await?;
        created.push(MountResponse::from(item));
    }
    Ok(Json(created))
}

/// Delete multiple mounts by ID.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mounts/bulk-delete",
    operation_id = "mount_bulk_delete_mounts",
    tag = "mount",
    request_body = BulkDeleteMountsRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn bulk_delete_mounts(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<BulkDeleteMountsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    body.validate()?;
    for id in &body.ids {
        mount_for(&auth, &state.db, id, Action::Delete).await?;
    }
    let mut deleted: u64 = 0;
    for id in &body.ids {
        let res = oxploy_infra::db::services::infra::delete_mount(&state.db, id).await?;
        deleted += res.rows_affected;
    }
    Ok(Json(serde_json::json!({"ok": true, "deleted": deleted})))
}

/// List named volume mounts attached to an application.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/mounts/application/{id}/named",
    operation_id = "mount_list_named_by_app",
    tag = "mount",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<MountResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_named_by_app(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    super::ownership::application(&auth, &state.db, &id, Action::Read).await?;
    let rows =
        oxploy_infra::db::services::infra::find_named_mounts_by_application(&state.db, &id).await?;
    Ok(Json(rows.into_iter().map(MountResponse::from).collect()))
}

/// List mounts scoped by service type and service ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/mounts/service/{service_type}/{service_id}",
    operation_id = "mount_list_by_service",
    tag = "mount",
    params(("service_type" = String, Path), ("service_id" = String, Path)),
    responses((status = OK, body = Vec<MountResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_by_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((service_type, service_id)): Path<(String, String)>,
) -> Result<Json<Vec<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let parsed = parse_service_type(&service_type)?;
    super::ownership::any_service(&auth, &state.db, &service_id, Action::Read).await?;
    let rows =
        oxploy_infra::db::services::infra::find_mounts_by_service(&state.db, parsed, &service_id)
            .await?;
    Ok(Json(rows.into_iter().map(MountResponse::from).collect()))
}

/// Get a mount by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/mounts/{id}",
    operation_id = "mount_get_mount",
    tag = "mount",
    params(("id" = String, Path)),
    responses((status = OK, body = MountResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = mount_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(MountResponse::from(item)))
}

/// Request body for updating a mount (apps-builds task 10 — edit without
/// delete/recreate; upstream routers/mount.ts:138).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateMountRequest {
    #[garde(length(min = 1, max = 500))]
    pub mount_path: Option<String>,
    #[garde(length(max = 500))]
    pub host_path: Option<String>,
    #[garde(length(max = 255))]
    pub volume_name: Option<String>,
    #[garde(length(max = 500))]
    pub file_path: Option<String>,
    #[garde(skip)]
    pub content: Option<String>,
    #[garde(skip)]
    pub share_with_previews: Option<bool>,
}

/// Update a mount by ID. The Swarm service re-applies mounts on the next
/// deploy/redeploy.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/mounts/{id}",
    operation_id = "mount_update_mount",
    tag = "mount",
    params(("id" = String, Path)),
    request_body = UpdateMountRequest,
    responses((status = OK, body = MountResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateMountRequest>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;

    let existing = mount_for(&auth, &state.db, &id, Action::Update).await?;

    let mut active: oxploy_infra::db::entities::mount::ActiveModel = existing.into();
    if let Some(v) = body.mount_path {
        active.mount_path = Set(v);
    }
    if let Some(v) = body.host_path {
        active.host_path = Set(Some(v));
    }
    if let Some(v) = body.volume_name {
        active.volume_name = Set(Some(v));
    }
    if let Some(v) = body.file_path {
        active.file_path = Set(Some(v));
    }
    if let Some(v) = body.content {
        active.content = Set(Some(v));
    }
    if let Some(v) = body.share_with_previews {
        active.share_with_previews = Set(v);
    }

    use sea_orm::ActiveModelTrait;
    let updated = active.update(&state.db).await?;
    Ok(Json(MountResponse::from(updated)))
}

/// Delete a mount by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/mounts/{id}",
    operation_id = "mount_delete_mount",
    tag = "mount",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    mount_for(&auth, &state.db, &id, Action::Delete).await?;
    let res = oxploy_infra::db::services::infra::delete_mount(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("mount {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- MountResponse (Serialize) ----

    #[test]
    fn test_mount_response_serialize_full() {
        let resp = MountResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            mount_type: r#""bind""#.into(),
            host_path: Some("/host/data".into()),
            volume_name: None,
            file_path: None,
            content: None,
            service_type: r#""application""#.into(),
            mount_path: "/app/data".into(),
            application_id: Some("app-123".into()),
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            share_with_previews: false,
        };
        let json = serde_json::to_value(&resp).expect("serialize MountResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["mount_type"], r#""bind""#);
        assert_eq!(json["host_path"], "/host/data");
        assert_eq!(json["service_type"], r#""application""#);
        assert_eq!(json["mount_path"], "/app/data");
        assert_eq!(json["application_id"], "app-123");
    }

    #[test]
    fn test_mount_response_serialize_volume_type() {
        let resp = MountResponse {
            id: "01J0000000000000000000001".into(),
            mount_type: r#""volume""#.into(),
            host_path: None,
            volume_name: Some("my-volume".into()),
            file_path: None,
            content: None,
            service_type: r#""postgres""#.into(),
            mount_path: "/var/lib/postgresql/data".into(),
            application_id: None,
            compose_id: Some("compose-456".into()),
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            share_with_previews: false,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["mount_type"], r#""volume""#);
        assert_eq!(json["volume_name"], "my-volume");
        assert_eq!(json["service_type"], r#""postgres""#);
        assert_eq!(json["compose_id"], "compose-456");
    }

    #[test]
    fn test_mount_response_serialize_file_type() {
        let resp = MountResponse {
            id: "01J0000000000000000000002".into(),
            mount_type: r#""file""#.into(),
            host_path: None,
            volume_name: None,
            file_path: Some("/etc/nginx/nginx.conf".into()),
            content: Some("server { listen 80; }".into()),
            service_type: r#""application""#.into(),
            mount_path: "/etc/nginx/nginx.conf".into(),
            application_id: Some("app-789".into()),
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            share_with_previews: false,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["mount_type"], r#""file""#);
        assert_eq!(json["file_path"], "/etc/nginx/nginx.conf");
        assert_eq!(json["content"], "server { listen 80; }");
    }

    #[test]
    fn test_mount_response_serialize_optional_none() {
        let resp = MountResponse {
            id: "01J0000000000000000000003".into(),
            mount_type: r#""bind""#.into(),
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
            service_type: r#""redis""#.into(),
            mount_path: "/data".into(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            share_with_previews: false,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["host_path"], serde_json::Value::Null);
        assert_eq!(json["volume_name"], serde_json::Value::Null);
        assert_eq!(json["file_path"], serde_json::Value::Null);
        assert_eq!(json["content"], serde_json::Value::Null);
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["compose_id"], serde_json::Value::Null);
    }

    // ---- UpdateMountRequest (Deserialize + Validate) ----

    #[test]
    fn test_update_mount_request_partial() {
        let raw = r#"{"host_path":"/new/host/path"}"#;
        let req: UpdateMountRequest = serde_json::from_str(raw).expect("partial update");
        assert_eq!(req.host_path.as_deref(), Some("/new/host/path"));
        assert!(req.mount_path.is_none());
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_mount_request_full() {
        let raw = r#"{
            "mount_path":"/app/config.yml",
            "host_path":null,
            "volume_name":null,
            "file_path":"/etc/config.yml",
            "content":"key: value"
        }"#;
        let req: UpdateMountRequest = serde_json::from_str(raw).expect("full update");
        assert_eq!(req.mount_path.as_deref(), Some("/app/config.yml"));
        assert_eq!(req.file_path.as_deref(), Some("/etc/config.yml"));
        assert_eq!(req.content.as_deref(), Some("key: value"));
        assert!(req.validate().is_ok());
    }

    // ---- CreateMountRequest (Deserialize) ----

    #[test]
    fn test_create_mount_request_deserialize_bind() {
        let raw = r#"{
            "mount_type":"bind",
            "service_type":"application",
            "mount_path":"/app/data",
            "host_path":"/host/data"
        }"#;
        let req: CreateMountRequest = serde_json::from_str(raw).expect("deserialize bind mount");
        assert_eq!(req.mount_type, "bind");
        assert_eq!(req.service_type, "application");
        assert_eq!(req.mount_path, "/app/data");
        assert_eq!(req.host_path.as_deref(), Some("/host/data"));
        assert!(req.volume_name.is_none());
        assert!(req.file_path.is_none());
        assert!(req.content.is_none());
        assert!(req.application_id.is_none());
        assert!(req.compose_id.is_none());
    }

    #[test]
    fn test_create_mount_request_deserialize_volume() {
        let raw = r#"{
            "mount_type":"volume",
            "service_type":"postgres",
            "mount_path":"/var/lib/postgresql/data",
            "volume_name":"pg-data",
            "application_id":"app-1"
        }"#;
        let req: CreateMountRequest = serde_json::from_str(raw).expect("deserialize volume mount");
        assert_eq!(req.mount_type, "volume");
        assert_eq!(req.service_type, "postgres");
        assert_eq!(req.volume_name.as_deref(), Some("pg-data"));
        assert_eq!(req.application_id.as_deref(), Some("app-1"));
    }

    #[test]
    fn test_create_mount_request_deserialize_file() {
        let raw = r#"{
            "mount_type":"file",
            "service_type":"application",
            "mount_path":"/etc/app/config.yml",
            "file_path":"/etc/app/config.yml",
            "content":"key: value",
            "compose_id":"cmp-1"
        }"#;
        let req: CreateMountRequest = serde_json::from_str(raw).expect("deserialize file mount");
        assert_eq!(req.mount_type, "file");
        assert_eq!(req.file_path.as_deref(), Some("/etc/app/config.yml"));
        assert_eq!(req.content.as_deref(), Some("key: value"));
        assert_eq!(req.compose_id.as_deref(), Some("cmp-1"));
    }

    #[test]
    fn test_create_mount_request_deserialize_all_service_types() {
        for stype in &["application", "postgres", "mysql", "mariadb", "mongo", "redis", "compose"] {
            let raw = serde_json::json!({
                "mount_type": "bind",
                "service_type": stype,
                "mount_path": "/data"
            });
            let req: CreateMountRequest =
                serde_json::from_value(raw).unwrap_or_else(|e| panic!("failed for {stype}: {e}"));
            assert_eq!(req.service_type, *stype);
        }
    }

    #[test]
    fn test_create_mount_request_validate_valid() {
        let req = CreateMountRequest {
            mount_type: "bind".into(),
            service_type: "application".into(),
            mount_path: "/data".into(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: Some("/host/data".into()),
            volume_name: None,
            file_path: None,
            content: None,
            share_with_previews: false,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_mount_request_validate_empty_mount_type_fails() {
        let req = CreateMountRequest {
            mount_type: String::new(),
            service_type: "application".into(),
            mount_path: "/data".into(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
            share_with_previews: false,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_mount_request_validate_empty_service_type_fails() {
        let req = CreateMountRequest {
            mount_type: "bind".into(),
            service_type: String::new(),
            mount_path: "/data".into(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
            share_with_previews: false,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_mount_request_validate_empty_mount_path_fails() {
        let req = CreateMountRequest {
            mount_type: "bind".into(),
            service_type: "application".into(),
            mount_path: String::new(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
            share_with_previews: false,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_mount_request_validate_long_host_path_fails() {
        let long_path = "x".repeat(501);
        let req = CreateMountRequest {
            mount_type: "bind".into(),
            service_type: "application".into(),
            mount_path: "/data".into(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: Some(long_path),
            volume_name: None,
            file_path: None,
            content: None,
            share_with_previews: false,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_mount_request_validate_long_volume_name_fails() {
        let long_name = "v".repeat(256);
        let req = CreateMountRequest {
            mount_type: "volume".into(),
            service_type: "application".into(),
            mount_path: "/data".into(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: None,
            volume_name: Some(long_name),
            file_path: None,
            content: None,
            share_with_previews: false,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_mount_request_validate_long_file_path_fails() {
        let long_path = "f".repeat(501);
        let req = CreateMountRequest {
            mount_type: "file".into(),
            service_type: "application".into(),
            mount_path: "/data".into(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: None,
            volume_name: None,
            file_path: Some(long_path),
            content: None,
            share_with_previews: false,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_mount_request_validate_long_mount_path_fails() {
        let long_path = "m".repeat(501);
        let req = CreateMountRequest {
            mount_type: "bind".into(),
            service_type: "application".into(),
            mount_path: long_path,
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
            share_with_previews: false,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_mount_request_validate_empty_content_passes() {
        let req = CreateMountRequest {
            mount_type: "file".into(),
            service_type: "application".into(),
            mount_path: "/config.yml".into(),
            application_id: None,
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            engine_database_id: None,
            host_path: None,
            volume_name: None,
            file_path: Some("/config.yml".into()),
            content: Some(String::new()),
            share_with_previews: false,
        };
        assert!(req.validate().is_ok());
    }
}
