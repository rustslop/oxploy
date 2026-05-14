//! Volume/file mount configuration endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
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

/// Response for mount resources.
#[derive(Debug, Serialize)]
pub struct MountResponse {
    pub id: String,
    pub mount_type: String,
    pub host_path: Option<String>,
    pub volume_name: Option<String>,
    pub file_path: Option<String>,
    pub content: Option<String>,
    pub service_type: String,
    pub mount_path: String,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
}

impl From<oxploy_infra::db::entities::mount::Model> for MountResponse {
    fn from(m: oxploy_infra::db::entities::mount::Model) -> Self {
        Self {
            id: m.mount_id,
            mount_type: serde_json::to_string(&m.mount_type).unwrap_or_default(),
            host_path: m.host_path,
            volume_name: m.volume_name,
            file_path: m.file_path,
            content: m.content,
            service_type: serde_json::to_string(&m.service_type).unwrap_or_default(),
            mount_path: m.mount_path,
            application_id: m.application_id,
            compose_id: m.compose_id,
        }
    }
}

/// List all mounts.
#[instrument(skip_all)]
pub async fn list_mounts(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<MountResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::mount::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<MountResponse> = result.data.into_iter().map(MountResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a mount.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateMountRequest {
    #[garde(length(min = 1, max = 255))]
    pub mount_type: String,
    #[garde(length(min = 1, max = 255))]
    pub service_type: String,
    #[garde(length(min = 1, max = 500))]
    pub mount_path: String,
    #[garde(skip)]
    pub application_id: Option<String>,
    #[garde(skip)]
    pub compose_id: Option<String>,
    #[garde(length(max = 500))]
    pub host_path: Option<String>,
    #[garde(length(max = 255))]
    pub volume_name: Option<String>,
    #[garde(length(max = 500))]
    pub file_path: Option<String>,
    #[garde(skip)]
    pub content: Option<String>,
}

/// Create a new mount.
#[instrument(skip_all)]
pub async fn create_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateMountRequest>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::{MountType, ServiceType};

    let mount_type = match body.mount_type.as_str() {
        "bind" => MountType::Bind,
        "volume" => MountType::Volume,
        _ => MountType::File,
    };
    let service_type = match body.service_type.as_str() {
        "application" => ServiceType::Application,
        "postgres" => ServiceType::Postgres,
        "mysql" => ServiceType::Mysql,
        "mariadb" => ServiceType::Mariadb,
        "mongo" => ServiceType::Mongo,
        "redis" => ServiceType::Redis,
        "compose" => ServiceType::Compose,
        _ => ServiceType::Application,
    };

    let item = oxploy_infra::db::services::infra::create_mount(
        &state.db,
        mount_type,
        service_type,
        body.mount_path,
        body.application_id,
        body.compose_id,
        body.host_path,
        body.volume_name,
        body.file_path,
        body.content,
    )
    .await?;
    Ok(Json(MountResponse::from(item)))
}

/// Get a mount by ID.
#[instrument(skip_all)]
pub async fn get_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MountResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = oxploy_infra::db::services::infra::find_mount_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("mount {id} not found")))?;
    Ok(Json(MountResponse::from(item)))
}

/// Delete a mount by ID.
#[instrument(skip_all)]
pub async fn delete_mount(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::infra::delete_mount(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
