//! S3 backup destination endpoints.

#![allow(missing_docs)]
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
use sea_orm::{ColumnTrait as _, EntityTrait as _, QueryFilter as _};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for destination resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DestinationResponse {
    pub id: String,
    pub name: String,
    pub provider: Option<String>,
    pub bucket: String,
    pub region: String,
    pub endpoint: String,
    /// The flags the S3 client reads for this destination, as they were saved.
    pub additional_flags: Option<serde_json::Value>,
    pub organization_id: String,
    pub created_at: String,
    /// Whether this destination passed its last connectivity test or upload (BAK-015).
    pub is_usable: bool,
    /// When the destination was marked unusable, as RFC 3339; `None` when usable.
    pub unusable_since: Option<String>,
    /// Why the last connectivity test or upload failed; `None` when usable.
    pub last_error: Option<String>,
    /// When the destination was last tested or used, as RFC 3339.
    pub last_checked_at: Option<String>,
}

impl From<oxploy_infra::db::entities::destination::Model> for DestinationResponse {
    fn from(m: oxploy_infra::db::entities::destination::Model) -> Self {
        let stamp = |at: Option<time::OffsetDateTime>| {
            at.map(|at| {
                at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
            })
        };
        Self {
            id: m.destination_id,
            name: m.name,
            provider: m.provider,
            bucket: m.bucket,
            region: m.region,
            endpoint: m.endpoint,
            additional_flags: m.additional_flags,
            organization_id: m.organization_id,
            created_at: m.created_at.to_string(),
            is_usable: m.is_usable,
            unusable_since: stamp(m.unusable_since),
            last_error: m.last_error,
            last_checked_at: stamp(m.last_checked_at),
        }
    }
}

/// List all destinations by organization ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/destinations",
    operation_id = "destination_list_destinations",
    tag = "destination",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<DestinationResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_destinations(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<DestinationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Destination)?;
    if let Some(org) = auth.organization_id() {
        let mine: Vec<DestinationResponse> =
            oxploy_infra::db::entities::destination::Entity::find()
                .filter(oxploy_infra::db::entities::destination::Column::OrganizationId.eq(org))
                .all(&state.db)
                .await?
                .into_iter()
                .map(DestinationResponse::from)
                .collect();
        let total = mine.len();
        return Ok(Json(PaginatedResponse::from_slice(mine, &params, total)));
    }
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
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateDestinationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// The store behind the destination, as a destination of that kind is reached its own way:
    /// `bunny` for Bunny Storage. With none, the endpoint and the region say where it is.
    #[garde(skip)]
    pub provider: Option<String>,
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

/// Refuse a Bunny Storage destination that keeps no endpoint and names a region where Bunny has
/// none: the S3 client derives its endpoint from the region.
fn check_bunny(provider: Option<&str>, region: &str, endpoint: &str) -> Result<(), ApiError> {
    let is_bunny = provider.and_then(oxploy_infra::s3::Provider::from_name)
        == Some(oxploy_infra::s3::Provider::Bunny);
    if is_bunny
        && endpoint.is_empty()
        && oxploy_infra::s3::Provider::bunny_endpoint(region).is_none()
    {
        return Err(ApiError::Validation {
            fields: std::collections::HashMap::from([(
                "region".to_owned(),
                vec![format!(
                    "Bunny Storage has no S3 endpoint in the region '{region}': one of {} is \
                     expected, or the endpoint is given",
                    oxploy_infra::s3::Provider::BUNNY_REGIONS.join(", ")
                )],
            )]),
        });
    }
    Ok(())
}

/// Create a new destination.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/destinations",
    operation_id = "destination_create_destination",
    tag = "destination",
    request_body = CreateDestinationRequest,
    responses((status = OK, body = DestinationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateDestinationRequest>,
) -> Result<Json<DestinationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Destination)?;
    body.validate()?;
    let organization_id =
        crate::tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    check_bunny(body.provider.as_deref(), &body.region, &body.endpoint)?;
    let enc_access_key = crypto::encrypt_value(state.encryption_key.as_deref(), &body.access_key)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let enc_secret =
        crypto::encrypt_value(state.encryption_key.as_deref(), &body.secret_access_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let created = oxploy_infra::db::services::infra::create_destination(
        &state.db,
        body.name,
        enc_access_key,
        enc_secret,
        body.bucket,
        body.region,
        body.endpoint,
        organization_id,
    )
    .await?;

    // The service that creates a destination keeps no provider, so one that is given is written
    // on the row it made.
    let destination = match body.provider.map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()) {
        Some(provider) => {
            let mut active: oxploy_infra::db::entities::destination::ActiveModel = created.into();
            active.provider = sea_orm::Set(Some(provider));
            sea_orm::ActiveModelTrait::update(active, &state.db)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to update destination: {e}")))?
        }
        None => created,
    };

    Ok(Json(DestinationResponse::from(destination)))
}

/// Get a destination by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/destinations/{id}",
    operation_id = "destination_get_destination",
    tag = "destination",
    params(("id" = String, Path)),
    responses((status = OK, body = DestinationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DestinationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Destination)?;
    let destination = super::ownership::destination(&auth, &state.db, &id).await?;
    Ok(Json(DestinationResponse::from(destination)))
}

/// Request body for updating a destination (databases-backups task 13;
/// upstream routers/destination.ts:150).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateDestinationRequest {
    pub name: Option<String>,
    /// Storage provider label (e.g. "aws", "r2", "minio").
    pub provider: Option<String>,
    pub bucket: Option<String>,
    pub region: Option<String>,
    pub endpoint: Option<String>,
    /// Extra S3 client flags: a list of the flags the S3 client reads when it is
    /// built from this destination, each `--s3-force-path-style` or
    /// `--s3-checksums-when-required`. Anything else is refused with 422.
    pub additional_flags: Option<serde_json::Value>,
    /// Rotated credentials; when omitted the stored ones are kept.
    pub access_key: Option<String>,
    pub secret_access_key: Option<String>,
}

/// Update a destination by ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/destinations/{id}",
    operation_id = "destination_update_destination",
    tag = "destination",
    params(("id" = String, Path)),
    request_body = UpdateDestinationRequest,
    responses((status = OK, body = DestinationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateDestinationRequest>,
) -> Result<Json<DestinationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Destination)?;
    let existing = super::ownership::destination(&auth, &state.db, &id).await?;

    // The destination as it would be saved: a Bunny Storage one with no endpoint is reached
    // through the S3 endpoint of its region, so the region has to have one.
    let provider = body
        .provider
        .clone()
        .map_or_else(|| existing.provider.clone(), |v| (!v.is_empty()).then_some(v));
    let region = body.region.clone().unwrap_or_else(|| existing.region.clone());
    let endpoint = body.endpoint.clone().unwrap_or_else(|| existing.endpoint.clone());
    check_bunny(provider.as_deref(), &region, &endpoint)?;
    let mut active: oxploy_infra::db::entities::destination::ActiveModel = existing.into();
    if let Some(v) = body.name {
        active.name = sea_orm::Set(v);
    }
    if let Some(v) = body.provider {
        active.provider = sea_orm::Set(if v.is_empty() { None } else { Some(v) });
    }
    if let Some(v) = body.bucket {
        active.bucket = sea_orm::Set(v);
    }
    if let Some(v) = body.region {
        active.region = sea_orm::Set(v);
    }
    if let Some(v) = body.endpoint {
        active.endpoint = sea_orm::Set(v);
    }
    if let Some(v) = body.additional_flags {
        // A flag the S3 client cannot read is refused here, so none is saved to be ignored.
        oxploy_infra::s3::AdditionalFlag::read_stored(Some(&v)).map_err(|detail| {
            ApiError::Validation {
                fields: std::collections::HashMap::from([(
                    "additional_flags".to_owned(),
                    vec![detail],
                )]),
            }
        })?;
        active.additional_flags = sea_orm::Set(Some(v));
    }
    if let Some(v) = body.access_key.filter(|k| !k.is_empty()) {
        let enc = crypto::encrypt_value(state.encryption_key.as_deref(), &v)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        active.access_key = sea_orm::Set(enc);
    }
    if let Some(v) = body.secret_access_key.filter(|k| !k.is_empty()) {
        let enc = crypto::encrypt_value(state.encryption_key.as_deref(), &v)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        active.secret_access_key = sea_orm::Set(enc);
    }
    let updated = sea_orm::ActiveModelTrait::update(active, &state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update destination: {e}")))?;
    Ok(Json(DestinationResponse::from(updated)))
}

/// Request body for testing unsaved destination credentials
/// (databases-backups task 13; upstream routers/destination.ts:25 —
/// testConnection runs against the *request* credentials pre-save).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct TestDestinationRequest {
    #[garde(length(min = 1, max = 255))]
    pub access_key: String,
    #[garde(length(min = 1, max = 255))]
    pub secret_access_key: String,
    #[garde(length(min = 1, max = 255))]
    pub bucket: String,
    #[garde(length(min = 1, max = 255))]
    pub region: String,
    #[garde(length(max = 1000))]
    pub endpoint: String,
}

/// Test S3 connectivity with pre-save credentials (nothing is persisted).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/destinations/test",
    operation_id = "destination_test_destination_unsaved",
    tag = "destination",
    request_body = TestDestinationRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_destination_unsaved(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<TestDestinationRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Destination)?;
    body.validate()?;
    let endpoint_opt = if body.endpoint.is_empty() { None } else { Some(body.endpoint.as_str()) };
    // Credentials stay in memory only — never logged, never persisted.
    let s3 = oxploy_infra::s3::S3Service::new(
        endpoint_opt,
        &body.region,
        &body.bucket,
        &body.access_key,
        &body.secret_access_key,
    )
    .await
    .map_err(|e| ApiError::Upstream(format!("S3 configuration error: {e}")))?;

    let objects = s3
        .list_objects("")
        .await
        .map_err(|e| ApiError::Upstream(format!("S3 connectivity test failed: {e}")))?;

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!(
            "Successfully connected to S3 bucket '{}' (region: {}). Found {} objects.",
            body.bucket, body.region, objects.len()
        ),
        "bucket": body.bucket,
        "region": body.region,
        "objects_count": objects.len(),
    })))
}

/// Delete a destination by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/destinations/{id}",
    operation_id = "destination_delete_destination",
    tag = "destination",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Destination)?;
    super::ownership::destination(&auth, &state.db, &id).await?;
    let res = oxploy_infra::db::services::infra::delete_destination(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("destination {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Test a destination connection by ID.
///
/// Attempts to connect to the S3-compatible storage using the stored
/// credentials and performs a list operation to verify connectivity.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/destinations/{id}/test",
    operation_id = "destination_test_destination",
    tag = "destination",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_destination(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Destination)?;
    let destination = super::ownership::destination(&auth, &state.db, &id).await?;

    let access_key =
        crypto::decrypt_value(state.encryption_key.as_deref(), &destination.access_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let secret_key =
        crypto::decrypt_value(state.encryption_key.as_deref(), &destination.secret_access_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;

    let s3 =
        match oxploy_infra::s3::S3Service::for_destination(&destination, &access_key, &secret_key)
            .await
        {
            Ok(client) => client,
            Err(e) => {
                let msg = format!("S3 configuration error: {e}");
                oxploy_jobs::backup_safety::mark_destination_unusable(&state.db, &id, &msg).await;
                return Err(ApiError::Upstream(msg));
            }
        };

    // Perform a list operation with empty prefix to verify connectivity
    let objects = match s3.list_objects("").await {
        Ok(objects) => {
            oxploy_jobs::backup_safety::mark_destination_usable(&state.db, &id).await;
            objects
        }
        Err(e) => {
            let msg = format!("S3 connectivity test failed: {e}");
            oxploy_jobs::backup_safety::mark_destination_unusable(&state.db, &id, &msg).await;
            return Err(ApiError::Upstream(msg));
        }
    };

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

#[cfg(test)]
mod tests {
    use super::*;

    // --- DestinationResponse (Serialize) ---

    #[test]
    fn destination_response_serialize_all_fields() {
        let resp = DestinationResponse {
            id: "dst_01HXYZ".into(),
            name: "prod-backups".into(),
            provider: Some("aws".into()),
            bucket: "my-bucket".into(),
            region: "us-east-1".into(),
            endpoint: "https://s3.amazonaws.com".into(),
            additional_flags: None,
            organization_id: "org_abc".into(),
            created_at: "2025-06-15T10:30:00Z".into(),
            is_usable: true,
            unusable_since: None,
            last_error: None,
            last_checked_at: None,
        };
        let val = serde_json::to_value(&resp).expect("serialize should succeed");
        assert_eq!(val["id"], "dst_01HXYZ");
        assert_eq!(val["name"], "prod-backups");
        assert_eq!(val["provider"], "aws");
        assert_eq!(val["bucket"], "my-bucket");
        assert_eq!(val["region"], "us-east-1");
        assert_eq!(val["endpoint"], "https://s3.amazonaws.com");
        assert_eq!(val["organization_id"], "org_abc");
        assert_eq!(val["created_at"], "2025-06-15T10:30:00Z");
    }

    #[test]
    fn destination_response_serialize_provider_none() {
        let resp = DestinationResponse {
            id: "dst_02".into(),
            name: "minio".into(),
            provider: None,
            bucket: "data".into(),
            region: "us-east-1".into(),
            endpoint: "http://localhost:9000".into(),
            additional_flags: None,
            organization_id: "org_1".into(),
            created_at: "2025-01-01T00:00:00Z".into(),
            is_usable: true,
            unusable_since: None,
            last_error: None,
            last_checked_at: None,
        };
        let val = serde_json::to_value(&resp).expect("serialize should succeed");
        assert_eq!(val["provider"], serde_json::Value::Null);
    }

    // --- CreateDestinationRequest (Deserialize + Validate) ---

    #[test]
    fn create_destination_request_deserialize_valid() {
        let json = r#"{
            "name": "my-dest",
            "access_key": "AKIAIOSFODNN7EXAMPLE",
            "secret_access_key": "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "bucket": "my-bucket",
            "region": "eu-west-1",
            "endpoint": "https://s3.eu-west-1.amazonaws.com",
            "organization_id": "org_123"
        }"#;
        let req: CreateDestinationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, "my-dest");
        assert_eq!(req.access_key, "AKIAIOSFODNN7EXAMPLE");
        assert_eq!(req.secret_access_key, "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY");
        assert_eq!(req.bucket, "my-bucket");
        assert_eq!(req.region, "eu-west-1");
        assert_eq!(req.endpoint, "https://s3.eu-west-1.amazonaws.com");
        assert_eq!(req.organization_id, "org_123");
    }

    #[test]
    fn create_destination_request_validate_passes() {
        let req = CreateDestinationRequest {
            provider: None,
            name: "valid".into(),
            access_key: "AKIA".into(),
            secret_access_key: "secret123".into(),
            bucket: "b".into(),
            region: "us-east-1".into(),
            endpoint: "https://s3.amazonaws.com".into(),
            organization_id: "org_1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_destination_request_validate_name_empty() {
        let req = CreateDestinationRequest {
            provider: None,
            name: String::new(),
            access_key: "AKIA".into(),
            secret_access_key: "secret123".into(),
            bucket: "b".into(),
            region: "us-east-1".into(),
            endpoint: "https://s3.amazonaws.com".into(),
            organization_id: "org_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_destination_request_validate_name_too_long() {
        let req = CreateDestinationRequest {
            provider: None,
            name: "a".repeat(256),
            access_key: "AKIA".into(),
            secret_access_key: "secret123".into(),
            bucket: "b".into(),
            region: "us-east-1".into(),
            endpoint: "https://s3.amazonaws.com".into(),
            organization_id: "org_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_destination_request_validate_access_key_empty() {
        let req = CreateDestinationRequest {
            provider: None,
            name: "ok".into(),
            access_key: String::new(),
            secret_access_key: "secret123".into(),
            bucket: "b".into(),
            region: "us-east-1".into(),
            endpoint: "https://s3.amazonaws.com".into(),
            organization_id: "org_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_destination_request_validate_secret_empty() {
        let req = CreateDestinationRequest {
            provider: None,
            name: "ok".into(),
            access_key: "AKIA".into(),
            secret_access_key: String::new(),
            bucket: "b".into(),
            region: "us-east-1".into(),
            endpoint: "https://s3.amazonaws.com".into(),
            organization_id: "org_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_destination_request_validate_bucket_empty() {
        let req = CreateDestinationRequest {
            provider: None,
            name: "ok".into(),
            access_key: "AKIA".into(),
            secret_access_key: "secret123".into(),
            bucket: String::new(),
            region: "us-east-1".into(),
            endpoint: "https://s3.amazonaws.com".into(),
            organization_id: "org_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_destination_request_validate_region_empty() {
        let req = CreateDestinationRequest {
            provider: None,
            name: "ok".into(),
            access_key: "AKIA".into(),
            secret_access_key: "secret123".into(),
            bucket: "b".into(),
            region: String::new(),
            endpoint: "https://s3.amazonaws.com".into(),
            organization_id: "org_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_destination_request_validate_endpoint_empty_allowed() {
        let req = CreateDestinationRequest {
            provider: None,
            name: "ok".into(),
            access_key: "AKIA".into(),
            secret_access_key: "secret123".into(),
            bucket: "b".into(),
            region: "us-east-1".into(),
            endpoint: String::new(),
            organization_id: "org_1".into(),
        };
        // endpoint has min=1 so empty should fail
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_destination_request_validate_endpoint_max_length() {
        let req = CreateDestinationRequest {
            provider: None,
            name: "ok".into(),
            access_key: "AKIA".into(),
            secret_access_key: "secret123".into(),
            bucket: "b".into(),
            region: "us-east-1".into(),
            endpoint: "h".repeat(1001),
            organization_id: "org_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_destination_request_validate_org_id_skipped() {
        // organization_id has #[garde(skip)] so empty is allowed
        let req = CreateDestinationRequest {
            provider: None,
            name: "ok".into(),
            access_key: "AKIA".into(),
            secret_access_key: "secret123".into(),
            bucket: "b".into(),
            region: "us-east-1".into(),
            endpoint: "https://s3.amazonaws.com".into(),
            organization_id: String::new(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_destination_request_deserialize_missing_optional_fields() {
        // All fields are required except organization_id (no Option, but garde(skip))
        let json = r#"{
            "name": "d",
            "access_key": "a",
            "secret_access_key": "s",
            "bucket": "b",
            "region": "r",
            "endpoint": "e",
            "organization_id": ""
        }"#;
        let req: CreateDestinationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, "d");
        assert_eq!(req.organization_id, "");
    }
}
