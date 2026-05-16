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
            mount_type: serde_json::to_string(&m.mount_type).unwrap_or_default(),
            host_path: m.host_path,
            volume_name: m.volume_name,
            file_path: m.file_path,
            content: m.content,
            service_type: serde_json::to_string(&m.service_type).unwrap_or_default(),
            mount_path: m.mount_path,
            application_id: m.application_id,
            compose_id: m.compose_id,
        }
    }
}

/// List all mounts.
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
    let existing = oxploy_infra::db::services::infra::find_mount_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mount {id} not found")))?;

    use oxploy_infra::db::entities::enums::{MountType, ServiceType};
    use sea_orm::{ActiveModelTrait, Set};

    let mut active: oxploy_infra::db::entities::mount::ActiveModel = existing.into();
    if let Some(ref mt) = body.mount_type {
        active.mount_type = Set(match mt.as_str() {
            "bind" => MountType::Bind,
            "volume" => MountType::Volume,
            _ => MountType::File,
        });
    }
    if let Some(ref st) = body.service_type {
        active.service_type = Set(match st.as_str() {
            "application" => ServiceType::Application,
            "postgres" => ServiceType::Postgres,
            "mysql" => ServiceType::Mysql,
            "mariadb" => ServiceType::Mariadb,
            "mongo" => ServiceType::Mongo,
            "redis" => ServiceType::Redis,
            "compose" => ServiceType::Compose,
            _ => ServiceType::Application,
        });
    }
    if let Some(mount_path) = body.mount_path {
        active.mount_path = Set(mount_path);
    }
    if let Some(host_path) = body.host_path {
        active.host_path = Set(Some(host_path));
    }
    if let Some(volume_name) = body.volume_name {
        active.volume_name = Set(Some(volume_name));
    }
    if let Some(file_path) = body.file_path {
        active.file_path = Set(Some(file_path));
    }
    if let Some(content) = body.content {
        active.content = Set(Some(content));
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(MountResponse::from(updated)))
}

/// Query parameters for listing mounts by application.
#[derive(Debug, Deserialize)]
pub struct ListMountsQuery {
    pub application_id: Option<String>,
    pub page: Option<usize>,
    pub per_page: Option<usize>,
}

/// List mounts with optional application filter.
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

    if let Some(app_id) = query.application_id {
        let mounts =
            oxploy_infra::db::services::infra::find_mounts_by_application(&state.db, &app_id)
                .await?;
        let items: Vec<MountResponse> = mounts.into_iter().map(MountResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::mount::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        let items: Vec<MountResponse> = result.data.into_iter().map(MountResponse::from).collect();
        Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
    }
}

/// List named mounts for a specific application (volume and bind mounts, not file mounts).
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

/// List mounts for a specific compose service.
///
/// Accepts a service ID (compose_id) and returns all mounts linked to that compose.
#[instrument(skip_all)]
pub async fn list_by_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(service_id): Path<String>,
) -> Result<Json<Vec<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let mounts = oxploy_infra::db::entities::mount::Entity::find()
        .filter(oxploy_infra::db::entities::mount::Column::ComposeId.eq(service_id))
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list mounts by service: {e}")))?;
    Ok(Json(mounts.into_iter().map(MountResponse::from).collect()))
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
