//! Organization management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{extract::{Path, Query, State}, Json};
use crate::pagination::{PaginatedResponse, PaginationParams};
use garde::Validate;
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

#[derive(Debug, Serialize)]
pub struct OrganizationResponse {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
    pub logo: Option<String>,
    pub owner_id: String,
}

impl From<oxploy_infra::db::entities::organization::Model> for OrganizationResponse {
    fn from(m: oxploy_infra::db::entities::organization::Model) -> Self {
        Self {
            id: m.id,
            name: m.name,
            slug: m.slug,
            logo: m.logo,
            owner_id: m.owner_id,
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
pub struct CreateOrganizationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(skip)]
    pub owner_id: String,
}

pub async fn create_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateOrganizationRequest>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Organization)?;
    body.validate()?;
    let org = oxploy_infra::db::services::core::create_organization(
        &state.db, body.name, body.owner_id,
    ).await?;
    Ok(Json(OrganizationResponse::from(org)))
}

pub async fn get_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    let org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[derive(Debug, Deserialize, Validate)]
pub struct UpdateOrganizationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 255))]
    pub slug: Option<String>,
}

pub async fn update_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateOrganizationRequest>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Organization)?;
    body.validate()?;
    let org = oxploy_infra::db::services::core::update_organization(
        &state.db, &id, body.name, body.slug,
    ).await?;
    Ok(Json(OrganizationResponse::from(org)))
}

pub async fn list_organizations(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<OrganizationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    let result = oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::organization::Entity>(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<OrganizationResponse> = result.data.into_iter().map(OrganizationResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}
