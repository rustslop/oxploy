//! Environment management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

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

#[derive(Debug, Serialize)]
pub struct EnvironmentResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub project_id: String,
    pub is_default: bool,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::environment::Model> for EnvironmentResponse {
    fn from(m: oxploy_infra::db::entities::environment::Model) -> Self {
        Self {
            id: m.environment_id,
            name: m.name,
            description: m.description,
            project_id: m.project_id,
            is_default: m.is_default,
            created_at: m.created_at,
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
pub struct CreateEnvironmentRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(skip)]
    pub project_id: String,
}

#[instrument(skip_all)]
pub async fn create_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateEnvironmentRequest>,
) -> Result<Json<EnvironmentResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Environment)?;
    body.validate()?;
    let env =
        oxploy_infra::db::services::core::create_environment(&state.db, body.name, body.project_id)
            .await?;
    Ok(Json(EnvironmentResponse::from(env)))
}

#[instrument(skip_all)]
pub async fn list_environments(
    auth: AuthUser,
    State(state): State<AppState>,
    _project_id: Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<EnvironmentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Environment)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::environment::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<EnvironmentResponse> =
        result.data.into_iter().map(EnvironmentResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for duplicating an environment.
#[derive(Debug, Deserialize, Validate)]
pub struct DuplicateEnvironmentRequest {
    /// Name for the new (duplicated) environment.
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// Optional description override. If `None`, the source environment's
    /// description is copied.
    #[garde(skip)]
    pub description: Option<String>,
}

/// Duplicate an environment.
///
/// Creates a new environment with the same project, environment variables,
/// and (optionally) description as the source. The new environment gets a
/// fresh ID and is not marked as default.
#[instrument(skip_all)]
pub async fn duplicate_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DuplicateEnvironmentRequest>,
) -> Result<Json<EnvironmentResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Environment)?;
    body.validate()?;

    // Verify the source environment exists.
    let source = oxploy_infra::db::services::core::find_environment_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("environment {id} not found")))?;

    let new_env = oxploy_infra::db::services::core::duplicate_environment(
        &state.db,
        &source.environment_id,
        body.name,
        body.description,
    )
    .await?;

    Ok(Json(EnvironmentResponse::from(new_env)))
}
