//! AI provider configuration endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::infra as svc;
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for a single AI provider resource.
#[derive(Debug, Serialize)]
pub struct AiResponse {
    pub id: String,
    pub name: String,
    pub api_url: String,
    pub model: String,
    pub is_enabled: bool,
    pub organization_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::ai::Model> for AiResponse {
    fn from(m: oxploy_infra::db::entities::ai::Model) -> Self {
        Self {
            id: m.ai_id,
            name: m.name,
            api_url: m.api_url,
            model: m.model,
            is_enabled: m.is_enabled,
            organization_id: m.organization_id,
            created_at: m.created_at,
        }
    }
}

/// List all AI provider configurations.
#[instrument(skip_all)]
pub async fn list_ai(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<AiResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let result = svc::paginate::<oxploy_infra::db::entities::ai::Entity>(
        &state.db,
        params.page as u64,
        params.limit(),
    )
    .await?;
    let items: Vec<AiResponse> = result.data.into_iter().map(AiResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating an AI configuration.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateAiRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 1000))]
    pub api_url: String,
    #[garde(length(min = 1, max = 255))]
    pub api_key: String,
    #[garde(length(min = 1, max = 255))]
    pub model: String,
    #[garde(skip)]
    pub is_enabled: Option<bool>,
    #[garde(skip)]
    pub organization_id: String,
}

/// Create a new AI configuration.
#[instrument(skip_all)]
pub async fn create_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateAiRequest>,
) -> Result<Json<AiResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    body.validate()?;
    let created = svc::create_ai(
        &state.db,
        body.name,
        body.api_url,
        body.api_key,
        body.model,
        body.is_enabled.unwrap_or(true),
        body.organization_id,
    )
    .await?;
    Ok(Json(AiResponse::from(created)))
}

/// Get an AI configuration by ID.
#[instrument(skip_all)]
pub async fn get_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AiResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let found = svc::find_ai_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("AI configuration {id} not found")))?;
    Ok(Json(AiResponse::from(found)))
}

/// Request body for updating an AI configuration.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateAiRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 1000))]
    pub api_url: Option<String>,
    #[garde(length(max = 255))]
    pub api_key: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub model: Option<String>,
    #[garde(skip)]
    pub is_enabled: Option<bool>,
}

/// Update an AI configuration by ID.
#[instrument(skip_all)]
pub async fn update_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateAiRequest>,
) -> Result<Json<AiResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    body.validate()?;
    let updated = svc::update_ai(
        &state.db,
        &id,
        body.name,
        body.api_url,
        body.api_key,
        body.model,
        body.is_enabled,
    )
    .await?;
    Ok(Json(AiResponse::from(updated)))
}

/// Delete an AI configuration by ID.
#[instrument(skip_all)]
pub async fn delete_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    let result = svc::delete_ai(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": result.rows_affected > 0, "id": id})))
}
