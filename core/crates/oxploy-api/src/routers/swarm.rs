//! Docker Swarm service management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::State, Json};
use serde::Serialize;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Swarm services response.
#[derive(Debug, Serialize)]
pub struct SwarmServicesResponse {
    pub status: String,
    pub message: String,
}

/// Swarm nodes response.
#[derive(Debug, Serialize)]
pub struct SwarmNodesResponse {
    pub status: String,
    pub message: String,
}

/// List Docker Swarm services.
pub async fn list_swarm_services(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<SwarmServicesResponse>, ApiError> {
    // Stub: full service listing requires bollard swarm integration.
    Ok(Json(SwarmServicesResponse {
        status: "ok".to_string(),
        message: "endpoint registered".to_string(),
    }))
}

/// List Docker Swarm nodes.
pub async fn list_swarm_nodes(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<SwarmNodesResponse>, ApiError> {
    // Stub: full node listing requires bollard swarm integration.
    Ok(Json(SwarmNodesResponse {
        status: "ok".to_string(),
        message: "endpoint registered".to_string(),
    }))
}

/// Request body for deploying a Swarm service.
#[derive(Debug, serde::Deserialize)]
pub struct DeploySwarmRequest {
    pub service_name: String,
    pub image: String,
}

/// Deploy a Docker Swarm service.
pub async fn deploy_swarm_service(
    _auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<DeploySwarmRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: full deploy logic requires bollard swarm integration.
    Ok(Json(serde_json::json!({"status": "ok", "message": "endpoint registered"})))
}
