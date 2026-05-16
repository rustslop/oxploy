//! Deployment management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_wildcard_for_single_variants)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::PaginatedResponse;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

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
    pub server_id: Option<String>,
    pub status: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

/// List deployments, optionally filtered by application or compose, with pagination.
#[instrument(skip_all)]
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
                if d.application_id.as_ref() != Some(app_id) {
                    return false;
                }
            }
            if let Some(ref comp_id) = query.compose_id {
                if d.compose_id.as_ref() != Some(comp_id) {
                    return false;
                }
            }
            if let Some(ref srv_id) = query.server_id {
                if d.server_id.as_ref() != Some(srv_id) {
                    return false;
                }
            }
            if let Some(ref status) = query.status {
                let matches = d
                    .status
                    .as_ref()
                    .is_some_and(|s| format!("{s:?}").to_lowercase() == status.to_lowercase());
                if !matches {
                    return false;
                }
            }
            true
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
#[instrument(skip_all)]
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

/// List deployments for a specific application.
#[instrument(skip_all)]
pub async fn list_by_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let deps =
        oxploy_infra::db::services::core::find_deployments_by_application(&state.db, &id).await?;
    Ok(Json(deps.into_iter().map(DeploymentResponse::from).collect()))
}

/// List deployments for a specific compose.
#[instrument(skip_all)]
pub async fn list_by_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let deps = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ComposeId.eq(id))
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list deployments: {e}")))?;
    Ok(Json(deps.into_iter().map(DeploymentResponse::from).collect()))
}

/// List deployments for a specific server.
#[instrument(skip_all)]
pub async fn list_by_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let deps = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ServerId.eq(id))
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list deployments: {e}")))?;
    Ok(Json(deps.into_iter().map(DeploymentResponse::from).collect()))
}

/// List all deployments across services (centralized view).
#[instrument(skip_all)]
pub async fn list_centralized(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<crate::pagination::PaginationParams>,
) -> Result<Json<PaginatedResponse<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::deployment::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<DeploymentResponse> =
        result.data.into_iter().map(DeploymentResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Kill a running deployment process.
#[instrument(skip_all)]
pub async fn kill_process(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Deployment)?;
    let dep = oxploy_infra::db::services::core::find_deployment_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("deployment {id} not found")))?;

    // Attempt to stop the associated Docker container
    if let Some(ref app_id) = dep.application_id {
        if let Ok(Some(app)) =
            oxploy_infra::db::services::core::find_application_by_id(&state.db, app_id).await
        {
            let _ = state.docker.stop_container(&app.app_name, Some(10)).await;
        }
    } else if let Some(ref compose_id) = dep.compose_id {
        if let Ok(Some(compose)) =
            oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id).await
        {
            let _ = state.docker.stop_container(&compose.app_name, Some(10)).await;
        }
    }

    // Cancel the deployment
    oxploy_infra::db::services::core::update_deployment_status(
        &state.db,
        &id,
        oxploy_infra::db::entities::enums::DeploymentStatus::Cancelled,
    )
    .await?;

    // Reset application/compose status if applicable
    if let Some(ref app_id) = dep.application_id {
        let _ = oxploy_infra::db::services::core::update_application_status(
            &state.db,
            app_id,
            oxploy_infra::db::entities::enums::ApplicationStatus::Idle,
        )
        .await;
    } else if let Some(ref compose_id) = dep.compose_id {
        if let Ok(Some(compose)) =
            oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id).await
        {
            use sea_orm::{ActiveModelTrait, Set};
            let mut active: oxploy_infra::db::entities::compose::ActiveModel = compose.into();
            active.compose_status = Set(oxploy_infra::db::entities::enums::ApplicationStatus::Idle);
            let _ = active.update(&state.db).await;
        }
    }

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Remove a deployment record.
#[instrument(skip_all)]
pub async fn remove_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Deployment)?;
    oxploy_infra::db::services::core::delete_deployment(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Read deployment log file.
#[instrument(skip_all)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let dep = oxploy_infra::db::services::core::find_deployment_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("deployment {id} not found")))?;

    let logs = tokio::fs::read_to_string(&dep.log_path).await.unwrap_or_else(|_| String::new());

    Ok(Json(serde_json::json!({
        "logs": logs,
        "logPath": dep.log_path
    })))
}

/// List deployments filtered by deployment type.
///
/// The `type` path parameter accepts: `application`, `compose`, or `preview`.
#[instrument(skip_all)]
pub async fn list_by_type(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(deployment_type): Path<String>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let deps = oxploy_infra::db::services::core::find_all_deployments(&state.db).await?;

    let filtered: Vec<DeploymentResponse> = deps
        .into_iter()
        .filter(|d| match deployment_type.as_str() {
            "application" => d.application_id.is_some() && d.compose_id.is_none(),
            "compose" => d.compose_id.is_some(),
            "preview" => d.is_preview_deployment.is_some_and(|v| v),
            _ => false,
        })
        .map(DeploymentResponse::from)
        .collect();

    Ok(Json(filtered))
}

/// List deployments that are currently in the queue (running or pending).
#[instrument(skip_all)]
pub async fn queue_list(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let deps = oxploy_infra::db::services::core::find_all_deployments(&state.db).await?;

    let queued: Vec<DeploymentResponse> = deps
        .into_iter()
        .filter(|d| {
            d.status.is_some_and(|s| {
                matches!(
                    s,
                    oxploy_infra::db::entities::enums::DeploymentStatus::Running
                )
            })
        })
        .map(DeploymentResponse::from)
        .collect();

    Ok(Json(queued))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn test_deployment_response_from_model() {
        let model = oxploy_infra::db::entities::deployment::Model {
            deployment_id: "dep-123".to_string(),
            title: "test deploy".to_string(),
            description: Some("a test".to_string()),
            status: Some(oxploy_infra::db::entities::enums::DeploymentStatus::Running),
            log_path: "/var/log/deploy.log".to_string(),
            pid: Some("12345".to_string()),
            application_id: Some("app-1".to_string()),
            compose_id: None,
            server_id: None,
            is_preview_deployment: Some(false),
            preview_deployment_id: None,
            created_at: "2024-01-01T00:00:00Z".to_string(),
            started_at: Some("2024-01-01T00:00:01Z".to_string()),
            finished_at: None,
            error_message: None,
            schedule_id: None,
            backup_id: None,
            rollback_id: None,
            volume_backup_id: None,
            build_server_id: None,
        };
        let resp = DeploymentResponse::from(model);
        assert_eq!(resp.id, "dep-123");
        assert_eq!(resp.title, "test deploy");
        assert!(resp.application_id.is_some());
        assert!(resp.compose_id.is_none());
    }

    #[test]
    fn test_deployment_response_fields() {
        let model = oxploy_infra::db::entities::deployment::Model {
            deployment_id: "dep-456".to_string(),
            title: "compose deploy".to_string(),
            description: None,
            status: Some(oxploy_infra::db::entities::enums::DeploymentStatus::Done),
            log_path: "/var/log/compose.log".to_string(),
            pid: None,
            application_id: None,
            compose_id: Some("compose-1".to_string()),
            server_id: Some("server-1".to_string()),
            is_preview_deployment: None,
            preview_deployment_id: None,
            created_at: "2024-06-01T00:00:00Z".to_string(),
            started_at: None,
            finished_at: Some("2024-06-01T00:01:00Z".to_string()),
            error_message: None,
            schedule_id: None,
            backup_id: None,
            rollback_id: None,
            volume_backup_id: None,
            build_server_id: None,
        };
        let resp = DeploymentResponse::from(model);
        assert_eq!(resp.id, "dep-456");
        assert!(resp.application_id.is_none());
        assert_eq!(resp.compose_id, Some("compose-1".to_string()));
        assert_eq!(resp.server_id, Some("server-1".to_string()));
    }

    #[test]
    fn test_list_deployments_query_deserialize_with_status() {
        let raw = r#"{"status":"running","application_id":"app-1","page":1}"#;
        let req: ListDeploymentsQuery = serde_json::from_str(raw).unwrap();
        assert_eq!(req.status, Some("running".to_string()));
        assert_eq!(req.application_id, Some("app-1".to_string()));
    }

    #[test]
    fn test_list_deployments_query_deserialize_with_server_id() {
        let raw = r#"{"server_id":"srv-1","status":"done"}"#;
        let req: ListDeploymentsQuery = serde_json::from_str(raw).unwrap();
        assert_eq!(req.server_id, Some("srv-1".to_string()));
        assert_eq!(req.status, Some("done".to_string()));
    }

    #[test]
    fn test_list_deployments_query_deserialize_empty() {
        let raw = r#"{}"#;
        let req: ListDeploymentsQuery = serde_json::from_str(raw).unwrap();
        assert!(req.application_id.is_none());
        assert!(req.compose_id.is_none());
        assert!(req.server_id.is_none());
        assert!(req.status.is_none());
        assert!(req.page.is_none());
        assert!(req.per_page.is_none());
    }

    #[test]
    fn test_deployment_status_format_matches_filter() {
        let status = oxploy_infra::db::entities::enums::DeploymentStatus::Running;
        let formatted = format!("{status:?}").to_lowercase();
        assert_eq!(formatted, "running");

        let status = oxploy_infra::db::entities::enums::DeploymentStatus::Cancelled;
        let formatted = format!("{status:?}").to_lowercase();
        assert_eq!(formatted, "cancelled");
    }
}
