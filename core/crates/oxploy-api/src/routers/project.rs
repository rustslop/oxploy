//! Project management endpoints.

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

/// Response for project resources.
#[derive(Debug, Serialize)]
pub struct ProjectResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub organization_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::project::Model> for ProjectResponse {
    fn from(m: oxploy_infra::db::entities::project::Model) -> Self {
        Self {
            id: m.project_id,
            name: m.name,
            description: m.description,
            organization_id: m.organization_id,
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
        }
    }
}

/// List projects, optionally filtered by organization, with pagination.
#[instrument(skip_all)]
pub async fn list_projects(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ProjectResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::project::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<ProjectResponse> = result.data.into_iter().map(ProjectResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a project.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateProjectRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(skip)]
    pub organization_id: Option<String>,
}

/// Create a new project.
#[instrument(skip_all)]
pub async fn create_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Project)?;
    body.validate()?;
    let org_id = match body.organization_id {
        Some(id) => id,
        None => {
            let orgs = oxploy_infra::db::services::core::find_all_organizations(&state.db).await?;
            if let Some(org) = orgs.into_iter().next() {
                org.id
            } else {
                let org = oxploy_infra::db::services::core::create_organization(
                    &state.db,
                    "Default Organization".to_string(),
                    auth.user_id(),
                )
                .await?;
                org.id
            }
        }
    };
    let project =
        oxploy_infra::db::services::core::create_project(&state.db, body.name, org_id).await?;

    // Set description if provided.
    if body.description.is_some() {
        let project = oxploy_infra::db::services::core::update_project(
            &state.db,
            &project.project_id,
            None,
            body.description,
        )
        .await?;
        return Ok(Json(ProjectResponse::from(project)));
    }

    Ok(Json(ProjectResponse::from(project)))
}

/// Get a project by ID.
#[instrument(skip_all)]
pub async fn get_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let project = oxploy_infra::db::services::core::find_project_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;
    Ok(Json(ProjectResponse::from(project)))
}

/// Request body for updating a project.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateProjectRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
}

/// Update a project by ID.
#[instrument(skip_all)]
pub async fn update_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    body.validate()?;
    let project = oxploy_infra::db::services::core::update_project(
        &state.db,
        &id,
        body.name,
        body.description,
    )
    .await?;
    Ok(Json(ProjectResponse::from(project)))
}

/// Delete a project by ID.
#[instrument(skip_all)]
pub async fn delete_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Project)?;
    oxploy_infra::db::services::core::delete_project(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for duplicating a project.
#[derive(Debug, Deserialize, Validate)]
pub struct DuplicateProjectRequest {
    /// Name for the new (duplicated) project.
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    /// Optional description override. If `None`, the source project's
    /// description is copied.
    #[garde(length(max = 500))]
    pub description: Option<String>,
}

/// Duplicate a project.
///
/// Creates a new project with the same organization, environment variables,
/// and (optionally) description as the source. A default "production"
/// environment is created for the new project.
#[instrument(skip_all)]
pub async fn duplicate_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DuplicateProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Project)?;
    body.validate()?;

    // Verify the source project exists.
    let source = oxploy_infra::db::services::core::find_project_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;

    let new_project = oxploy_infra::db::services::core::duplicate_project(
        &state.db,
        &source.project_id,
        body.name,
        body.description,
    )
    .await?;

    Ok(Json(ProjectResponse::from(new_project)))
}
