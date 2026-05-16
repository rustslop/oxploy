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

/// Home dashboard statistics for the current organization.
///
/// Maps to: `dokploy/server/api/routers/project.ts` -> `homeStats`
///
/// Returns summary counts of projects, applications, compose stacks,
/// databases, and other resources for the home dashboard.
#[instrument(skip_all)]
pub async fn home_stats(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;

    let projects = oxploy_infra::db::services::core::find_all_projects(&state.db).await?;
    let applications =
        oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let composes = oxploy_infra::db::services::core::find_all_composes(&state.db).await?;

    Ok(Json(serde_json::json!({
        "projects": projects.len(),
        "applications": applications.len(),
        "composes": composes.len(),
    })))
}

/// Search projects by name or description.
///
/// Maps to: `dokploy/server/api/routers/project.ts` -> `search`
#[derive(Debug, Deserialize)]
pub struct SearchProjectsQuery {
    pub q: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
}

fn default_limit() -> usize {
    20
}

#[instrument(skip_all)]
pub async fn search_projects(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<SearchProjectsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;

    let all_projects = oxploy_infra::db::services::core::find_all_projects(&state.db).await?;

    let filtered: Vec<ProjectResponse> = all_projects
        .into_iter()
        .filter(|p| {
            if let Some(ref q) = query.q {
                let q_lower = q.to_lowercase();
                p.name.to_lowercase().contains(&q_lower)
                    || p
                        .description
                        .as_ref()
                        .map_or(false, |d| d.to_lowercase().contains(&q_lower))
            } else {
                true
            }
        })
        .skip(query.offset)
        .take(query.limit)
        .map(ProjectResponse::from)
        .collect();

    let total = filtered.len();

    Ok(Json(serde_json::json!({
        "items": filtered,
        "total": total,
    })))
}

/// List projects available for permission assignment.
///
/// Maps to: `dokploy/server/api/routers/project.ts` -> `allForPermissions`
///
/// Returns a lightweight list of projects for use in permission assignment UIs.
#[instrument(skip_all)]
pub async fn all_for_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<serde_json::Value>>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Member)?;

    let projects = oxploy_infra::db::services::core::find_all_projects(&state.db).await?;

    let result: Vec<serde_json::Value> = projects
        .into_iter()
        .map(|p| {
            serde_json::json!({
                "projectId": p.project_id,
                "name": p.name,
                "description": p.description,
            })
        })
        .collect();

    Ok(Json(result))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn test_project_response_serialization() {
        let resp = ProjectResponse {
            id: "proj_01".to_string(),
            name: "My Project".to_string(),
            description: Some("A test project".to_string()),
            organization_id: "org_01".to_string(),
            created_at: "2025-01-01T00:00:00Z".to_string(),
            updated_at: "2025-01-02T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "proj_01");
        assert_eq!(json["name"], "My Project");
        assert_eq!(json["description"], "A test project");
        assert_eq!(json["organization_id"], "org_01");
    }

    #[test]
    fn test_create_project_request_deserialize() {
        let json = r#"{"name":"New Project","description":"Desc","organization_id":"org_1"}"#;
        let req: CreateProjectRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "New Project");
        assert_eq!(req.description, Some("Desc".to_string()));
        assert_eq!(req.organization_id, Some("org_1".to_string()));
    }

    #[test]
    fn test_create_project_request_minimal() {
        let json = r#"{"name":"Minimal"}"#;
        let req: CreateProjectRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "Minimal");
        assert!(req.description.is_none());
        assert!(req.organization_id.is_none());
    }

    #[test]
    fn test_update_project_request_deserialize() {
        let json = r#"{"name":"Updated","description":"New desc"}"#;
        let req: UpdateProjectRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, Some("Updated".to_string()));
        assert_eq!(req.description, Some("New desc".to_string()));
    }

    #[test]
    fn test_update_project_request_partial() {
        let json = r#"{"name":"OnlyName"}"#;
        let req: UpdateProjectRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, Some("OnlyName".to_string()));
        assert!(req.description.is_none());
    }

    #[test]
    fn test_duplicate_project_request_deserialize() {
        let json = r#"{"name":"Cloned Project","description":"Cloned desc"}"#;
        let req: DuplicateProjectRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "Cloned Project");
        assert_eq!(req.description, Some("Cloned desc".to_string()));
    }

    #[test]
    fn test_duplicate_project_request_no_desc() {
        let json = r#"{"name":"Clone"}"#;
        let req: DuplicateProjectRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "Clone");
        assert!(req.description.is_none());
    }
}
