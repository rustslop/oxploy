//! Deployment management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_wildcard_for_single_variants)]

use axum::{extract::{Path, Query, State}, Json};
use serde::{Deserialize, Serialize};
use crate::pagination::PaginatedResponse;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

#[derive(Debug, Serialize)]
pub struct DeploymentResponse {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub status: Option<String>,
    pub log_path: String,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub server_id: Option<String>,
    pub is_preview: Option<bool>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_message: Option<String>,
}

impl From<oxploy_infra::db::entities::deployment::Model> for DeploymentResponse {
    fn from(m: oxploy_infra::db::entities::deployment::Model) -> Self {
        Self {
            id: m.deployment_id,
            title: m.title,
            description: m.description,
            status: m.status.map(|s| format!("{s:?}").to_lowercase()),
            log_path: m.log_path,
            application_id: m.application_id,
            compose_id: m.compose_id,
            server_id: m.server_id,
            is_preview: m.is_preview_deployment,
            created_at: m.created_at,
            started_at: m.started_at,
            finished_at: m.finished_at,
            error_message: m.error_message,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ListDeploymentsQuery {
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

/// List deployments, optionally filtered by application or compose, with pagination.
pub async fn list_deployments(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListDeploymentsQuery>,
) -> Result<Json<PaginatedResponse<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let deps = oxploy_infra::db::services::core::find_all_deployments(&state.db).await?;
    let filtered: Vec<_> = deps
        .into_iter()
        .filter(|d| {
            if let Some(ref app_id) = query.application_id {
                d.application_id.as_ref() == Some(app_id)
            } else if let Some(ref comp_id) = query.compose_id {
                d.compose_id.as_ref() == Some(comp_id)
            } else {
                true
            }
        })
        .map(DeploymentResponse::from)
        .collect();
    let total = filtered.len();
    let params = crate::pagination::PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    Ok(Json(PaginatedResponse::from_slice(filtered, &params, total)))
}

/// Get a deployment by ID.
pub async fn get_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeploymentResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let dep = oxploy_infra::db::services::core::find_deployment_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("deployment {id} not found")))?;
    Ok(Json(DeploymentResponse::from(dep)))
}
