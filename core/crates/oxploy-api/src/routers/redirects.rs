//! URL redirect rule endpoints.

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
use oxploy_traefik::middleware::{RedirectConfig, config_to_yaml, generate_app_middlewares};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for redirect resources.
#[derive(Debug, Serialize)]
pub struct RedirectResponse {
    pub id: String,
    pub regex: String,
    pub replacement: String,
    pub permanent: bool,
    pub unique_config_key: Option<i32>,
    pub created_at: String,
    pub application_id: String,
}

impl From<oxploy_infra::db::entities::redirect::Model> for RedirectResponse {
    fn from(m: oxploy_infra::db::entities::redirect::Model) -> Self {
        Self {
            id: m.redirect_id,
            regex: m.regex,
            replacement: m.replacement,
            permanent: m.permanent,
            unique_config_key: m.unique_config_key,
            created_at: m.created_at,
            application_id: m.application_id,
        }
    }
}

/// List all redirects.
#[instrument(skip_all)]
pub async fn list_redirects(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<RedirectResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::redirect::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<RedirectResponse> =
        result.data.into_iter().map(RedirectResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a redirect.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateRedirectRequest {
    #[garde(length(min = 1, max = 1000))]
    pub regex: String,
    #[garde(length(min = 1, max = 1000))]
    pub replacement: String,
    #[garde(skip)]
    pub permanent: Option<bool>,
    #[garde(length(min = 1, max = 255))]
    pub application_id: String,
}

/// Create a new redirect.
#[instrument(skip_all)]
pub async fn create_redirect(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRedirectRequest>,
) -> Result<Json<RedirectResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    let item = oxploy_infra::db::services::infra::create_redirect(
        &state.db,
        body.regex,
        body.replacement,
        body.permanent.unwrap_or(false),
        body.application_id,
    )
    .await?;
    Ok(Json(RedirectResponse::from(item)))
}

/// Get a redirect by ID.
#[instrument(skip_all)]
pub async fn get_redirect(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RedirectResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = oxploy_infra::db::services::infra::find_redirect_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redirect {id} not found")))?;
    Ok(Json(RedirectResponse::from(item)))
}

/// Delete a redirect by ID.
#[instrument(skip_all)]
pub async fn delete_redirect(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::infra::delete_redirect(&state.db, &id).await?;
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

/// Generate a Traefik redirect middleware config from a redirect entry.
///
/// Looks up the redirect entry by ID, fetches all sibling redirect entries
/// for the same application, and produces a complete middleware config YAML.
#[instrument(skip_all)]
pub async fn generate_redirect_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GenerateConfigResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let entry = oxploy_infra::db::services::infra::find_redirect_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("redirect {id} not found")))?;

    // Fetch all redirect entries for the same application to build a complete config.
    let all_redirects = oxploy_infra::db::services::infra::find_redirects_by_application(
        &state.db,
        &entry.application_id,
    )
    .await?;

    let redirect_configs: Vec<RedirectConfig> = all_redirects
        .into_iter()
        .map(|r| RedirectConfig {
            regex: r.regex,
            replacement: r.replacement,
            permanent: r.permanent,
            unique_config_key: r.unique_config_key,
        })
        .collect();

    let config = generate_app_middlewares(&entry.application_id, &[], &redirect_configs);
    let yaml = config_to_yaml(&config)?;

    let middleware_names = config.http.middlewares.keys().cloned().collect();

    Ok(Json(GenerateConfigResponse {
        app_name: entry.application_id,
        yaml,
        middleware_names,
    }))
}
