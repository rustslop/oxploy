//! Volume backup configuration endpoints.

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
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for volume backup resources.
#[derive(Debug, Serialize)]
pub struct VolumeBackupResponse {
    pub id: String,
    pub name: String,
    pub volume_name: String,
    pub prefix: String,
    pub service_type: String,
    pub app_name: String,
    pub cron_expression: String,
    pub turn_off: bool,
    pub enabled: Option<bool>,
    pub application_id: Option<String>,
    pub destination_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::volume_backup::Model> for VolumeBackupResponse {
    fn from(m: oxploy_infra::db::entities::volume_backup::Model) -> Self {
        Self {
            id: m.volume_backup_id,
            name: m.name,
            volume_name: m.volume_name,
            prefix: m.prefix,
            service_type: format!("{:?}", m.service_type).to_lowercase(),
            app_name: m.app_name,
            cron_expression: m.cron_expression,
            turn_off: m.turn_off,
            enabled: m.enabled,
            application_id: m.application_id,
            destination_id: m.destination_id,
            created_at: m.created_at,
        }
    }
}

/// Scoping query for the volume-backups list (J-17, run 6).
///
/// `application_id` and `compose_id` scope the list to one parent service,
/// mirroring the domains list pattern; without filters the behavior is
/// unchanged.
#[derive(Debug, Deserialize)]
pub struct ListVolumeBackupsQuery {
    /// Scope to one application.
    pub application_id: Option<String>,
    /// Scope to one compose service.
    pub compose_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListVolumeBackupsQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// List volume backups, optionally scoped by application/compose.
#[instrument(skip_all)]
pub async fn list_volume_backups(
    auth: AuthUser,
    Query(query): Query<ListVolumeBackupsQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<VolumeBackupResponse>>, ApiError> {
    use oxploy_infra::db::entities::volume_backup;
    auth.require_permission(Action::Read, ResourceType::VolumeBackup)?;
    let params = query.pagination();
    let rows = if let Some(app_id) = query.application_id {
        volume_backup::Entity::find()
            .filter(volume_backup::Column::ApplicationId.eq(app_id))
            .all(&state.db)
            .await?
    } else if let Some(compose_id) = query.compose_id {
        volume_backup::Entity::find()
            .filter(volume_backup::Column::ComposeId.eq(compose_id))
            .all(&state.db)
            .await?
    } else {
        oxploy_infra::db::services::infra::paginate::<volume_backup::Entity>(
            &state.db,
            params.page as u64,
            params.limit(),
        )
        .await?
        .data
    };
    let total = rows.len();
    let items: Vec<VolumeBackupResponse> =
        rows.into_iter().map(VolumeBackupResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a volume backup.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateVolumeBackupRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub volume_name: String,
    #[garde(length(min = 1, max = 255))]
    pub prefix: String,
    #[garde(length(min = 1, max = 255))]
    pub service_type: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub cron_expression: String,
    #[garde(skip)]
    pub turn_off: Option<bool>,
    #[garde(length(min = 1, max = 255))]
    pub destination_id: String,
    #[garde(skip)]
    pub application_id: Option<String>,
}

/// Create a new volume backup.
#[instrument(skip_all)]
pub async fn create_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateVolumeBackupRequest>,
) -> Result<Json<VolumeBackupResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::VolumeBackup)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::ServiceType;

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

    let item = oxploy_infra::db::services::infra::create_volume_backup(
        &state.db,
        body.name,
        body.volume_name,
        body.prefix,
        service_type,
        body.app_name,
        body.cron_expression,
        body.turn_off.unwrap_or(false),
        body.destination_id,
        body.application_id,
    )
    .await?;
    Ok(Json(VolumeBackupResponse::from(item)))
}

/// Get a volume backup by ID.
#[instrument(skip_all)]
pub async fn get_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<VolumeBackupResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::VolumeBackup)?;
    let item = oxploy_infra::db::services::infra::find_volume_backup_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("volume_backup {id} not found")))?;
    Ok(Json(VolumeBackupResponse::from(item)))
}

/// Delete a volume backup by ID.
#[instrument(skip_all)]
pub async fn delete_volume_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::VolumeBackup)?;
    let res = oxploy_infra::db::services::infra::delete_volume_backup(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("volume backup {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------------------
    // VolumeBackupResponse (Serialize)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_volume_backup_response_serialize_full() {
        let resp = VolumeBackupResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            name: "daily-pg-backup".into(),
            volume_name: "pgdata".into(),
            prefix: "backups/pg".into(),
            service_type: "postgres".into(),
            app_name: "myapp".into(),
            cron_expression: "0 2 * * *".into(),
            turn_off: false,
            enabled: Some(true),
            application_id: Some("01JZZ0000000000000000001".into()),
            destination_id: "dest-abc".into(),
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize VolumeBackupResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["name"], "daily-pg-backup");
        assert_eq!(json["volume_name"], "pgdata");
        assert_eq!(json["prefix"], "backups/pg");
        assert_eq!(json["service_type"], "postgres");
        assert_eq!(json["app_name"], "myapp");
        assert_eq!(json["cron_expression"], "0 2 * * *");
        assert_eq!(json["turn_off"], false);
        assert_eq!(json["enabled"], true);
        assert_eq!(json["application_id"], "01JZZ0000000000000000001");
        assert_eq!(json["destination_id"], "dest-abc");
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_volume_backup_response_serialize_optionals_none() {
        let resp = VolumeBackupResponse {
            id: "01J0000000000000000000001".into(),
            name: "minimal-backup".into(),
            volume_name: "vol1".into(),
            prefix: "b".into(),
            service_type: "application".into(),
            app_name: "app1".into(),
            cron_expression: "0 * * * *".into(),
            turn_off: true,
            enabled: None,
            application_id: None,
            destination_id: "dest-xyz".into(),
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["enabled"], serde_json::Value::Null);
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["turn_off"], true);
    }

    #[test]
    fn test_volume_backup_response_serialize_turn_off_true() {
        let resp = VolumeBackupResponse {
            id: "01J0000000000000000000002".into(),
            name: "disabled".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "redis".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: true,
            enabled: Some(false),
            application_id: None,
            destination_id: "d".into(),
            created_at: "2025-02-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["turn_off"], true);
        assert_eq!(json["enabled"], false);
    }

    // ---------------------------------------------------------------------------
    // CreateVolumeBackupRequest (Deserialize + Validate)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_create_volume_backup_request_deserialize_minimal() {
        let raw = r#"{
            "name":"my-backup",
            "volume_name":"data-vol",
            "prefix":"backups",
            "service_type":"application",
            "app_name":"myapp",
            "cron_expression":"0 3 * * *",
            "destination_id":"dest-1"
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "my-backup");
        assert_eq!(req.volume_name, "data-vol");
        assert_eq!(req.prefix, "backups");
        assert_eq!(req.service_type, "application");
        assert_eq!(req.app_name, "myapp");
        assert_eq!(req.cron_expression, "0 3 * * *");
        assert!(req.turn_off.is_none());
        assert!(req.application_id.is_none());
        assert_eq!(req.destination_id, "dest-1");
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_all_fields() {
        let raw = r#"{
            "name":"full-backup",
            "volume_name":"pgdata",
            "prefix":"pg/backups",
            "service_type":"postgres",
            "app_name":"myapp",
            "cron_expression":"0 */6 * * *",
            "turn_off":true,
            "destination_id":"dest-2",
            "application_id":"app-id-1"
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "full-backup");
        assert_eq!(req.turn_off, Some(true));
        assert_eq!(req.application_id.as_deref(), Some("app-id-1"));
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_turn_off_false() {
        let raw = r#"{
            "name":"b","volume_name":"v","prefix":"p","service_type":"s","app_name":"a",
            "cron_expression":"* * * * *","turn_off":false,"destination_id":"d"
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.turn_off, Some(false));
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_null_optionals() {
        let raw = r#"{
            "name":"b","volume_name":"v","prefix":"p","service_type":"s","app_name":"a",
            "cron_expression":"* * * * *","turn_off":null,"destination_id":"d","application_id":null
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.turn_off.is_none());
        assert!(req.application_id.is_none());
    }

    #[test]
    fn test_create_volume_backup_request_validate_valid() {
        let req = CreateVolumeBackupRequest {
            name: "valid-backup".into(),
            volume_name: "vol".into(),
            prefix: "p".into(),
            service_type: "postgres".into(),
            app_name: "app".into(),
            cron_expression: "0 * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_name() {
        let req = CreateVolumeBackupRequest {
            name: String::new(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_volume_name() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: String::new(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_prefix() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: String::new(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_service_type() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: String::new(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_app_name() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: String::new(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_cron_expression() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: String::new(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_empty_destination_id() {
        let req = CreateVolumeBackupRequest {
            name: "n".into(),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: String::new(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_name_too_long() {
        let req = CreateVolumeBackupRequest {
            name: "a".repeat(256),
            volume_name: "v".into(),
            prefix: "p".into(),
            service_type: "s".into(),
            app_name: "a".into(),
            cron_expression: "* * * * *".into(),
            turn_off: None,
            destination_id: "d".into(),
            application_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_volume_backup_request_validate_all_fields_max_length() {
        let req = CreateVolumeBackupRequest {
            name: "a".repeat(255),
            volume_name: "b".repeat(255),
            prefix: "c".repeat(255),
            service_type: "d".repeat(255),
            app_name: "e".repeat(255),
            cron_expression: "f".repeat(255),
            turn_off: Some(true),
            destination_id: "g".repeat(255),
            application_id: Some("h".repeat(255)),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_extra_fields_ignored() {
        let raw = r#"{
            "name":"b","volume_name":"v","prefix":"p","service_type":"s","app_name":"a",
            "cron_expression":"* * * * *","destination_id":"d","unexpected":123
        }"#;
        let req: CreateVolumeBackupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "b");
    }

    #[test]
    fn test_create_volume_backup_request_deserialize_missing_required_rejects() {
        let raw = r#"{"name":"b"}"#;
        let result: Result<CreateVolumeBackupRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }
}
