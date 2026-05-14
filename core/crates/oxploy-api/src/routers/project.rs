//! Project management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{extract::{Path, Query, State}, Json};
use serde::{Deserialize, Serialize};
use garde::Validate;
use crate::pagination::PaginatedResponse;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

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
            updated_at: m.created_at,
        }
    }
}

/// Optional query parameters for listing projects.
#[derive(Debug, Deserialize)]
pub struct ListProjectsQuery {
    pub organization_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

/// List projects, optionally filtered by organization, with pagination.
pub async fn list_projects(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListProjectsQuery>,
) -> Result<Json<PaginatedResponse<ProjectResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let projects = if let Some(org_id) = query.organization_id {
        oxploy_infra::db::services::core::find_projects_by_organization(&state.db, &org_id).await?
    } else {
        oxploy_infra::db::services::core::find_all_projects(&state.db).await?
    };
    let total = projects.len();
    let mapped: Vec<ProjectResponse> = projects.into_iter().map(ProjectResponse::from).collect();
    let params = crate::pagination::PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    Ok(Json(PaginatedResponse::from_slice(mapped, &params, total)))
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
    let project = oxploy_infra::db::services::core::create_project(
        &state.db,
        body.name,
        org_id,
    )
    .await?;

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
pub async fn delete_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Project)?;
    oxploy_infra::db::services::core::delete_project(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
