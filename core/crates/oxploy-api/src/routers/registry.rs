//! Registry management endpoints.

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

#[derive(Debug, Serialize)]
pub struct RegistryResponse {
    pub id: String,
    pub registry_name: String,
    pub image_prefix: Option<String>,
    pub username: String,
    pub registry_url: String,
    pub registry_type: String,
    pub organization_id: String,
}

impl From<oxploy_infra::db::entities::registry::Model> for RegistryResponse {
    fn from(m: oxploy_infra::db::entities::registry::Model) -> Self {
        Self {
            id: m.registry_id,
            registry_name: m.registry_name,
            image_prefix: m.image_prefix,
            username: m.username,
            registry_url: m.registry_url,
            registry_type: format!("{:?}", m.registry_type)
                .to_lowercase()
                .replace("selfhosted", "self-hosted"),
            organization_id: m.organization_id,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ListRegistryQuery {
    pub organization_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

#[instrument(skip_all)]
pub async fn list_registries(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListRegistryQuery>,
) -> Result<Json<PaginatedResponse<RegistryResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
    let params = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    if let Some(org_id) = query.organization_id {
        let regs =
            oxploy_infra::db::services::infra::find_registries_by_organization(&state.db, &org_id)
                .await?;
        let items: Vec<RegistryResponse> = regs.into_iter().map(RegistryResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::registry::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        let items: Vec<RegistryResponse> =
            result.data.into_iter().map(RegistryResponse::from).collect();
        Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
    }
}

#[instrument(skip_all)]
pub async fn get_registry(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RegistryResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
    let reg = oxploy_infra::db::services::infra::find_registry_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("registry {id} not found")))?;
    Ok(Json(RegistryResponse::from(reg)))
}

#[derive(Debug, Deserialize, Validate)]
pub struct CreateRegistryRequest {
    #[garde(length(min = 1, max = 100))]
    pub registry_name: String,
    #[garde(skip)]
    pub image_prefix: Option<String>,
    #[garde(length(min = 1, max = 100))]
    pub username: String,
    #[garde(length(min = 1))]
    pub password: String,
    #[garde(url)]
    pub registry_url: String,
    #[garde(length(min = 1))]
    pub registry_type: String,
    #[garde(length(min = 1))]
    pub organization_id: String,
}

#[instrument(skip_all)]
pub async fn create_registry(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRegistryRequest>,
) -> Result<Json<RegistryResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Registry)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::RegistryType;
    let rt = match body.registry_type.to_lowercase().as_str() {
        "cloud" => RegistryType::Cloud,
        _ => RegistryType::SelfHosted,
    };
    let reg = oxploy_infra::db::services::infra::create_registry(
        &state.db,
        body.registry_name,
        body.username,
        body.password,
        body.registry_url,
        rt,
        body.organization_id,
    )
    .await?;
    Ok(Json(RegistryResponse::from(reg)))
}

#[instrument(skip_all)]
pub async fn delete_registry(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Registry)?;
    oxploy_infra::db::services::infra::delete_registry(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
