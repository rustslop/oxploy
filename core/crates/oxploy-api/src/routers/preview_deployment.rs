//! Preview deployment endpoints (PR-based preview environments).

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::{Path, Query, State}, Json};
use garde::Validate;
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

/// Response for preview deployment resources.
#[derive(Debug, Serialize)]
pub struct PreviewDeploymentResponse {
    pub id: String,
    pub branch: String,
    pub pull_request_id: String,
    pub pull_request_number: String,
    pub pull_request_url: String,
    pub pull_request_title: String,
    pub app_name: String,
    pub application_id: String,
    pub status: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::preview_deployment::Model> for PreviewDeploymentResponse {
    fn from(m: oxploy_infra::db::entities::preview_deployment::Model) -> Self {
        Self {
            id: m.preview_deployment_id,
            branch: m.branch,
            pull_request_id: m.pull_request_id,
            pull_request_number: m.pull_request_number,
            pull_request_url: m.pull_request_url,
            pull_request_title: m.pull_request_title,
            app_name: m.app_name,
            application_id: m.application_id,
            status: serde_json::to_string(&m.preview_status).unwrap_or_default(),
            created_at: m.created_at,
        }
    }
}

/// List preview deployments by application ID.
pub async fn list_preview_deployments(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PreviewDeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::PreviewDeployment)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::preview_deployment::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<PreviewDeploymentResponse> = result.data.into_iter().map(PreviewDeploymentResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a preview deployment.
#[derive(Debug, Deserialize, Validate)]
pub struct CreatePreviewDeploymentRequest {
    #[garde(length(min = 1, max = 255))]
    pub branch: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_id: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_number: String,
    #[garde(length(min = 1, max = 1000))]
    pub pull_request_url: String,
    #[garde(length(max = 255))]
    pub pull_request_title: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_comment_id: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub application_id: String,
}

/// Create a new preview deployment.
pub async fn create_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePreviewDeploymentRequest>,
) -> Result<Json<PreviewDeploymentResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::PreviewDeployment)?;
    body.validate()?;
    let preview = oxploy_infra::db::services::infra::create_preview_deployment(
        &state.db,
        body.branch,
        body.pull_request_id,
        body.pull_request_number,
        body.pull_request_url,
        body.pull_request_title,
        body.pull_request_comment_id,
        body.app_name,
        body.application_id,
    )
    .await?;

    Ok(Json(PreviewDeploymentResponse::from(preview)))
}

/// Get a preview deployment by ID.
pub async fn get_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PreviewDeploymentResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::PreviewDeployment)?;
    let preview = oxploy_infra::db::services::infra::find_preview_deployment_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("preview deployment {id} not found")))?;
    Ok(Json(PreviewDeploymentResponse::from(preview)))
}

/// Delete a preview deployment by ID.
pub async fn delete_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::PreviewDeployment)?;
    oxploy_infra::db::services::infra::delete_preview_deployment(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
