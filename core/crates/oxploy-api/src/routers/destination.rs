//! S3 backup destination endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use crate::crypto;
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
#[instrument(skip_all)]
pub async fn list_destinations(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<DestinationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Destination)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::destination::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<DestinationResponse> =
        result.data.into_iter().map(DestinationResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a destination.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateDestinationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub access_key: String,
    #[garde(length(min = 1, max = 255))]
    pub secret_access_key: String,
    #[garde(length(min = 1, max = 255))]
    pub bucket: String,
    #[garde(length(min = 1, max = 255))]
    pub region: String,
    #[garde(length(min = 1, max = 1000))]
    pub endpoint: String,
    #[garde(skip)]
    pub organization_id: String,
}

/// Create a new destination.
#[instrument(skip_all)]
pub async fn create_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateDestinationRequest>,
) -> Result<Json<DestinationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Destination)?;
    body.validate()?;
    let enc_access_key = crypto::encrypt_value(state.encryption_key.as_deref(), &body.access_key)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let enc_secret =
        crypto::encrypt_value(state.encryption_key.as_deref(), &body.secret_access_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let destination = oxploy_infra::db::services::infra::create_destination(
        &state.db,
        body.name,
        enc_access_key,
        enc_secret,
        body.bucket,
        body.region,
        body.endpoint,
        body.organization_id,
    )
    .await?;

    Ok(Json(DestinationResponse::from(destination)))
}

/// Get a destination by ID.
#[instrument(skip_all)]
pub async fn get_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DestinationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Destination)?;
    let destination = oxploy_infra::db::services::infra::find_destination_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("destination {id} not found")))?;
    Ok(Json(DestinationResponse::from(destination)))
}

/// Delete a destination by ID.
#[instrument(skip_all)]
pub async fn delete_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Destination)?;
    oxploy_infra::db::services::infra::delete_destination(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Test a destination connection by ID.
///
/// Attempts to connect to the S3-compatible storage using the stored
/// credentials and performs a list operation to verify connectivity.
#[instrument(skip_all)]
pub async fn test_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Destination)?;
    let destination = oxploy_infra::db::services::infra::find_destination_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("destination {id} not found")))?;

    let endpoint_opt =
        if destination.endpoint.is_empty() { None } else { Some(destination.endpoint.as_str()) };

    let access_key =
        crypto::decrypt_value(state.encryption_key.as_deref(), &destination.access_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let secret_key =
        crypto::decrypt_value(state.encryption_key.as_deref(), &destination.secret_access_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;

    let s3 = oxploy_infra::s3::S3Service::new(
        endpoint_opt,
        &destination.region,
        &destination.bucket,
        &access_key,
        &secret_key,
    )
    .await
    .map_err(|e| ApiError::Upstream(format!("S3 configuration error: {e}")))?;

    // Perform a list operation with empty prefix to verify connectivity
    let objects = s3
        .list_objects("")
        .await
        .map_err(|e| ApiError::Upstream(format!("S3 connectivity test failed: {e}")))?;

    tracing::info!(
        destination_id = %id,
        destination_name = %destination.name,
        bucket = %destination.bucket,
        objects_found = objects.len(),
        "S3 destination connectivity test succeeded"
    );

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Successfully connected to S3 bucket '{}' (region: {}). Found {} objects.",
            destination.bucket, destination.region, objects.len()),
        "destination_id": id,
        "bucket": destination.bucket,
        "region": destination.region,
        "objects_count": objects.len(),
    })))
}
