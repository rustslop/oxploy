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
use sea_orm::Set;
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

// ---------------------------------------------------------------------------
// Single environment CRUD and search
// ---------------------------------------------------------------------------

/// Get a single environment by ID.
#[instrument(skip_all)]
pub async fn get_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<EnvironmentResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Environment)?;
    let env = oxploy_infra::db::services::core::find_environment_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("environment {id} not found")))?;
    Ok(Json(EnvironmentResponse::from(env)))
}

/// Request body for updating an environment.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateEnvironmentRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(skip)]
    pub description: Option<String>,
}

/// Update an environment.
#[instrument(skip_all)]
pub async fn update_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateEnvironmentRequest>,
) -> Result<Json<EnvironmentResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Environment)?;
    body.validate()?;

    let existing = oxploy_infra::db::services::core::find_environment_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("environment {id} not found")))?;

    use oxploy_infra::db::entities::environment::ActiveModel;
    use sea_orm::ActiveModelTrait;

    let mut active: ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(description) = body.description {
        active.description = Set(Some(description));
    }

    let updated = active.update(&state.db).await?;
    Ok(Json(EnvironmentResponse::from(updated)))
}

/// Remove an environment.
#[instrument(skip_all)]
pub async fn remove_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Environment)?;

    use oxploy_infra::db::entities::environment::Entity;
    use sea_orm::EntityTrait;

    Entity::delete_by_id(id.clone())
        .exec(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    tracing::info!(environment_id = %id, "environment deleted");
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Query parameters for searching environments.
#[derive(Debug, Deserialize)]
pub struct SearchEnvironmentsQuery {
    pub q: Option<String>,
    pub project_id: Option<String>,
    pub page: Option<usize>,
    pub per_page: Option<usize>,
}

/// Search environments with filters.
#[instrument(skip_all)]
pub async fn search_environments(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<SearchEnvironmentsQuery>,
) -> Result<Json<PaginatedResponse<EnvironmentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Environment)?;

    let params = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };

    use oxploy_infra::db::entities::environment::{Column, Entity};
    use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder};

    let mut condition = Condition::all();

    if let Some(ref q) = query.q {
        condition = condition.add(Column::Name.like(format!("%{q}%")));
    }
    if let Some(ref project_id) = query.project_id {
        condition = condition.add(Column::ProjectId.eq(project_id));
    }

    let envs = Entity::find()
        .filter(condition)
        .order_by_asc(Column::Name)
        .all(&state.db)
        .await?;

    let items: Vec<EnvironmentResponse> = envs.into_iter().map(EnvironmentResponse::from).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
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
        let json = r#"{"name":"staging","project_id":"proj_01"}"#;
        let req: CreateEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "staging");
        assert_eq!(req.project_id, "proj_01");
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
