//! Port publication configuration endpoints.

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

/// Response for port resources.
#[derive(Debug, Serialize)]
pub struct PortResponse {
    pub id: String,
    pub published_port: i32,
    pub target_port: i32,
    pub protocol: String,
    pub publish_mode: String,
    pub application_id: String,
}

impl From<oxploy_infra::db::entities::port::Model> for PortResponse {
    fn from(m: oxploy_infra::db::entities::port::Model) -> Self {
        Self {
            id: m.port_id,
            published_port: m.published_port,
            target_port: m.target_port,
            protocol: serde_json::to_string(&m.protocol).unwrap_or_default(),
            publish_mode: serde_json::to_string(&m.publish_mode).unwrap_or_default(),
            application_id: m.application_id,
        }
    }
}

/// List all ports.
#[instrument(skip_all)]
pub async fn list_ports(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PortResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::port::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<PortResponse> = result.data.into_iter().map(PortResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a port.
#[derive(Debug, Deserialize, Validate)]
pub struct CreatePortRequest {
    #[garde(range(min = 1, max = 65535))]
    pub published_port: i32,
    #[garde(range(min = 1, max = 65535))]
    pub target_port: i32,
    #[garde(skip)]
    pub protocol: Option<String>,
    #[garde(skip)]
    pub publish_mode: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub application_id: String,
}

/// Create a new port.
#[instrument(skip_all)]
pub async fn create_port(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePortRequest>,
) -> Result<Json<PortResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::{ProtocolType, PublishModeType};

    let protocol = match body.protocol.as_deref() {
        Some("udp") => ProtocolType::Udp,
        _ => ProtocolType::Tcp,
    };
    let publish_mode = match body.publish_mode.as_deref() {
        Some("host") => PublishModeType::Host,
        _ => PublishModeType::Ingress,
    };

    let item = oxploy_infra::db::services::infra::create_port(
        &state.db,
        body.published_port,
        body.target_port,
        protocol,
        publish_mode,
        body.application_id,
    )
    .await?;
    Ok(Json(PortResponse::from(item)))
}

/// Get a port by ID.
#[instrument(skip_all)]
pub async fn get_port(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PortResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = oxploy_infra::db::services::infra::find_port_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("port {id} not found")))?;
    Ok(Json(PortResponse::from(item)))
}

/// Delete a port by ID.
#[instrument(skip_all)]
pub async fn delete_port(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::infra::delete_port(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- PortResponse (Serialize) ----

    #[test]
    fn test_port_response_serialize_full() {
        let resp = PortResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            published_port: 8080,
            target_port: 80,
            protocol: r#""tcp""#.into(),
            publish_mode: r#""ingress""#.into(),
            application_id: "app-123".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize PortResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["published_port"], 8080);
        assert_eq!(json["target_port"], 80);
        assert_eq!(json["protocol"], r#""tcp""#);
        assert_eq!(json["publish_mode"], r#""ingress""#);
        assert_eq!(json["application_id"], "app-123");
    }

    #[test]
    fn test_port_response_serialize_udp() {
        let resp = PortResponse {
            id: "01J0000000000000000000001".into(),
            published_port: 51820,
            target_port: 51820,
            protocol: r#""udp""#.into(),
            publish_mode: r#""host""#.into(),
            application_id: "app-wg".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["published_port"], 51820);
        assert_eq!(json["protocol"], r#""udp""#);
        assert_eq!(json["publish_mode"], r#""host""#);
    }

    #[test]
    fn test_port_response_serialize_edge_ports() {
        let resp = PortResponse {
            id: "01J0000000000000000000002".into(),
            published_port: 1,
            target_port: 65535,
            protocol: r#""tcp""#.into(),
            publish_mode: r#""ingress""#.into(),
            application_id: "app-edge".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["published_port"], 1);
        assert_eq!(json["target_port"], 65535);
    }

    // ---- CreatePortRequest (Deserialize) ----

    #[test]
    fn test_create_port_request_deserialize_minimal() {
        let raw = r#"{
            "published_port":8080,
            "target_port":80,
            "application_id":"app-1"
        }"#;
        let req: CreatePortRequest = serde_json::from_str(raw).expect("deserialize minimal port");
        assert_eq!(req.published_port, 8080);
        assert_eq!(req.target_port, 80);
        assert!(req.protocol.is_none());
        assert!(req.publish_mode.is_none());
        assert_eq!(req.application_id, "app-1");
    }

    #[test]
    fn test_create_port_request_deserialize_full() {
        let raw = r#"{
            "published_port":3000,
            "target_port":3000,
            "protocol":"tcp",
            "publish_mode":"ingress",
            "application_id":"app-2"
        }"#;
        let req: CreatePortRequest = serde_json::from_str(raw).expect("deserialize full port");
        assert_eq!(req.published_port, 3000);
        assert_eq!(req.target_port, 3000);
        assert_eq!(req.protocol.as_deref(), Some("tcp"));
        assert_eq!(req.publish_mode.as_deref(), Some("ingress"));
    }

    #[test]
    fn test_create_port_request_deserialize_udp_host() {
        let raw = r#"{
            "published_port":51820,
            "target_port":51820,
            "protocol":"udp",
            "publish_mode":"host",
            "application_id":"wg-app"
        }"#;
        let req: CreatePortRequest = serde_json::from_str(raw).expect("deserialize udp host port");
        assert_eq!(req.protocol.as_deref(), Some("udp"));
        assert_eq!(req.publish_mode.as_deref(), Some("host"));
    }

    #[test]
    fn test_create_port_request_validate_valid() {
        let req = CreatePortRequest {
            published_port: 8080,
            target_port: 80,
            protocol: None,
            publish_mode: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_port_request_validate_valid_edge_ports() {
        let req = CreatePortRequest {
            published_port: 1,
            target_port: 65535,
            protocol: None,
            publish_mode: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_port_request_validate_published_port_zero_fails() {
        let req = CreatePortRequest {
            published_port: 0,
            target_port: 80,
            protocol: None,
            publish_mode: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_port_request_validate_published_port_too_high_fails() {
        let req = CreatePortRequest {
            published_port: 65536,
            target_port: 80,
            protocol: None,
            publish_mode: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_port_request_validate_target_port_zero_fails() {
        let req = CreatePortRequest {
            published_port: 8080,
            target_port: 0,
            protocol: None,
            publish_mode: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_port_request_validate_target_port_too_high_fails() {
        let req = CreatePortRequest {
            published_port: 8080,
            target_port: 65536,
            protocol: None,
            publish_mode: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_port_request_validate_negative_ports_fails() {
        let req = CreatePortRequest {
            published_port: -1,
            target_port: -1,
            protocol: None,
            publish_mode: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_port_request_validate_empty_application_id_fails() {
        let req = CreatePortRequest {
            published_port: 8080,
            target_port: 80,
            protocol: None,
            publish_mode: None,
            application_id: String::new(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_port_request_validate_long_application_id_fails() {
        let long_id = "a".repeat(256);
        let req = CreatePortRequest {
            published_port: 8080,
            target_port: 80,
            protocol: None,
            publish_mode: None,
            application_id: long_id,
        };
        assert!(req.validate().is_err());
    }
}
