//! Organization management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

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

#[derive(Debug, Deserialize)]
pub struct CreateOrganizationRequest {
    pub name: String,
    pub owner_id: String,
}

pub async fn create_organization(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateOrganizationRequest>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    let org = oxploy_infra::db::services::core::create_organization(
        &state.db, body.name, body.owner_id,
    ).await?;
    Ok(Json(OrganizationResponse::from(org)))
}

pub async fn get_organization(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    let org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[derive(Debug, Deserialize)]
pub struct UpdateOrganizationRequest {
    pub name: Option<String>,
    pub slug: Option<String>,
}

pub async fn update_organization(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateOrganizationRequest>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    let org = oxploy_infra::db::services::core::update_organization(
        &state.db, &id, body.name, body.slug,
    ).await?;
    Ok(Json(OrganizationResponse::from(org)))
}

pub async fn list_organizations(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<OrganizationResponse>>, ApiError> {
    let orgs = oxploy_infra::db::services::core::find_all_organizations(&state.db).await?;
    Ok(Json(orgs.into_iter().map(OrganizationResponse::from).collect()))
}
