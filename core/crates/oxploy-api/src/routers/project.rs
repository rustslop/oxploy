//! Project management endpoints.

#![allow(missing_docs)]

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
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for project resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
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

/// Scoping query for the projects list (J-17, run 6).
///
/// The handler previously read only `{page, per_page}`;
/// `organization_id` now scopes the list to one organization (the FE
/// Projects view) instead of always returning all rows. Without the filter
/// the behavior is unchanged.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListProjectsQuery {
    /// Scope to one organization.
    pub organization_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListProjectsQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// List projects, optionally filtered by organization, with pagination.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/projects",
    operation_id = "project_list_projects",
    tag = "project",
    params(ListProjectsQuery),
    responses((status = OK, body = PaginatedResponse<ProjectResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_projects(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListProjectsQuery>,
) -> Result<Json<PaginatedResponse<ProjectResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let params = query.pagination();
    let effective_org = match (auth.organization_id(), query.organization_id) {
        (Some(caller_org), Some(req_org)) if caller_org != req_org => {
            return Ok(Json(PaginatedResponse::from_slice(Vec::new(), &params, 0)));
        }
        (Some(caller_org), _) => Some(caller_org),
        (None, req_org) => req_org,
    };
    let projects: Vec<_> = if let Some(org_id) = effective_org {
        oxploy_infra::db::entities::project::Entity::find()
            .filter(oxploy_infra::db::entities::project::Column::OrganizationId.eq(org_id))
            .all(&state.db)
            .await?
    } else {
        oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::project::Entity>(
            &state.db,
            params.page as u64,
            params.limit(),
        )
        .await?
        .data
    }
    .into_iter()
    .filter(|p| auth.can_access_project(&p.project_id))
    .collect();
    let total = projects.len();
    let items: Vec<ProjectResponse> = projects.into_iter().map(ProjectResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a project.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    post,
    path = "/projects",
    operation_id = "project_create_project",
    tag = "project",
    request_body = CreateProjectRequest,
    responses((status = OK, body = ProjectResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Project)?;
    body.validate()?;
    let org_id = if let Some(id) = body.organization_id {
        auth.require_org_match(&id, "organization")?;
        id
    } else if let Some(id) = auth.organization_id() {
        id
    } else {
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
#[utoipa::path(
    get,
    path = "/projects/{id}",
    operation_id = "project_get_project",
    tag = "project",
    params(("id" = String, Path)),
    responses((status = OK, body = ProjectResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let project = oxploy_infra::db::services::core::find_project_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;
    auth.require_org_match(&project.organization_id, &format!("project {id}"))?;
    if !auth.can_access_project(&project.project_id) {
        return Err(ApiError::NotFound(format!("project {id} not found")));
    }
    Ok(Json(ProjectResponse::from(project)))
}

/// Request body for updating a project.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateProjectRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
}

/// Update a project by ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/projects/{id}",
    operation_id = "project_update_project",
    tag = "project",
    params(("id" = String, Path)),
    request_body = UpdateProjectRequest,
    responses((status = OK, body = ProjectResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    body.validate()?;
    let existing = oxploy_infra::db::services::core::find_project_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;
    auth.require_org_match(&existing.organization_id, &format!("project {id}"))?;
    if !auth.can_access_project(&existing.project_id) {
        return Err(ApiError::NotFound(format!("project {id} not found")));
    }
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
#[utoipa::path(
    delete,
    path = "/projects/{id}",
    operation_id = "project_delete_project",
    tag = "project",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Project)?;
    let existing = oxploy_infra::db::services::core::find_project_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;
    auth.require_org_match(&existing.organization_id, &format!("project {id}"))?;
    if !auth.can_access_project(&existing.project_id) {
        return Err(ApiError::NotFound(format!("project {id} not found")));
    }
    let res = oxploy_infra::db::services::core::delete_project(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("project {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for duplicating a project.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    post,
    path = "/projects/{id}/duplicate",
    operation_id = "project_duplicate_project",
    tag = "project",
    params(("id" = String, Path)),
    request_body = DuplicateProjectRequest,
    responses((status = OK, body = ProjectResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn duplicate_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DuplicateProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Project)?;
    body.validate()?;

    let source = super::ownership::project(&auth, &state.db, &id).await?;

    let new_project = oxploy_infra::db::services::core::duplicate_project(
        &state.db,
        &source.project_id,
        body.name,
        body.description,
    )
    .await?;

    Ok(Json(ProjectResponse::from(new_project)))
}

// ---------------------------------------------------------------------------
// Home stats / onboarding / search (proxy-domains task 14)
// ---------------------------------------------------------------------------

/// Query for project search.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SearchProjectsQuery {
    pub q: String,
}

fn visible_to(
    auth: &AuthUser,
    projects: Vec<oxploy_infra::db::entities::project::Model>,
) -> Vec<ProjectResponse> {
    projects
        .into_iter()
        .filter(|p| auth.require_org_match(&p.organization_id, "project").is_ok())
        .filter(|p| auth.can_access_project(&p.project_id))
        .map(ProjectResponse::from)
        .collect()
}

/// Search projects by name substring (case-insensitive).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/projects/search",
    operation_id = "project_search_projects",
    tag = "project",
    params(SearchProjectsQuery),
    responses((status = OK, body = Vec<ProjectResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn search_projects(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<SearchProjectsQuery>,
) -> Result<Json<Vec<ProjectResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    use sea_orm::{ColumnTrait as _, EntityTrait as _, QueryFilter as _};
    let needle = query.q.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let items = oxploy_infra::db::entities::project::Entity::find()
        .filter(oxploy_infra::db::entities::project::Column::Name.contains(&needle))
        .all(&state.db)
        .await?;
    Ok(Json(visible_to(&auth, items)))
}

/// Aggregate counts for the project home dashboard.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProjectHomeStats {
    pub applications: u64,
    pub composes: u64,
    pub domains: u64,
    pub mountings: u64,
    pub environments: u64,
}

/// Home stats for a project: applications, composes, domains, mounts, and
/// environments (proxy-domains task 14; upstream `project.ts homeStats`).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/projects/{id}/home-stats",
    operation_id = "project_project_home_stats",
    tag = "project",
    params(("id" = String, Path)),
    responses((status = OK, body = ProjectHomeStats)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn project_home_stats(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProjectHomeStats>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let project = super::ownership::project(&auth, &state.db, &id).await?;

    use sea_orm::{ColumnTrait as _, EntityTrait as _, QueryFilter as _};

    let environments: Vec<String> = oxploy_infra::db::entities::environment::Entity::find()
        .filter(oxploy_infra::db::entities::environment::Column::ProjectId.eq(&project.project_id))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|e| e.environment_id)
        .filter(|id| auth.can_access_environment(id))
        .collect();

    let mut applications = oxploy_infra::db::entities::application::Entity::find()
        .filter(
            oxploy_infra::db::entities::application::Column::EnvironmentId
                .is_in(environments.clone()),
        )
        .all(&state.db)
        .await?;
    applications.retain(|a| auth.can_access_service(&a.application_id));

    let app_ids: Vec<String> = applications.iter().map(|a| a.application_id.clone()).collect();

    let composes = oxploy_infra::db::entities::compose::Entity::find()
        .filter(
            oxploy_infra::db::entities::compose::Column::EnvironmentId.is_in(environments.clone()),
        )
        .all(&state.db)
        .await?
        .iter()
        .filter(|c| auth.can_access_service(&c.compose_id))
        .count();

    let domains = oxploy_infra::db::entities::domain::Entity::find()
        .filter(oxploy_infra::db::entities::domain::Column::ApplicationId.is_in(app_ids.clone()))
        .all(&state.db)
        .await?
        .len();

    let mountings = oxploy_infra::db::entities::mount::Entity::find()
        .filter(oxploy_infra::db::entities::mount::Column::ApplicationId.is_in(app_ids))
        .all(&state.db)
        .await?
        .len();

    Ok(Json(ProjectHomeStats {
        applications: applications.len() as u64,
        composes: composes as u64,
        domains: domains as u64,
        mountings: mountings as u64,
        environments: environments.len() as u64,
    }))
}

/// Onboarding status for the current user.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct OnboardingStatus {
    pub completed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
}

/// Get the current user's onboarding status (proxy-domains task 14).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/projects/onboarding/status",
    operation_id = "project_get_onboarding_status",
    tag = "project",
    responses((status = OK, body = OnboardingStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_onboarding_status(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<OnboardingStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let user =
        oxploy_infra::db::services::auth::find_user_by_id(&state.db, auth.user_id().as_str())
            .await?
            .ok_or_else(|| ApiError::NotFound("user not found".into()))?;
    Ok(Json(OnboardingStatus {
        completed: user.onboarding_completed_at.is_some(),
        completed_at: user.onboarding_completed_at.map(|t| t.to_string()),
    }))
}

/// Mark onboarding complete for the current user.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/projects/onboarding/complete",
    operation_id = "project_complete_onboarding",
    tag = "project",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn complete_onboarding(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    use sea_orm::ActiveModelTrait as _;
    let user =
        oxploy_infra::db::services::auth::find_user_by_id(&state.db, auth.user_id().as_str())
            .await?
            .ok_or_else(|| ApiError::NotFound("user not found".into()))?;
    let mut active: oxploy_infra::db::entities::user::ActiveModel = user.into();
    active.onboarding_completed_at = sea_orm::Set(Some(chrono::Utc::now().naive_utc()));
    active.update(&state.db).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// List projects the current user can see (all projects of their
/// organizations — organization scoping narrows this in auth-org).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/projects/all-for-permissions",
    operation_id = "project_list_projects_for_permissions",
    tag = "project",
    responses((status = OK, body = Vec<ProjectResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_projects_for_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<ProjectResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let items = oxploy_infra::db::services::core::find_all_projects(&state.db).await?;
    Ok(Json(visible_to(&auth, items)))
}

#[cfg(test)]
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
