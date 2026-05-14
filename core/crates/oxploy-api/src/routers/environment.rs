//! Environment management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{extract::{Path, Query, State}, Json};
use crate::pagination::{PaginatedResponse, PaginationParams};
use garde::Validate;
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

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

pub async fn create_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateEnvironmentRequest>,
) -> Result<Json<EnvironmentResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Environment)?;
    body.validate()?;
    let env = oxploy_infra::db::services::core::create_environment(
        &state.db, body.name, body.project_id,
    ).await?;
    Ok(Json(EnvironmentResponse::from(env)))
}

pub async fn list_environments(
    auth: AuthUser,
    State(state): State<AppState>,
    _project_id: Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<EnvironmentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Environment)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::environment::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<EnvironmentResponse> = result.data.into_iter().map(EnvironmentResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}
