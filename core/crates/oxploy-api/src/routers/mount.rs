//! Volume/file mount configuration endpoints.
//!
//! Maps to: dokploy/apps/dokploy/server/api/routers/mount.ts

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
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
use serde::{Deserialize, Serialize};
use tracing::instrument;

// ---------------------------------------------------------------------------
// Response / request types
// ---------------------------------------------------------------------------

/// Response for mount resources.
#[derive(Debug, Serialize)]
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
}

impl From<oxploy_infra::db::entities::mount::Model> for MountResponse {
    fn from(m: oxploy_infra::db::entities::mount::Model) -> Self {
        use serde_json::to_string;
        Self {
            id: m.mount_id,
            mount_type: to_string(&m.mount_type).unwrap_or_default(),
            host_path: m.host_path,
            volume_name: m.volume_name,
            file_path: m.file_path,
            content: m.content,
            service_type: to_string(&m.service_type).unwrap_or_default(),
            mount_path: m.mount_path,
            application_id: m.application_id,
            compose_id: m.compose_id,
            postgres_id: m.postgres_id,
            mysql_id: m.mysql_id,
            mariadb_id: m.mariadb_id,
            mongo_id: m.mongo_id,
            redis_id: m.redis_id,
            libsql_id: m.libsql_id,
        }
    }
}

/// Request body for creating a mount.
#[derive(Debug, Deserialize, Validate)]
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
    #[garde(length(max = 500))]
    pub host_path: Option<String>,
    #[garde(length(max = 255))]
    pub volume_name: Option<String>,
    #[garde(length(max = 500))]
    pub file_path: Option<String>,
    #[garde(skip)]
    pub content: Option<String>,
}

/// Request body for updating a mount.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateMountRequest {
    #[garde(length(min = 1, max = 255))]
    pub mount_type: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub service_type: Option<String>,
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
}

/// Query parameters for listing mounts with filtering.
#[derive(Debug, Deserialize)]
pub struct ListMountsQuery {
    pub application_id: Option<String>,
    pub service_type: Option<String>,
    pub service_id: Option<String>,
    pub mount_type: Option<String>,
    pub page: Option<usize>,
    pub per_page: Option<usize>,
}

/// Bulk create request body.
#[derive(Debug, Deserialize, Validate)]
pub struct BulkCreateMountsRequest {
    #[garde(length(min = 1, max = 100))]
    pub mounts: Vec<CreateMountRequest>,
}

/// Bulk delete request body.
#[derive(Debug, Deserialize, Validate)]
pub struct BulkDeleteMountsRequest {
    #[garde(length(min = 1, max = 100))]
    pub ids: Vec<String>,
}

// ---------------------------------------------------------------------------
// Helper: parse mount type from string
// ---------------------------------------------------------------------------

fn parse_mount_type(s: &str) -> MountType {
    match s {
        "bind" => MountType::Bind,
        "volume" => MountType::Volume,
        "tmpfs" => MountType::Tmpfs,
        _ => MountType::File,
    }
}

/// Parse service type from string.
fn parse_service_type(s: &str) -> ServiceType {
    match s {
        "application" => ServiceType::Application,
        "postgres" => ServiceType::Postgres,
        "mysql" => ServiceType::Mysql,
        "mariadb" => ServiceType::Mariadb,
        "mongo" => ServiceType::Mongo,
        "redis" => ServiceType::Redis,
        "compose" => ServiceType::Compose,
        "libsql" => ServiceType::Libsql,
        _ => ServiceType::Application,
    }
}

/// Build a `MountCreateInput` from a `CreateMountRequest`, resolving the
/// service ID to the correct FK column based on `service_type`.
fn build_mount_input(req: &CreateMountRequest) -> MountCreateInput {
    let service_type = parse_service_type(&req.service_type);
    MountCreateInput {
        mount_type: parse_mount_type(&req.mount_type),
        service_type,
        mount_path: req.mount_path.clone(),
        application_id: if matches!(service_type, ServiceType::Application) {
            req.application_id.clone()
        } else {
            None
        },
        compose_id: if matches!(service_type, ServiceType::Compose) {
            req.compose_id.clone()
        } else {
            None
        },
        postgres_id: if matches!(service_type, ServiceType::Postgres) {
            req.postgres_id.clone().or_else(|| req.application_id.clone())
        } else {
            None
        },
        mysql_id: if matches!(service_type, ServiceType::Mysql) {
            req.mysql_id.clone().or_else(|| req.application_id.clone())
        } else {
            None
        },
        mariadb_id: if matches!(service_type, ServiceType::Mariadb) {
            req.mariadb_id.clone().or_else(|| req.application_id.clone())
        } else {
            None
        },
        mongo_id: if matches!(service_type, ServiceType::Mongo) {
            req.mongo_id.clone().or_else(|| req.application_id.clone())
        } else {
            None
        },
        redis_id: if matches!(service_type, ServiceType::Redis) {
            req.redis_id.clone().or_else(|| req.application_id.clone())
        } else {
            None
        },
        libsql_id: if matches!(service_type, ServiceType::Libsql) {
            req.libsql_id.clone().or_else(|| req.application_id.clone())
        } else {
            None
        },
        host_path: req.host_path.clone(),
        volume_name: req.volume_name.clone(),
        file_path: req.file_path.clone(),
        content: req.content.clone(),
    }
}

// ---------------------------------------------------------------------------
// Route handlers
// ---------------------------------------------------------------------------

/// List all mounts (paginated).
#[instrument(skip_all)]
pub async fn list_mounts(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::mount::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<MountResponse> = result.data.into_iter().map(MountResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Create a new mount.
#[instrument(skip_all)]
pub async fn create_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateMountRequest>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;

    let item = oxploy_infra::db::services::infra::create_mount_for_service(
        &state.db,
        build_mount_input(&body),
    )
    .await?;
    Ok(Json(MountResponse::from(item)))
}

/// Get a mount by ID.
#[instrument(skip_all)]
pub async fn get_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = oxploy_infra::db::services::infra::find_mount_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mount {id} not found")))?;
    Ok(Json(MountResponse::from(item)))
}

/// Update a mount by ID.
#[instrument(skip_all)]
pub async fn update_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateMountRequest>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;

    let mt = body.mount_type.as_deref().map(parse_mount_type);
    let st = body.service_type.as_deref().map(parse_service_type);

    let updated = oxploy_infra::db::services::infra::update_mount(
        &state.db,
        &id,
        mt,
        body.host_path,
        body.volume_name,
        body.file_path,
        body.content,
        body.mount_path,
        st,
    )
    .await?;
    Ok(Json(MountResponse::from(updated)))
}

/// Delete a mount by ID.
#[instrument(skip_all)]
pub async fn delete_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::infra::delete_mount(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// List mounts with optional application/service/mount-type filter.
///
/// Supports filtering by:
/// - `application_id` — mounts for a specific application
/// - `service_id` + `service_type` — mounts for any service type
/// - `mount_type` — further filter results by mount type (bind, volume, file, tmpfs)
#[instrument(skip_all)]
pub async fn list_mounts_filtered(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListMountsQuery>,
) -> Result<Json<PaginatedResponse<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let params = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };

    let filter_mt = query.mount_type.as_deref().map(parse_mount_type);

    // If service_id + service_type are provided, use the cross-service lookup
    if let (Some(ref sid), Some(ref st)) = (query.service_id, query.service_type) {
        let st_enum = parse_service_type(st);
        let mounts = oxploy_infra::db::services::infra::find_mounts_by_service_filtered(
            &state.db,
            sid,
            st_enum,
            filter_mt,
        )
        .await?;
        let items: Vec<MountResponse> = mounts.into_iter().map(MountResponse::from).collect();
        let total = items.len();
        return Ok(Json(PaginatedResponse::from_slice(items, &params, total)));
    }

    // If application_id is provided, use the application-specific lookup
    if let Some(app_id) = query.application_id {
        let mut mounts =
            oxploy_infra::db::services::infra::find_mounts_by_application(&state.db, &app_id)
                .await?;
        if let Some(mt) = filter_mt {
            mounts.retain(|m| m.mount_type == mt);
        }
        let items: Vec<MountResponse> = mounts.into_iter().map(MountResponse::from).collect();
        let total = items.len();
        return Ok(Json(PaginatedResponse::from_slice(items, &params, total)));
    }

    // Unfiltered: paginate all
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::mount::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let mut items: Vec<MountResponse> = result.data.into_iter().map(MountResponse::from).collect();
    if let Some(mt) = filter_mt {
        items.retain(|m| {
            // The mount_type field is a JSON-serialized string like "\"bind\""
            matches!(
                m.mount_type.as_str(),
                s if serde_json::from_str::<MountType>(s).map_or(false, |parsed| parsed == mt)
            )
        });
    }
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// List named (non-file) mounts for a specific application.
#[instrument(skip_all)]
pub async fn list_named_by_app(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(app_id): Path<String>,
) -> Result<Json<Vec<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let mounts =
        oxploy_infra::db::services::infra::find_mounts_by_application(&state.db, &app_id).await?;
    let named: Vec<MountResponse> = mounts
        .into_iter()
        .filter(|m| {
            !matches!(
                m.mount_type,
                oxploy_infra::db::entities::enums::MountType::File
            )
        })
        .map(MountResponse::from)
        .collect();
    Ok(Json(named))
}

/// List mounts for a specific service by service type.
///
/// Maps to: dokploy `mount.listByServiceId` tRPC procedure
#[instrument(skip_all)]
pub async fn list_by_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((service_type, service_id)): Path<(String, String)>,
) -> Result<Json<Vec<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let st = parse_service_type(&service_type);
    let mounts =
        oxploy_infra::db::services::infra::find_mounts_by_service(&state.db, &service_id, st)
            .await?;
    Ok(Json(mounts.into_iter().map(MountResponse::from).collect()))
}

/// Bulk-create multiple mounts in a single transaction.
#[instrument(skip_all)]
pub async fn bulk_create_mounts(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<BulkCreateMountsRequest>,
) -> Result<Json<Vec<MountResponse>>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;

    let inputs: Vec<MountCreateInput> = body.mounts.iter().map(build_mount_input).collect();
    let created = oxploy_infra::db::services::infra::bulk_create_mounts(&state.db, inputs).await?;
    Ok(Json(created.into_iter().map(MountResponse::from).collect()))
}

/// Bulk-delete multiple mounts by their IDs in a single transaction.
#[instrument(skip_all)]
pub async fn bulk_delete_mounts(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<BulkDeleteMountsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    body.validate()?;

    let ids: Vec<&str> = body.ids.iter().map(String::as_str).collect();
    let result = oxploy_infra::db::services::infra::bulk_delete_mounts(&state.db, &ids).await?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "deleted": result.rows_affected,
    })))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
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
            postgres_id: Some("pg-789".into()),
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["mount_type"], r#""volume""#);
        assert_eq!(json["volume_name"], "my-volume");
        assert_eq!(json["service_type"], r#""postgres""#);
        assert_eq!(json["compose_id"], "compose-456");
        assert_eq!(json["postgres_id"], "pg-789");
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
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["mount_type"], r#""file""#);
        assert_eq!(json["file_path"], "/etc/nginx/nginx.conf");
        assert_eq!(json["content"], "server { listen 80; }");
    }

    #[test]
    fn test_mount_response_serialize_tmpfs_type() {
        let resp = MountResponse {
            id: "01J00000000000000000000AB".into(),
            mount_type: r#""tmpfs""#.into(),
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
            service_type: r#""application""#.into(),
            mount_path: "/dev/shm".into(),
            application_id: Some("app-tmpfs".into()),
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
        };
        let json = serde_json::to_value(&resp).expect("serialize tmpfs");
        assert_eq!(json["mount_type"], r#""tmpfs""#);
        assert_eq!(json["mount_path"], "/dev/shm");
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
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["host_path"], serde_json::Value::Null);
        assert_eq!(json["volume_name"], serde_json::Value::Null);
        assert_eq!(json["file_path"], serde_json::Value::Null);
        assert_eq!(json["content"], serde_json::Value::Null);
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["compose_id"], serde_json::Value::Null);
        assert_eq!(json["postgres_id"], serde_json::Value::Null);
        assert_eq!(json["mysql_id"], serde_json::Value::Null);
        assert_eq!(json["mariadb_id"], serde_json::Value::Null);
        assert_eq!(json["mongo_id"], serde_json::Value::Null);
        assert_eq!(json["redis_id"], serde_json::Value::Null);
        assert_eq!(json["libsql_id"], serde_json::Value::Null);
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
        assert!(req.postgres_id.is_none());
        assert!(req.mysql_id.is_none());
        assert!(req.mariadb_id.is_none());
        assert!(req.mongo_id.is_none());
        assert!(req.redis_id.is_none());
        assert!(req.libsql_id.is_none());
    }

    #[test]
    fn test_create_mount_request_deserialize_volume() {
        let raw = r#"{
            "mount_type":"volume",
            "service_type":"postgres",
            "mount_path":"/var/lib/postgresql/data",
            "volume_name":"pg-data",
            "postgres_id":"pg-1"
        }"#;
        let req: CreateMountRequest = serde_json::from_str(raw).expect("deserialize volume mount");
        assert_eq!(req.mount_type, "volume");
        assert_eq!(req.service_type, "postgres");
        assert_eq!(req.volume_name.as_deref(), Some("pg-data"));
        assert_eq!(req.postgres_id.as_deref(), Some("pg-1"));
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
    fn test_create_mount_request_deserialize_tmpfs() {
        let raw = r#"{
            "mount_type":"tmpfs",
            "service_type":"application",
            "mount_path":"/dev/shm"
        }"#;
        let req: CreateMountRequest = serde_json::from_str(raw).expect("deserialize tmpfs mount");
        assert_eq!(req.mount_type, "tmpfs");
        assert_eq!(req.service_type, "application");
        assert_eq!(req.mount_path, "/dev/shm");
    }

    #[test]
    fn test_create_mount_request_deserialize_all_service_types() {
        for stype in &[
            "application",
            "postgres",
            "mysql",
            "mariadb",
            "mongo",
            "redis",
            "compose",
            "libsql",
        ] {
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
            host_path: Some("/host/data".into()),
            volume_name: None,
            file_path: None,
            content: None,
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
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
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
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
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
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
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
            host_path: Some(long_path),
            volume_name: None,
            file_path: None,
            content: None,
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
            host_path: None,
            volume_name: Some(long_name),
            file_path: None,
            content: None,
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
            host_path: None,
            volume_name: None,
            file_path: Some(long_path),
            content: None,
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
            host_path: None,
            volume_name: None,
            file_path: None,
            content: None,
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
            host_path: None,
            volume_name: None,
            file_path: Some("/config.yml".into()),
            content: Some(String::new()),
        };
        assert!(req.validate().is_ok());
    }

    // ---- Helpers ----

    #[test]
    fn test_parse_mount_type_all_variants() {
        assert!(matches!(parse_mount_type("bind"), MountType::Bind));
        assert!(matches!(parse_mount_type("volume"), MountType::Volume));
        assert!(matches!(parse_mount_type("file"), MountType::File));
        assert!(matches!(parse_mount_type("tmpfs"), MountType::Tmpfs));
        // unknown defaults to File
        assert!(matches!(parse_mount_type("unknown"), MountType::File));
    }

    #[test]
    fn test_parse_service_type_all_variants() {
        assert!(matches!(parse_service_type("application"), ServiceType::Application));
        assert!(matches!(parse_service_type("postgres"), ServiceType::Postgres));
        assert!(matches!(parse_service_type("mysql"), ServiceType::Mysql));
        assert!(matches!(parse_service_type("mariadb"), ServiceType::Mariadb));
        assert!(matches!(parse_service_type("mongo"), ServiceType::Mongo));
        assert!(matches!(parse_service_type("redis"), ServiceType::Redis));
        assert!(matches!(parse_service_type("compose"), ServiceType::Compose));
        assert!(matches!(parse_service_type("libsql"), ServiceType::Libsql));
        // unknown defaults to Application
        assert!(matches!(parse_service_type("unknown"), ServiceType::Application));
    }

    #[test]
    fn test_build_mount_input_application() {
        let req = CreateMountRequest {
            mount_type: "bind".into(),
            service_type: "application".into(),
            mount_path: "/data".into(),
            application_id: Some("app-1".into()),
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            host_path: Some("/host".into()),
            volume_name: None,
            file_path: None,
            content: None,
        };
        let input = build_mount_input(&req);
        assert_eq!(input.application_id.as_deref(), Some("app-1"));
        assert!(input.compose_id.is_none());
        assert!(input.postgres_id.is_none());
    }

    #[test]
    fn test_build_mount_input_postgres_uses_postgres_id() {
        let req = CreateMountRequest {
            mount_type: "volume".into(),
            service_type: "postgres".into(),
            mount_path: "/pgdata".into(),
            application_id: None,
            compose_id: None,
            postgres_id: Some("pg-42".into()),
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            host_path: None,
            volume_name: Some("pg-vol".into()),
            file_path: None,
            content: None,
        };
        let input = build_mount_input(&req);
        assert_eq!(input.postgres_id.as_deref(), Some("pg-42"));
        assert!(input.application_id.is_none());
        assert!(input.mysql_id.is_none());
    }

    #[test]
    fn test_build_mount_input_postgres_falls_back_to_application_id() {
        let req = CreateMountRequest {
            mount_type: "volume".into(),
            service_type: "postgres".into(),
            mount_path: "/pgdata".into(),
            application_id: Some("svc-id".into()),
            compose_id: None,
            postgres_id: None,
            mysql_id: None,
            mariadb_id: None,
            mongo_id: None,
            redis_id: None,
            libsql_id: None,
            host_path: None,
            volume_name: Some("pg-vol".into()),
            file_path: None,
            content: None,
        };
        let input = build_mount_input(&req);
        assert_eq!(input.postgres_id.as_deref(), Some("svc-id"));
    }

    #[test]
    fn test_build_mount_input_all_database_types() {
        for (st, field_name) in [
            ("postgres", "postgres_id"),
            ("mysql", "mysql_id"),
            ("mariadb", "mariadb_id"),
            ("mongo", "mongo_id"),
            ("redis", "redis_id"),
            ("libsql", "libsql_id"),
        ] {
            let req = CreateMountRequest {
                mount_type: "volume".into(),
                service_type: st.into(),
                mount_path: "/data".into(),
                application_id: Some("fallback".into()),
                compose_id: None,
                postgres_id: None,
                mysql_id: None,
                mariadb_id: None,
                mongo_id: None,
                redis_id: None,
                libsql_id: None,
                host_path: None,
                volume_name: Some("vol".into()),
                file_path: None,
                content: None,
            };
            let input = build_mount_input(&req);
            // For database service types, the fallback to application_id should be used
            let has_fallback = match field_name {
                "postgres_id" => input.postgres_id.as_deref() == Some("fallback"),
                "mysql_id" => input.mysql_id.as_deref() == Some("fallback"),
                "mariadb_id" => input.mariadb_id.as_deref() == Some("fallback"),
                "mongo_id" => input.mongo_id.as_deref() == Some("fallback"),
                "redis_id" => input.redis_id.as_deref() == Some("fallback"),
                "libsql_id" => input.libsql_id.as_deref() == Some("fallback"),
                _ => false,
            };
            assert!(has_fallback, "expected {field_name} to be set from fallback for service_type={st}");
            assert!(input.application_id.is_none(), "application_id should be None for non-application service");
        }
    }

    // ---- BulkCreateMountsRequest ----

    #[test]
    fn test_bulk_create_mounts_request_deserialize() {
        let raw = r#"{
            "mounts": [
                {"mount_type":"bind","service_type":"application","mount_path":"/a","host_path":"/ha"},
                {"mount_type":"volume","service_type":"postgres","mount_path":"/b","volume_name":"vb","postgres_id":"pg-1"}
            ]
        }"#;
        let req: BulkCreateMountsRequest =
            serde_json::from_str(raw).expect("deserialize bulk create");
        assert_eq!(req.mounts.len(), 2);
        assert_eq!(req.mounts[0].mount_type, "bind");
        assert_eq!(req.mounts[1].mount_type, "volume");
    }

    #[test]
    fn test_bulk_create_mounts_request_validate_empty_list_fails() {
        let req = BulkCreateMountsRequest { mounts: vec![] };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_bulk_create_mounts_request_validate_too_many_fails() {
        let mounts: Vec<CreateMountRequest> = (0..101)
            .map(|_| CreateMountRequest {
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
                host_path: None,
                volume_name: None,
                file_path: None,
                content: None,
            })
            .collect();
        let req = BulkCreateMountsRequest { mounts };
        assert!(req.validate().is_err());
    }

    // ---- BulkDeleteMountsRequest ----

    #[test]
    fn test_bulk_delete_mounts_request_deserialize() {
        let raw = r#"{"ids":["id-1","id-2","id-3"]}"#;
        let req: BulkDeleteMountsRequest =
            serde_json::from_str(raw).expect("deserialize bulk delete");
        assert_eq!(req.ids.len(), 3);
    }

    #[test]
    fn test_bulk_delete_mounts_request_validate_empty_fails() {
        let req = BulkDeleteMountsRequest { ids: vec![] };
        assert!(req.validate().is_err());
    }

    // ---- ListMountsQuery ----

    #[test]
    fn test_list_mounts_query_deserialize_with_all_filters() {
        let raw = r#"{
            "application_id":"app-1",
            "service_type":"postgres",
            "service_id":"pg-1",
            "mount_type":"volume",
            "page":2,
            "per_page":10
        }"#;
        let query: ListMountsQuery = serde_json::from_str(raw).expect("deserialize query");
        assert_eq!(query.application_id.as_deref(), Some("app-1"));
        assert_eq!(query.service_type.as_deref(), Some("postgres"));
        assert_eq!(query.service_id.as_deref(), Some("pg-1"));
        assert_eq!(query.mount_type.as_deref(), Some("volume"));
        assert_eq!(query.page, Some(2));
        assert_eq!(query.per_page, Some(10));
    }

    #[test]
    fn test_list_mounts_query_deserialize_minimal() {
        let raw = "{}";
        let query: ListMountsQuery = serde_json::from_str(raw).expect("deserialize empty query");
        assert!(query.application_id.is_none());
        assert!(query.service_type.is_none());
        assert!(query.service_id.is_none());
        assert!(query.mount_type.is_none());
    }
}
