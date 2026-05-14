//! SSH key management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::crypto;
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
pub struct SshKeyResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub public_key: String,
    pub last_used_at: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::ssh_key::Model> for SshKeyResponse {
    fn from(m: oxploy_infra::db::entities::ssh_key::Model) -> Self {
        Self {
            id: m.ssh_key_id,
            name: m.name,
            description: m.description,
            public_key: m.public_key,
            last_used_at: m.last_used_at,
            created_at: m.created_at,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ListSshKeysQuery {
    pub organization_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

impl ListSshKeysQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

#[instrument(skip_all)]
pub async fn list_ssh_keys(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListSshKeysQuery>,
) -> Result<Json<PaginatedResponse<SshKeyResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::SshKey)?;
    let params = query.pagination();
    if let Some(org_id) = query.organization_id {
        let keys =
            oxploy_infra::db::services::infra::find_ssh_keys_by_organization(&state.db, &org_id)
                .await?;
        let items: Vec<SshKeyResponse> = keys.into_iter().map(SshKeyResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::ssh_key::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        let items: Vec<SshKeyResponse> =
            result.data.into_iter().map(SshKeyResponse::from).collect();
        Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
    }
}

#[instrument(skip_all)]
pub async fn get_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SshKeyResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::SshKey)?;
    let key = oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("ssh_key {id} not found")))?;
    Ok(Json(SshKeyResponse::from(key)))
}

#[instrument(skip_all)]
pub async fn delete_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::SshKey)?;
    oxploy_infra::db::services::infra::delete_ssh_key(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

#[derive(Debug, Deserialize, Validate)]
pub struct CreateSshKeyRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(length(min = 1))]
    pub public_key: String,
    #[garde(skip)]
    pub organization_id: Option<String>,
}

#[instrument(skip_all)]
pub async fn create_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSshKeyRequest>,
) -> Result<Json<SshKeyResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::SshKey)?;
    body.validate()?;
    let org_id = body.organization_id.unwrap_or_else(|| "default".to_string());
    let enc_private_key = crypto::encrypt_value(state.encryption_key.as_deref(), &String::new())
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let key = oxploy_infra::db::services::infra::create_ssh_key(
        &state.db,
        body.name,
        enc_private_key,
        body.public_key,
        org_id,
    )
    .await?;
    Ok(Json(SshKeyResponse::from(key)))
}
