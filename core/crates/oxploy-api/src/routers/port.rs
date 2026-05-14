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
