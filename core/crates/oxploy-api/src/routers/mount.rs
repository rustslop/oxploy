//! Volume/file mount configuration endpoints.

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
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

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
        }
    }
}

/// Scoping query for the mounts list (J-17, run 6): `application_id` and
/// `compose_id` scope the list to one parent service, mirroring the domains
/// list pattern; without filters the behavior is unchanged.
#[derive(Debug, Deserialize)]
pub struct ListMountsQuery {
    /// Scope to one application.
    pub application_id: Option<String>,
    /// Scope to one compose service.
    pub compose_id: Option<String>,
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

/// List mounts, optionally scoped by application/compose.
#[instrument(skip_all)]
pub async fn list_mounts(
    auth: AuthUser,
    Query(query): Query<ListMountsQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let params = query.pagination();
    let rows =
        if let Some(app_id) = query.application_id {
            oxploy_infra::db::entities::mount::Entity::find()
                .filter(oxploy_infra::db::entities::mount::Column::ApplicationId.eq(app_id))
                .all(&state.db)
                .await?
        } else if let Some(compose_id) = query.compose_id {
            oxploy_infra::db::entities::mount::Entity::find()
                .filter(oxploy_infra::db::entities::mount::Column::ComposeId.eq(compose_id))
                .all(&state.db)
                .await?
        } else {
            oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::mount::Entity,
        >(&state.db, params.page as u64, params.limit())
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
    #[garde(length(max = 500))]
    pub host_path: Option<String>,
    #[garde(length(max = 255))]
    pub volume_name: Option<String>,
    #[garde(length(max = 500))]
    pub file_path: Option<String>,
    #[garde(skip)]
    pub content: Option<String>,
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
    use oxploy_infra::db::entities::enums::{MountType, ServiceType};

    let mount_type = match body.mount_type.as_str() {
        "bind" => MountType::Bind,
        "volume" => MountType::Volume,
        _ => MountType::File,
    };
    let service_type = match body.service_type.as_str() {
        "application" => ServiceType::Application,
        "postgres" => ServiceType::Postgres,
        "mysql" => ServiceType::Mysql,
        "mariadb" => ServiceType::Mariadb,
        "mongo" => ServiceType::Mongo,
        "redis" => ServiceType::Redis,
        "compose" => ServiceType::Compose,
        _ => ServiceType::Application,
    };

    let item = oxploy_infra::db::services::infra::create_mount(
        &state.db,
        mount_type,
        service_type,
        body.mount_path,
        body.application_id,
        body.compose_id,
        body.host_path,
        body.volume_name,
        body.file_path,
        body.content,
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

/// Request body for updating a mount (apps-builds task 10 — edit without
/// delete/recreate; upstream routers/mount.ts:138).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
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
}

/// Update a mount by ID. The Swarm service re-applies mounts on the next
/// deploy/redeploy.
#[instrument(skip_all)]
pub async fn update_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateMountRequest>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;

    let existing = oxploy_infra::db::services::infra::find_mount_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mount {id} not found")))?;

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

    use sea_orm::ActiveModelTrait;
    let updated = active.update(&state.db).await?;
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
    let res = oxploy_infra::db::services::infra::delete_mount(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("mount {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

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
            host_path: None,
            volume_name: None,
            file_path: Some("/config.yml".into()),
            content: Some(String::new()),
        };
        assert!(req.validate().is_ok());
    }
}
