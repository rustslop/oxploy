//! Project management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{extract::{Path, Query, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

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
}

/// List projects, optionally filtered by organization.
pub async fn list_projects(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListProjectsQuery>,
) -> Result<Json<Vec<ProjectResponse>>, ApiError> {
    let projects = if let Some(org_id) = query.organization_id {
        oxploy_infra::db::services::core::find_projects_by_organization(&state.db, &org_id).await?
    } else {
        oxploy_infra::db::services::core::find_all_projects(&state.db).await?
    };
    Ok(Json(projects.into_iter().map(ProjectResponse::from).collect()))
}

/// Request body for creating a project.
#[derive(Debug, Deserialize)]
pub struct CreateProjectRequest {
    pub name: String,
    pub description: Option<String>,
    pub organization_id: Option<String>,
}

/// Create a new project.
pub async fn create_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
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
                    auth.user_id,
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
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectResponse>, ApiError> {
    let project = oxploy_infra::db::services::core::find_project_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;
    Ok(Json(ProjectResponse::from(project)))
}

/// Request body for updating a project.
#[derive(Debug, Deserialize)]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub description: Option<String>,
}

/// Update a project by ID.
pub async fn update_project(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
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
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::core::delete_project(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
