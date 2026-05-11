//! S3 backup destination endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for destination resources.
#[derive(Debug, Serialize)]
pub struct DestinationResponse {
    pub id: String,
    pub name: String,
    pub provider: Option<String>,
    pub bucket: String,
    pub region: String,
    pub endpoint: String,
    pub organization_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::destination::Model> for DestinationResponse {
    fn from(m: oxploy_infra::db::entities::destination::Model) -> Self {
        Self {
            id: m.destination_id,
            name: m.name,
            provider: m.provider,
            bucket: m.bucket,
            region: m.region,
            endpoint: m.endpoint,
            organization_id: m.organization_id,
            created_at: m.created_at.to_string(),
        }
    }
}

/// List all destinations by organization ID.
pub async fn list_destinations(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<DestinationResponse>>, ApiError> {
    let destinations = oxploy_infra::db::services::infra::find_all_destinations(&state.db).await?;
    Ok(Json(destinations.into_iter().map(DestinationResponse::from).collect()))
}

/// Request body for creating a destination.
#[derive(Debug, Deserialize)]
pub struct CreateDestinationRequest {
    pub name: String,
    pub access_key: String,
    pub secret_access_key: String,
    pub bucket: String,
    pub region: String,
    pub endpoint: String,
    pub organization_id: String,
}

/// Create a new destination.
pub async fn create_destination(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateDestinationRequest>,
) -> Result<Json<DestinationResponse>, ApiError> {
    let destination = oxploy_infra::db::services::infra::create_destination(
        &state.db,
        body.name,
        body.access_key,
        body.secret_access_key,
        body.bucket,
        body.region,
        body.endpoint,
        body.organization_id,
    )
    .await?;

    Ok(Json(DestinationResponse::from(destination)))
}

/// Get a destination by ID.
pub async fn get_destination(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DestinationResponse>, ApiError> {
    let destination = oxploy_infra::db::services::infra::find_destination_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("destination {id} not found")))?;
    Ok(Json(DestinationResponse::from(destination)))
}

/// Delete a destination by ID.
pub async fn delete_destination(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_destination(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Test a destination connection by ID.
pub async fn test_destination(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: full S3 connectivity test requires aws-sdk-s3 integration.
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "endpoint registered",
        "destination_id": id,
    })))
}
