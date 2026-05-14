//! Basic-auth security entry endpoints.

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
use oxploy_traefik::middleware::{SecurityConfig, config_to_yaml, generate_app_middlewares};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for security resources.
#[derive(Debug, Serialize)]
pub struct SecurityResponse {
    pub id: String,
    pub username: String,
    pub created_at: String,
    pub application_id: String,
}

impl From<oxploy_infra::db::entities::security::Model> for SecurityResponse {
    fn from(m: oxploy_infra::db::entities::security::Model) -> Self {
        Self {
            id: m.security_id,
            username: m.username,
            created_at: m.created_at,
            application_id: m.application_id,
        }
    }
}

/// List all security entries.
#[instrument(skip_all)]
pub async fn list_security(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SecurityResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::security::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<SecurityResponse> =
        result.data.into_iter().map(SecurityResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a security entry.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateSecurityRequest {
    #[garde(length(min = 1, max = 255))]
    pub username: String,
    #[garde(length(min = 1, max = 255))]
    pub password: String,
    #[garde(length(min = 1, max = 255))]
    pub application_id: String,
}

/// Create a new security entry.
#[instrument(skip_all)]
pub async fn create_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSecurityRequest>,
) -> Result<Json<SecurityResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    let item = oxploy_infra::db::services::infra::create_security(
        &state.db,
        body.username,
        body.password,
        body.application_id,
    )
    .await?;
    Ok(Json(SecurityResponse::from(item)))
}

/// Get a security entry by ID.
#[instrument(skip_all)]
pub async fn get_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SecurityResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = oxploy_infra::db::services::infra::find_security_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("security {id} not found")))?;
    Ok(Json(SecurityResponse::from(item)))
}

/// Delete a security entry by ID.
#[instrument(skip_all)]
pub async fn delete_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::infra::delete_security(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Response for the generated Traefik middleware config.
#[derive(Debug, Serialize)]
pub struct GenerateConfigResponse {
    /// The application name used as the config key.
    pub app_name: String,
    /// The generated Traefik dynamic config YAML.
    pub yaml: String,
    /// Names of the middlewares that were generated.
    pub middleware_names: Vec<String>,
}

/// Generate a Traefik basic-auth middleware config from a security entry.
///
/// Looks up the security entry by ID, fetches all sibling security entries
/// for the same application, and produces a complete middleware config YAML.
#[instrument(skip_all)]
pub async fn generate_security_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GenerateConfigResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let entry = oxploy_infra::db::services::infra::find_security_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("security {id} not found")))?;

    // Fetch all security entries for the same application to build a complete middleware.
    let all_security = oxploy_infra::db::services::infra::find_securities_by_application(
        &state.db,
        &entry.application_id,
    )
    .await?;

    let security_configs: Vec<SecurityConfig> = all_security
        .into_iter()
        .map(|s| SecurityConfig { username: s.username, password: s.password })
        .collect();

    let config = generate_app_middlewares(&entry.application_id, &security_configs, &[]);
    let yaml = config_to_yaml(&config)?;

    let middleware_names = config.http.middlewares.keys().cloned().collect();

    Ok(Json(GenerateConfigResponse { app_name: entry.application_id, yaml, middleware_names }))
}
