//! Environment management endpoints.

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
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize, utoipa::ToSchema)]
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
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateEnvironmentRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// Optional explicit project id. The path segment wins unless this
    /// conflicts with it (then 422/400). The admin FE sends `{name}` only.
    #[garde(skip)]
    #[serde(default)]
    pub project_id: Option<String>,
}

async fn lock_project_names(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
    name: &str,
    except: Option<&str>,
) -> Result<sea_orm::DatabaseTransaction, ApiError> {
    use sea_orm::{ConnectionTrait as _, TransactionTrait as _};
    let tx = db.begin().await?;
    tx.execute(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT pg_advisory_xact_lock(hashtext($1))",
        [format!("environment-names:{project_id}").into()],
    ))
    .await?;
    let taken = oxploy_infra::db::services::core::find_environments_by_project(db, project_id)
        .await?
        .into_iter()
        .any(|env| {
            except != Some(env.environment_id.as_str())
                && env.name.to_lowercase() == name.to_lowercase()
        });
    if taken {
        return Err(ApiError::Conflict(format!(
            "the project already has an environment named {name}"
        )));
    }
    Ok(tx)
}

fn checked_name(name: &str) -> Result<String, ApiError> {
    oxploy_domain::environment_name::normalize(name)
        .map_err(|reason| super::field_validation_error("name", reason.to_owned()))
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/projects/{projectId}/environments",
    operation_id = "environment_create_environment",
    tag = "environment",
    params(("projectId" = String, Path)),
    request_body = CreateEnvironmentRequest,
    responses((status = OK, body = EnvironmentResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateEnvironmentRequest>,
) -> Result<Json<EnvironmentResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Environment)?;
    body.validate()?;
    if let Some(body_project) = &body.project_id
        && body_project != &project_id
    {
        return Err(ApiError::BadRequest(
            "body project_id conflicts with the path projectId".into(),
        ));
    }
    super::ownership::project(&auth, &state.db, &project_id).await?;
    let name = checked_name(&body.name)?;
    let lock = lock_project_names(&state.db, &project_id, &name, None).await?;
    let env =
        oxploy_infra::db::services::core::create_environment(&state.db, name, project_id).await?;
    lock.commit().await?;
    Ok(Json(EnvironmentResponse::from(env)))
}

/// List a project's environments, scoped to that project.
///
/// J-17 (run 6): the nested per-project route previously ignored the path
/// project and paginated the WHOLE environment table, so every project's
/// environments leaked into the Projects-page navigation (audit live proof:
/// a foreign `project_id` row returned inside the list). Honor the scoping.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/projects/{projectId}/environments",
    operation_id = "environment_list_environments",
    tag = "environment",
    params(("projectId" = String, Path), PaginationParams),
    responses((status = OK, body = PaginatedResponse<EnvironmentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_environments(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<EnvironmentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Environment)?;
    let project = oxploy_infra::db::services::core::find_project_by_id(&state.db, &project_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {project_id} not found")))?;
    auth.require_org_match(&project.organization_id, &format!("project {project_id}"))?;
    if !auth.can_access_project(&project.project_id) {
        return Err(ApiError::NotFound(format!("project {project_id} not found")));
    }
    let envs: Vec<_> =
        oxploy_infra::db::services::core::find_environments_by_project(&state.db, &project_id)
            .await?
            .into_iter()
            .filter(|e| auth.can_access_environment(&e.environment_id))
            .collect();
    let total = envs.len();
    let items: Vec<EnvironmentResponse> = envs.into_iter().map(EnvironmentResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for duplicating an environment.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    post,
    path = "/environments/{id}/duplicate",
    operation_id = "environment_duplicate_environment",
    tag = "environment",
    params(("id" = String, Path)),
    request_body = DuplicateEnvironmentRequest,
    responses((status = OK, body = EnvironmentResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn duplicate_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DuplicateEnvironmentRequest>,
) -> Result<Json<EnvironmentResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Environment)?;
    body.validate()?;

    let source = super::ownership::environment(&auth, &state.db, &id, Action::Create).await?;
    let name = checked_name(&body.name)?;
    let lock = lock_project_names(&state.db, &source.project_id, &name, None).await?;
    let new_env = oxploy_infra::db::services::core::duplicate_environment(
        &state.db,
        &source.environment_id,
        name,
        body.description,
    )
    .await?;
    lock.commit().await?;

    Ok(Json(EnvironmentResponse::from(new_env)))
}

/// Request body for updating an environment.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateEnvironmentRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
}

/// Update an environment by ID (proxy-domains task 13).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/environments/{id}",
    operation_id = "environment_update_environment",
    tag = "environment",
    params(("id" = String, Path)),
    request_body = UpdateEnvironmentRequest,
    responses((status = OK, body = EnvironmentResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateEnvironmentRequest>,
) -> Result<Json<EnvironmentResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Environment)?;
    body.validate()?;
    let existing = super::ownership::environment(&auth, &state.db, &id, Action::Update).await?;

    use sea_orm::ActiveModelTrait as _;
    let renamed = match body.name.as_deref() {
        Some(name) => {
            let name = checked_name(name)?;
            let lock = lock_project_names(
                &state.db,
                &existing.project_id,
                &name,
                Some(&existing.environment_id),
            )
            .await?;
            Some((name, lock))
        }
        None => None,
    };
    let mut active: oxploy_infra::db::entities::environment::ActiveModel = existing.into();
    let lock = renamed.map(|(name, lock)| {
        active.name = sea_orm::Set(name);
        lock
    });
    if let Some(description) = body.description {
        active.description = sea_orm::Set(crate::routers::proxy_sync::non_empty(description));
    }
    let updated = active.update(&state.db).await?;
    if let Some(lock) = lock {
        lock.commit().await?;
    }
    Ok(Json(EnvironmentResponse::from(updated)))
}

/// Remove an environment by ID — refused while services still reference it
/// or when it is the project's last/default environment.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/environments/{id}",
    operation_id = "environment_delete_environment",
    tag = "environment",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Environment)?;
    let existing = super::ownership::environment(&auth, &state.db, &id, Action::Delete).await?;

    let apps = oxploy_infra::db::services::core::find_applications_by_environment(
        &state.db,
        &existing.environment_id,
    )
    .await?;
    let composes = oxploy_infra::db::services::core::find_composes_by_environment(
        &state.db,
        &existing.environment_id,
    )
    .await?;
    if !apps.is_empty() || !composes.is_empty() {
        return Err(ApiError::Conflict(
            "environment still contains applications or composes".into(),
        ));
    }
    if existing.is_default {
        return Err(ApiError::Conflict("the default environment cannot be removed".into()));
    }

    use sea_orm::EntityTrait as _;
    oxploy_infra::db::entities::environment::Entity::delete_by_id(existing.environment_id)
        .exec(&state.db)
        .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Query for environment search.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SearchEnvironmentsQuery {
    pub q: String,
    pub project_id: Option<String>,
}

/// Search environments by name substring (case-insensitive).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/environments/search",
    operation_id = "environment_search_environments",
    tag = "environment",
    params(SearchEnvironmentsQuery),
    responses((status = OK, body = Vec<EnvironmentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn search_environments(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<SearchEnvironmentsQuery>,
) -> Result<Json<Vec<EnvironmentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Environment)?;
    use sea_orm::{ColumnTrait as _, EntityTrait as _, QueryFilter as _};
    let needle = query.q.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let mut select = oxploy_infra::db::entities::environment::Entity::find()
        .filter(oxploy_infra::db::entities::environment::Column::Name.contains(&needle));
    if let Some(project_id) = &query.project_id {
        select = select
            .filter(oxploy_infra::db::entities::environment::Column::ProjectId.eq(project_id));
    }
    let allowed = auth.allowed_environment_ids(&state.db).await?;
    let items = select.all(&state.db).await?;
    Ok(Json(
        items
            .into_iter()
            .filter(|env| allowed.as_ref().is_none_or(|ids| ids.contains(&env.environment_id)))
            .map(EnvironmentResponse::from)
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_environment_response_serialization() {
        let resp = EnvironmentResponse {
            id: "env_01".to_string(),
            name: "production".to_string(),
            description: Some("Prod env".to_string()),
            project_id: "proj_01".to_string(),
            is_default: true,
            created_at: "2025-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "env_01");
        assert_eq!(json["name"], "production");
        assert_eq!(json["is_default"], true);
    }

    #[test]
    fn test_create_environment_request_deserialize() {
        let json = r#"{"name":"staging"}"#;
        let req: CreateEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "staging");
        assert!(req.project_id.is_none());
    }

    #[test]
    fn test_create_environment_request_explicit_project() {
        let json = r#"{"name":"staging","project_id":"proj_01"}"#;
        let req: CreateEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.project_id.as_deref(), Some("proj_01"));
    }

    #[test]
    fn test_duplicate_environment_request_deserialize() {
        let json = r#"{"name":"staging-copy","description":"Cloned staging"}"#;
        let req: DuplicateEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "staging-copy");
        assert_eq!(req.description, Some("Cloned staging".to_string()));
    }

    #[test]
    fn test_duplicate_environment_request_no_desc() {
        let json = r#"{"name":"staging-copy"}"#;
        let req: DuplicateEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert!(req.description.is_none());
    }
}
