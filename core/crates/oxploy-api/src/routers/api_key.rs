//! API key management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize)]
pub struct ApiKeyResponse {
    pub id: String,
    pub name: Option<String>,
    pub prefix: Option<String>,
    pub enabled: Option<bool>,
    pub rate_limit_enabled: Option<bool>,
    pub expires_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::api_key::Model> for ApiKeyResponse {
    fn from(m: oxploy_infra::db::entities::api_key::Model) -> Self {
        Self {
            id: m.id,
            name: m.name,
            prefix: m.prefix,
            enabled: m.enabled,
            rate_limit_enabled: m.rate_limit_enabled,
            expires_at: m.expires_at.map(|dt| dt.to_string()),
            created_at: m.created_at.to_string(),
            updated_at: m.updated_at.to_string(),
        }
    }
}

/// Response for API key creation — includes the full key (only shown once).
#[derive(Debug, Serialize)]
pub struct CreateApiKeyResponse {
    pub id: String,
    pub name: Option<String>,
    pub prefix: String,
    pub key: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateApiKeyRequest {
    pub name: Option<String>,
    pub rate_limit_max: Option<i32>,
    pub rate_limit_time_window: Option<i32>,
    pub expires_in_days: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateApiKeyRequest {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub rate_limit_enabled: Option<bool>,
    pub rate_limit_max: Option<i32>,
    pub rate_limit_time_window: Option<i32>,
}

/// List all API keys.
#[instrument(skip_all)]
pub async fn list_api_keys(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ApiKeyResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;

    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::api_key::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<ApiKeyResponse> = result.data.into_iter().map(ApiKeyResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Create a new API key.
#[instrument(skip_all)]
pub async fn create_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateApiKeyRequest>,
) -> Result<Json<CreateApiKeyResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;

    // Key format `oxploy_{random}` — the auth extractor (extractors.rs)
    // strips `oxploy_` and looks the key up by the first 8 chars of the
    // random body, so the stored prefix must be exactly that slice.
    let raw_key = oxploy_auth::api_key::generate_api_key("oxploy")
        .map_err(|e| ApiError::Internal(format!("failed to generate API key: {e}")))?;
    let key_hash = oxploy_auth::api_key::hash_api_key(&raw_key);
    let key_body = raw_key.strip_prefix("oxploy_").unwrap_or(&raw_key);
    let prefix = key_body.get(..8).unwrap_or(key_body).to_string();
    let start = raw_key.get(..16).unwrap_or(&raw_key).to_string();

    let user_id = auth.user_id();
    let now = chrono::Utc::now().naive_utc();

    let expires_at = body
        .expires_in_days
        .and_then(|days| chrono::Duration::try_days(i64::from(days)).map(|d| now + d));

    let active = oxploy_infra::db::entities::api_key::ActiveModel {
        id: Set(oxploy_domain::id::ApiKeyId::new().to_string()),
        name: Set(body.name),
        start: Set(Some(start)),
        prefix: Set(Some(prefix.clone())),
        key: Set(key_hash),
        config_id: Set("default".to_string()),
        reference_id: Set(user_id),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(body.rate_limit_max.map(|_| true)),
        rate_limit_time_window: Set(body.rate_limit_time_window),
        rate_limit_max: Set(body.rate_limit_max),
        request_count: Set(Some(0)),
        remaining: Set(body.rate_limit_max),
        last_request: Set(None),
        expires_at: Set(expires_at),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
    };

    let result = active
        .insert(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to store API key: {e}")))?;

    Ok(Json(CreateApiKeyResponse {
        id: result.id,
        name: result.name,
        prefix,
        key: raw_key,
        created_at: result.created_at.to_string(),
    }))
}

/// Get an API key by ID.
#[instrument(skip_all)]
pub async fn get_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiKeyResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;

    let key = oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("API key {id} not found")))?;

    Ok(Json(ApiKeyResponse::from(key)))
}

/// Update an API key.
#[instrument(skip_all)]
pub async fn update_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateApiKeyRequest>,
) -> Result<Json<ApiKeyResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;

    let existing = oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("API key {id} not found")))?;

    let mut active: oxploy_infra::db::entities::api_key::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(Some(name));
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(Some(enabled));
    }
    if let Some(rate_limit_enabled) = body.rate_limit_enabled {
        active.rate_limit_enabled = Set(Some(rate_limit_enabled));
    }
    if let Some(rate_limit_max) = body.rate_limit_max {
        active.rate_limit_max = Set(Some(rate_limit_max));
    }
    if let Some(rate_limit_time_window) = body.rate_limit_time_window {
        active.rate_limit_time_window = Set(Some(rate_limit_time_window));
    }
    active.updated_at = Set(chrono::Utc::now().naive_utc());

    let updated = active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update API key: {e}")))?;

    Ok(Json(ApiKeyResponse::from(updated)))
}

/// Revoke (soft-delete) an API key.
#[instrument(skip_all)]
pub async fn revoke_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;

    let existing = oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("API key {id} not found")))?;

    let mut active: oxploy_infra::db::entities::api_key::ActiveModel = existing.into();
    active.enabled = Set(Some(false));
    active.updated_at = Set(chrono::Utc::now().naive_utc());
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to revoke API key: {e}")))?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Delete an API key permanently.
#[instrument(skip_all)]
pub async fn delete_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;

    let res = oxploy_infra::db::entities::api_key::Entity::delete_by_id(id.as_str())
        .exec(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("api key {id} not found")));
    }

    Ok(Json(serde_json::json!({"ok": true})))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn test_api_key_response_serialization() {
        let resp = ApiKeyResponse {
            id: "key_01".to_string(),
            name: Some("CI/CD Key".to_string()),
            prefix: Some("oxp".to_string()),
            enabled: Some(true),
            rate_limit_enabled: Some(true),
            expires_at: Some("2025-12-31T23:59:59Z".to_string()),
            created_at: "2025-01-01T00:00:00Z".to_string(),
            updated_at: "2025-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "key_01");
        assert_eq!(json["name"], "CI/CD Key");
        assert_eq!(json["prefix"], "oxp");
        assert_eq!(json["enabled"], true);
    }

    #[test]
    fn test_create_api_key_request_deserialize() {
        let json = r#"{"name":"My Key","rate_limit_max":100,"rate_limit_time_window":3600}"#;
        let req: CreateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, Some("My Key".to_string()));
        assert_eq!(req.rate_limit_max, Some(100));
        assert_eq!(req.rate_limit_time_window, Some(3600));
    }

    #[test]
    fn test_create_api_key_request_minimal() {
        let json = r#"{}"#;
        let req: CreateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert!(req.name.is_none());
        assert!(req.rate_limit_max.is_none());
    }

    #[test]
    fn test_create_api_key_request_with_expiration() {
        let json = r#"{"name":"Temp Key","expires_in_days":30}"#;
        let req: CreateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.expires_in_days, Some(30));
    }

    #[test]
    fn test_update_api_key_request_deserialize() {
        let json = r#"{"name":"Updated","enabled":false,"rate_limit_max":50}"#;
        let req: UpdateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, Some("Updated".to_string()));
        assert_eq!(req.enabled, Some(false));
        assert_eq!(req.rate_limit_max, Some(50));
    }

    #[test]
    fn test_update_api_key_request_partial() {
        let json = r#"{"enabled":true}"#;
        let req: UpdateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert!(req.name.is_none());
        assert_eq!(req.enabled, Some(true));
    }

    #[test]
    fn test_create_api_key_response_serialization() {
        let resp = CreateApiKeyResponse {
            id: "key_01".to_string(),
            name: Some("CI Key".to_string()),
            prefix: "oxp".to_string(),
            key: "oxp_abc123def456".to_string(),
            created_at: "2025-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "key_01");
        assert_eq!(json["key"], "oxp_abc123def456");
        assert_eq!(json["prefix"], "oxp");
    }
}
