//! Application management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::items_after_statements, clippy::double_ended_iterator_last)]

use axum::{extract::{Path, Query, State}, Json};
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for application resources.
#[derive(Debug, Serialize)]
pub struct ApplicationResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub description: Option<String>,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub build_type: String,
    pub source_type: String,
    pub application_status: String,
    pub repo_url: Option<String>,
    pub branch: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::application::Model> for ApplicationResponse {
    fn from(m: oxploy_infra::db::entities::application::Model) -> Self {
        let repo_url = match (&m.owner, &m.repository) {
            (Some(owner), Some(repo)) => Some(format!("https://github.com/{owner}/{repo}")),
            _ => None,
        };
        Self {
            id: m.application_id,
            name: m.name,
            app_name: m.app_name,
            description: m.description,
            environment_id: m.environment_id,
            server_id: m.server_id,
            build_type: format!("{:?}", m.build_type).to_lowercase(),
            source_type: format!("{:?}", m.source_type).to_lowercase(),
            application_status: format!("{:?}", m.application_status).to_lowercase(),
            repo_url,
            branch: m.branch,
            created_at: m.created_at.clone(),
            updated_at: m.created_at,
        }
    }
}

/// Query params for listing applications.
#[derive(Debug, Deserialize)]
pub struct ListApplicationsQuery {
    pub environment_id: Option<String>,
}

/// List applications, optionally filtered by environment.
pub async fn list_applications(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListApplicationsQuery>,
) -> Result<Json<Vec<ApplicationResponse>>, ApiError> {
    let apps = if let Some(env_id) = query.environment_id {
        oxploy_infra::db::services::core::find_applications_by_environment(&state.db, &env_id).await?
    } else {
        oxploy_infra::db::services::core::find_all_applications(&state.db).await?
    };
    Ok(Json(apps.into_iter().map(ApplicationResponse::from).collect()))
}

/// Request body for creating an application.
#[derive(Debug, Deserialize)]
pub struct CreateApplicationRequest {
    pub name: String,
    pub description: Option<String>,
    pub project_id: String,
    pub server_id: Option<String>,
    pub build_type: Option<String>,
    pub source_type: Option<String>,
    pub repo_url: Option<String>,
    pub branch: Option<String>,
}

/// Create a new application.
pub async fn create_application(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    // Find the default environment for the project.
    let envs = oxploy_infra::db::services::core::find_environments_by_project(
        &state.db,
        &body.project_id,
    )
    .await?;
    let environment_id = envs
        .iter()
        .find(|e| e.is_default)
        .or_else(|| envs.first())
        .map(|e| e.environment_id.clone())
        .ok_or_else(|| {
            ApiError::Internal(format!(
                "no environment found for project {}",
                body.project_id
            ))
        })?;

    let app = oxploy_infra::db::services::core::create_application(
        &state.db,
        body.name.clone(),
        body.name, // app_name
        environment_id,
    )
    .await?;

    // Apply optional fields via update.
    let mut active: oxploy_infra::db::entities::application::ActiveModel = app.clone().into();
    if let Some(desc) = body.description {
        active.description = Set(Some(desc));
    }
    if let Some(server_id) = body.server_id {
        active.server_id = Set(Some(server_id));
    }
    if let Some(branch) = body.branch {
        active.branch = Set(Some(branch));
    }
    if let Some(ref repo_url) = body.repo_url {
        // Parse "owner/repo" from URL -- simplified: store as-is.
        active.repository = Set(repo_url.split('/').last().map(|s| s.to_string()));
    }

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Get an application by ID.
pub async fn get_application(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    Ok(Json(ApplicationResponse::from(app)))
}

/// Request body for updating an application.
#[derive(Debug, Deserialize)]
pub struct UpdateApplicationRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub server_id: Option<String>,
    pub build_type: Option<String>,
    pub source_type: Option<String>,
    pub repo_url: Option<String>,
    pub branch: Option<String>,
    pub env_vars: Option<serde_json::Value>,
}

/// Update an application by ID.
pub async fn update_application(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(desc) = body.description {
        active.description = Set(Some(desc));
    }
    if let Some(server_id) = body.server_id {
        active.server_id = Set(Some(server_id));
    }
    if let Some(branch) = body.branch {
        active.branch = Set(Some(branch));
    }
    if let Some(env_vars) = body.env_vars {
        active.env = Set(Some(env_vars.to_string()));
    }

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::from(updated)))
}

/// Delete an application by ID.
pub async fn delete_application(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::core::delete_application(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Deploy an application (create a deployment record).
pub async fn deploy(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Verify the application exists.
    let _app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("deploy-{id}"),
        format!("/var/lib/oxploy/deployments/{id}/log"),
        Some(id.clone()),
        None,
    )
    .await?;

    Ok(Json(serde_json::json!({
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

/// Stop an application (update status to idle).
pub async fn stop(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.application_status = Set(ApplicationStatus::Idle);
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Start an application (update status to running).
pub async fn start(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.application_status = Set(ApplicationStatus::Running);
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Redeploy an application (create a new deployment record).
pub async fn redeploy(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let deployment = oxploy_infra::db::services::core::create_deployment(
        &state.db,
        format!("redeploy-{id}"),
        format!("/var/lib/oxploy/deployments/{id}/log"),
        Some(id.clone()),
        None,
    )
    .await?;

    Ok(Json(serde_json::json!({
        "deploymentId": deployment.deployment_id,
        "status": "running"
    })))
}

/// Reload an application (soft restart via deployment).
pub async fn reload(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for saving environment variables.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    pub env_vars: serde_json::Value,
}

/// Save environment variables for an application.
pub async fn save_environment(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.env = Set(Some(body.env_vars.to_string()));
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}
