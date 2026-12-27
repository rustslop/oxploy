//! Port publication configuration endpoints.

#![allow(missing_docs)]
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

/// Response for port resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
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
            protocol: format!("{:?}", m.protocol).to_lowercase(),
            publish_mode: format!("{:?}", m.publish_mode).to_lowercase(),
            application_id: m.application_id,
        }
    }
}

/// Scoping query for the ports list (J-17, run 6): `application_id` scopes
/// the list to one application; without it the behavior is unchanged.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListPortsQuery {
    /// Scope to one application.
    pub application_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListPortsQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// List ports, optionally scoped by application.
async fn port_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<oxploy_infra::db::entities::port::Model, ApiError> {
    let missing = || ApiError::NotFound(format!("port {id} not found"));
    let row =
        oxploy_infra::db::services::infra::find_port_by_id(db, id).await?.ok_or_else(missing)?;
    super::ownership::application(auth, db, &row.application_id, action).await.map_err(
        |error| match error {
            ApiError::NotFound(_) => missing(),
            other => other,
        },
    )?;
    Ok(row)
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ports",
    operation_id = "port_list_ports",
    tag = "port",
    params(ListPortsQuery),
    responses((status = OK, body = PaginatedResponse<PortResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_ports(
    auth: AuthUser,
    Query(query): Query<ListPortsQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PortResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let params = query.pagination();
    if let Some(app_id) = query.application_id.as_deref() {
        super::ownership::application(&auth, &state.db, app_id, Action::Read).await?;
    }
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    let rows = if let Some(app_id) = query.application_id {
        oxploy_infra::db::entities::port::Entity::find()
            .filter(oxploy_infra::db::entities::port::Column::ApplicationId.eq(app_id))
            .all(&state.db)
            .await?
    } else if !visible.unrestricted() {
        oxploy_infra::db::entities::port::Entity::find()
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|row| visible.service(&row.application_id))
            .collect()
    } else {
        oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::port::Entity>(
            &state.db,
            params.page as u64,
            params.limit(),
        )
        .await?
        .data
    };
    let total = rows.len();
    let items: Vec<PortResponse> = rows.into_iter().map(PortResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a port.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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

/// Parse the protocol wire value strictly (defer #9).
///
/// # Errors
///
/// [`ApiError::Validation`] (422 RFC 9457) on any value outside {tcp, udp}.
fn parse_protocol(
    value: &str,
) -> Result<oxploy_infra::db::entities::enums::ProtocolType, ApiError> {
    use oxploy_infra::db::entities::enums::ProtocolType;
    match value {
        "tcp" => Ok(ProtocolType::Tcp),
        "udp" => Ok(ProtocolType::Udp),
        other => Err(ApiError::Validation {
            fields: [(
                "protocol".to_owned(),
                vec![format!("unknown protocol '{other}' (accepted: tcp, udp)")],
            )]
            .into(),
        }),
    }
}

/// Parse the publish-mode wire value strictly (defer #9).
///
/// # Errors
///
/// [`ApiError::Validation`] (422 RFC 9457) on any value outside {ingress, host}.
fn parse_publish_mode(
    value: &str,
) -> Result<oxploy_infra::db::entities::enums::PublishModeType, ApiError> {
    use oxploy_infra::db::entities::enums::PublishModeType;
    match value {
        "ingress" => Ok(PublishModeType::Ingress),
        "host" => Ok(PublishModeType::Host),
        other => Err(ApiError::Validation {
            fields: [(
                "publish_mode".to_owned(),
                vec![format!("unknown publish mode '{other}' (accepted: ingress, host)")],
            )]
            .into(),
        }),
    }
}

/// Create a new port.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/ports",
    operation_id = "port_create_port",
    tag = "port",
    request_body = CreatePortRequest,
    responses((status = OK, body = PortResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_port(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePortRequest>,
) -> Result<Json<PortResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;

    // Strict wire enums (defer #9): unknown values are rejected instead of
    // silently coerced to tcp/ingress.
    let protocol = parse_protocol(body.protocol.as_deref().unwrap_or("tcp"))?;
    let publish_mode = parse_publish_mode(body.publish_mode.as_deref().unwrap_or("ingress"))?;

    super::ownership::application(&auth, &state.db, &body.application_id, Action::Create).await?;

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
#[utoipa::path(
    get,
    path = "/ports/{id}",
    operation_id = "port_get_port",
    tag = "port",
    params(("id" = String, Path)),
    responses((status = OK, body = PortResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_port(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PortResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = port_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(PortResponse::from(item)))
}

/// Request body for updating a port (apps-builds task 10 — edit without
/// delete/recreate; upstream routers/port.ts:87).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdatePortRequest {
    #[garde(range(min = 1, max = 65535))]
    pub published_port: Option<i32>,
    #[garde(range(min = 1, max = 65535))]
    pub target_port: Option<i32>,
    #[garde(skip)]
    pub protocol: Option<String>,
    #[garde(skip)]
    pub publish_mode: Option<String>,
}

/// Update a port by ID. The Swarm service re-applies the published ports on
/// the next deploy/redeploy.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/ports/{id}",
    operation_id = "port_update_port",
    tag = "port",
    params(("id" = String, Path)),
    request_body = UpdatePortRequest,
    responses((status = OK, body = PortResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_port(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePortRequest>,
) -> Result<Json<PortResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;

    let existing = port_for(&auth, &state.db, &id, Action::Update).await?;

    let mut active: oxploy_infra::db::entities::port::ActiveModel = existing.into();
    if let Some(v) = body.published_port {
        active.published_port = Set(v);
    }
    if let Some(v) = body.target_port {
        active.target_port = Set(v);
    }
    if let Some(ref protocol) = body.protocol {
        active.protocol = Set(parse_protocol(protocol)?);
    }
    if let Some(ref mode) = body.publish_mode {
        active.publish_mode = Set(parse_publish_mode(mode)?);
    }

    use sea_orm::ActiveModelTrait;
    let updated = active.update(&state.db).await?;
    Ok(Json(PortResponse::from(updated)))
}

/// Delete a port by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/ports/{id}",
    operation_id = "port_delete_port",
    tag = "port",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_port(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    port_for(&auth, &state.db, &id, Action::Delete).await?;
    let res = oxploy_infra::db::services::infra::delete_port(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("port {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

#[cfg(test)]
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

    // ---- UpdatePortRequest (Deserialize + Validate) ----

    #[test]
    fn test_update_port_request_partial_and_full() {
        let raw = r#"{"published_port":9090}"#;
        let req: UpdatePortRequest = serde_json::from_str(raw).expect("partial update");
        assert_eq!(req.published_port, Some(9090));
        assert!(req.target_port.is_none());

        let raw =
            r#"{"published_port":8080,"target_port":80,"protocol":"udp","publish_mode":"host"}"#;
        let req: UpdatePortRequest = serde_json::from_str(raw).expect("full update");
        assert_eq!(req.protocol.as_deref(), Some("udp"));
        assert_eq!(req.publish_mode.as_deref(), Some("host"));
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_port_request_invalid_port_fails_validation() {
        let req = UpdatePortRequest {
            published_port: Some(0),
            target_port: None,
            protocol: None,
            publish_mode: None,
        };
        assert!(req.validate().is_err());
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

    // ---- strict wire enums (defer #9) ----

    #[test]
    fn parse_protocol_accepts_tcp_udp_only() {
        assert!(parse_protocol("tcp").is_ok());
        assert!(parse_protocol("udp").is_ok());
        assert!(parse_protocol("sctp").is_err());
        assert!(parse_protocol("").is_err());
        assert!(parse_protocol("TCP").is_err());
    }

    #[test]
    fn parse_publish_mode_accepts_ingress_host_only() {
        assert!(parse_publish_mode("ingress").is_ok());
        assert!(parse_publish_mode("host").is_ok());
        assert!(parse_publish_mode("Host").is_err());
        assert!(parse_publish_mode("none").is_err());
    }
}
