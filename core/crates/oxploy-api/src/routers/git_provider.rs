//! Git provider configuration endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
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

/// Response for git provider resources.
#[derive(Debug, Serialize)]
pub struct GitProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub organization_id: String,
    pub user_id: String,
    pub shared_with_organization: bool,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::git_provider::Model> for GitProviderResponse {
    fn from(m: oxploy_infra::db::entities::git_provider::Model) -> Self {
        Self {
            id: m.git_provider_id,
            name: m.name,
            provider_type: serde_json::to_string(&m.provider_type).unwrap_or_default(),
            organization_id: m.organization_id,
            user_id: m.user_id,
            shared_with_organization: m.shared_with_organization,
            created_at: m.created_at,
        }
    }
}

/// List git providers by organization ID.
#[instrument(skip_all)]
pub async fn list_git_providers(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<GitProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::git_provider::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<GitProviderResponse> =
        result.data.into_iter().map(GitProviderResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a git provider.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateGitProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1))]
    pub provider_type: String,
    #[garde(length(min = 1))]
    pub organization_id: String,
    #[garde(length(min = 1))]
    pub user_id: String,
}

/// Create a new git provider.
#[instrument(skip_all)]
pub async fn create_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateGitProviderRequest>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::GitProviderType;

    let provider_type = match body.provider_type.as_str() {
        "gitlab" => GitProviderType::Gitlab,
        "bitbucket" => GitProviderType::Bitbucket,
        "gitea" => GitProviderType::Gitea,
        _ => GitProviderType::Github,
    };

    let provider = oxploy_infra::db::services::infra::create_git_provider(
        &state.db,
        body.name,
        provider_type,
        body.organization_id,
        body.user_id,
    )
    .await?;

    Ok(Json(GitProviderResponse::from(provider)))
}

/// Get a git provider by ID.
#[instrument(skip_all)]
pub async fn get_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GitProviderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let provider = oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("git provider {id} not found")))?;
    Ok(Json(GitProviderResponse::from(provider)))
}

/// Delete a git provider by ID.
#[instrument(skip_all)]
pub async fn delete_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::GitProvider)?;
    oxploy_infra::db::services::infra::delete_git_provider(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
