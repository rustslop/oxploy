//! Maps to: dokploy/routes/git-providers/bitbucket.ts
//!
//! Bitbucket-specific workflow handlers: repository listing, branch listing,
//! OAuth token exchange, token refresh, and webhook receiver.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use garde::Validate;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use tracing::instrument;

// ---------------------------------------------------------------------------
// Query / body types
// ---------------------------------------------------------------------------

/// Query parameters for listing Bitbucket repositories.
#[derive(Debug, Deserialize)]
pub struct ListBitbucketReposParams {
    /// Page number (1-based).
    #[serde(default = "default_page")]
    pub page: i64,
    /// Items per page.
    #[serde(default = "default_per_page")]
    pub per_page: i64,
}

fn default_page() -> i64 {
    1
}
fn default_per_page() -> i64 {
    30
}

/// Query parameters for listing Bitbucket branches.
#[derive(Debug, Deserialize)]
pub struct ListBitbucketBranchesParams {
    /// Bitbucket repository slug (workspace/repo-slug).
    pub repo: String,
}

/// Request body for exchanging an OAuth authorization code for a Bitbucket access token.
#[derive(Debug, Deserialize)]
pub struct BitbucketTokenExchangeRequest {
    /// The authorization code received from Bitbucket OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a Bitbucket access token.
#[derive(Debug, Deserialize)]
pub struct BitbucketTokenRefreshRequest {
    /// The refresh token.
    pub refresh_token: String,
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// A Bitbucket repository item returned by `list_repositories`.
#[derive(Debug, Serialize)]
pub struct BitbucketRepoItem {
    /// Full name (e.g. `workspace/repo-slug`).
    pub full_name: String,
    /// Whether the repo is private.
    pub private: bool,
    /// Main branch.
    pub main_branch: String,
    /// Description.
    pub description: Option<String>,
    /// HTTPS clone URL.
    pub clone_url: Option<String>,
}

/// A Bitbucket branch item.
#[derive(Debug, Serialize)]
pub struct BitbucketBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// Bitbucket token exchange / refresh response.
#[derive(Debug, Serialize)]
pub struct BitbucketTokenResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// List Bitbucket repositories accessible to the configured provider.
///
/// Filters git providers by `GitProviderType::Bitbucket`, queries the
/// `bitbucket` sub-table for credentials, then calls the Bitbucket API via
/// [`oxploy_providers::BitbucketClient::list_repositories`].
#[instrument(skip_all)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListBitbucketReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let bitbucket_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Bitbucket)
        })
        .collect();

    if bitbucket_providers.is_empty() {
        return Ok(Json(serde_json::json!({
            "repositories": [],
            "total": 0,
            "message": "No Bitbucket providers configured"
        })));
    }

    let mut all_repos = Vec::new();

    for prov in &bitbucket_providers {
        let bb_config = match oxploy_infra::db::entities::bitbucket::Entity::find()
            .filter(
                oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                    .eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await
        {
            Ok(Some(c)) => c,
            _ => continue,
        };

        let username = match &bb_config.bitbucket_username {
            Some(u) => u.clone(),
            None => continue,
        };
        let app_password = match &bb_config.app_password {
            Some(p) => p.clone(),
            None => continue,
        };

        let client = oxploy_providers::bitbucket::BitbucketClient::new(&username, &app_password);
        let workspace = bb_config.bitbucket_workspace_name.as_deref();

        match client
            .list_repositories(workspace, Some(params.page as u32), Some(params.per_page as u32))
            .await
        {
            Ok(repos) => {
                for r in repos {
                    all_repos.push(serde_json::json!({
                        "full_name": r.full_name,
                        "private": r.private,
                        "main_branch": r.main_branch,
                        "description": r.description,
                        "clone_links": r.clone_links,
                    }));
                }
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "Bitbucket repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(serde_json::json!({
        "repositories": all_repos,
        "total": total,
    })))
}

/// List branches for a Bitbucket repository.
///
/// Takes the provider ID from the path and the repository (workspace/repo-slug)
/// from the query string. Attempts to use [`oxploy_providers::BitbucketClient`]
/// if credentials are available on the provider record.
#[instrument(skip_all)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListBitbucketBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider =
        oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &provider_id)
            .await?
            .ok_or_else(|| {
                ApiError::NotFound(format!("Bitbucket provider {provider_id} not found"))
            })?;

    if !matches!(
        provider.provider_type,
        oxploy_infra::db::entities::enums::GitProviderType::Bitbucket
    ) {
        return Err(ApiError::BadRequest("Provider is not a Bitbucket provider".to_owned()));
    }

    let bb_config = oxploy_infra::db::entities::bitbucket::Entity::find()
        .filter(
            oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                .eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Bitbucket config not found for this provider".into()))?;

    let username = bb_config
        .bitbucket_username
        .ok_or_else(|| ApiError::BadRequest("Bitbucket provider has no username".into()))?;
    let app_password = bb_config
        .app_password
        .ok_or_else(|| ApiError::BadRequest("Bitbucket provider has no app password".into()))?;

    let client = oxploy_providers::bitbucket::BitbucketClient::new(&username, &app_password);

    match client.list_branches(&params.repo).await {
        Ok(branches) => {
            let items: Vec<serde_json::Value> = branches
                .into_iter()
                .map(|b| serde_json::json!({"name": b.name, "commit_sha": b.commit_sha}))
                .collect();
            let total = items.len();
            Ok(Json(serde_json::json!({
                "branches": items,
                "total": total,
                "provider_id": provider_id,
                "repo": params.repo,
            })))
        }
        Err(e) => Ok(Json(serde_json::json!({
            "branches": [],
            "total": 0,
            "error": e.to_string()
        }))),
    }
}

/// Exchange an OAuth authorization code for a Bitbucket access token.
///
/// Bitbucket Cloud uses OAuth 2.0 authorization code grant:
/// `POST https://bitbucket.org/site/oauth2/access_token`.
///
/// Looks up the first Bitbucket provider that has `client_id` and `client_secret`
/// configured, exchanges the code, and stores the resulting tokens.
#[instrument(skip_all)]
pub async fn get_access_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<BitbucketTokenExchangeRequest>,
) -> Result<Json<BitbucketTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let bitbucket_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Bitbucket)
        })
        .collect();

    if bitbucket_providers.is_empty() {
        return Err(ApiError::NotFound("No Bitbucket providers configured".to_owned()));
    }

    let http = reqwest::Client::new();

    for prov in &bitbucket_providers {
        let bb_config = match oxploy_infra::db::entities::bitbucket::Entity::find()
            .filter(
                oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                    .eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
        {
            Some(c) => c,
            None => continue,
        };

        let client_id = match &bb_config.client_id {
            Some(id) => id.clone(),
            None => continue,
        };
        let client_secret = match &bb_config.client_secret {
            Some(s) => s.clone(),
            None => continue,
        };

        match oxploy_providers::bitbucket::BitbucketClient::exchange_code(
            &http,
            &client_id,
            &client_secret,
            &body.code,
            &body.redirect_uri,
        )
        .await
        {
            Ok(token_resp) => {
                let mut active: oxploy_infra::db::entities::bitbucket::ActiveModel =
                    bb_config.into();
                active.access_token = sea_orm::Set(Some(token_resp.access_token));
                if let Some(refresh) = token_resp.refresh_token {
                    active.refresh_token = sea_orm::Set(Some(refresh));
                }
                use sea_orm::ActiveModelTrait;
                active.update(&state.db).await.map_err(|e| {
                    ApiError::Internal(format!("Failed to save Bitbucket OAuth token: {e}"))
                })?;

                tracing::info!(provider = %prov.name, "Bitbucket OAuth token obtained and stored");
                return Ok(Json(BitbucketTokenResponse {
                    status: "ok".to_owned(),
                    message: "Bitbucket access token obtained and stored".to_owned(),
                }));
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "Bitbucket OAuth token exchange failed");
                continue;
            }
        }
    }

    Err(ApiError::Internal(
        "Could not complete Bitbucket OAuth exchange -- no provider with OAuth credentials found"
            .to_owned(),
    ))
}

/// Refresh an expired Bitbucket access token.
///
/// Uses Bitbucket's refresh token grant:
/// `POST https://bitbucket.org/site/oauth2/access_token` with `grant_type=refresh_token`.
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<BitbucketTokenRefreshRequest>,
) -> Result<Json<BitbucketTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let bitbucket_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Bitbucket)
        })
        .collect();

    if bitbucket_providers.is_empty() {
        return Err(ApiError::NotFound("No Bitbucket providers configured".to_owned()));
    }

    let http = reqwest::Client::new();

    for prov in &bitbucket_providers {
        let bb_config = match oxploy_infra::db::entities::bitbucket::Entity::find()
            .filter(
                oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                    .eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
        {
            Some(c) => c,
            None => continue,
        };

        let client_id = match &bb_config.client_id {
            Some(id) => id.clone(),
            None => continue,
        };
        let client_secret = match &bb_config.client_secret {
            Some(s) => s.clone(),
            None => continue,
        };

        match oxploy_providers::bitbucket::BitbucketClient::refresh_access_token(
            &http,
            &client_id,
            &client_secret,
            &body.refresh_token,
        )
        .await
        {
            Ok(token_resp) => {
                let mut active: oxploy_infra::db::entities::bitbucket::ActiveModel =
                    bb_config.into();
                active.access_token = sea_orm::Set(Some(token_resp.access_token));
                if let Some(refresh) = token_resp.refresh_token {
                    active.refresh_token = sea_orm::Set(Some(refresh));
                }
                use sea_orm::ActiveModelTrait;
                active.update(&state.db).await.map_err(|e| {
                    ApiError::Internal(format!("Failed to save Bitbucket refreshed token: {e}"))
                })?;

                tracing::info!(provider = %prov.name, "Bitbucket OAuth token refreshed");
                return Ok(Json(BitbucketTokenResponse {
                    status: "ok".to_owned(),
                    message: "Bitbucket access token refreshed".to_owned(),
                }));
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "Bitbucket token refresh failed");
                continue;
            }
        }
    }

    Err(ApiError::Internal(
        "Could not refresh Bitbucket token -- no provider with OAuth credentials found".to_owned(),
    ))
}

/// Handle incoming Bitbucket webhooks.
///
/// Receives raw webhook payload from Bitbucket, parses the event using the
/// provider library, and triggers a deploy for matching applications on push.
#[instrument(skip_all)]
pub async fn bitbucket_webhook(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let event =
        oxploy_providers::bitbucket::BitbucketClient::parse_webhook_payload(&headers, &body, None)
            .map_err(|e| ApiError::BadRequest(format!("Invalid Bitbucket webhook: {e}")))?;

    tracing::info!(
        kind = ?event.kind,
        repository = %event.repository,
        "received Bitbucket webhook"
    );

    if event.kind != oxploy_providers::webhook::WebhookEventKind::Push {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": format!("{:?}", event.kind),
            "message": "Only push events trigger deploys",
        })));
    }

    let full_name = &event.repository;
    let branch = event.r#ref.as_deref().unwrap_or("");

    if full_name.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "No repository info in payload",
        })));
    }

    let parts: Vec<&str> = full_name.splitn(2, '/').collect();
    let (payload_owner, payload_repo) = if parts.len() == 2 {
        (parts[0], parts[1])
    } else {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "Invalid repository format",
        })));
    };

    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let matching: Vec<_> = apps
        .into_iter()
        .filter(|app| {
            let repo_match = app.owner.as_deref() == Some(payload_owner)
                && app.repository.as_deref() == Some(payload_repo);
            let branch_match = app.branch.as_deref() == Some(branch);
            repo_match && branch_match
        })
        .collect();

    if matching.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": format!("No applications found for {full_name} branch {branch}"),
        })));
    }

    let mut triggered = Vec::new();

    for app in matching {
        let app_name = app.app_name.clone();

        let deployment = oxploy_infra::db::services::core::create_deployment(
            &state.db,
            format!("Bitbucket push to {branch}"),
            format!("/etc/oxploy/logs/{app_name}/deploy.log"),
            Some(app.application_id.clone()),
            None,
        )
        .await;

        if let Ok(deployment) = deployment {
            let build_type: oxploy_domain::types::BuildType = app.build_type.into();
            let job = oxploy_jobs::job::DeployJob {
                deployment_id: deployment.deployment_id.clone(),
                application_id: app.application_id.clone(),
                environment_id: app.environment_id.clone(),
                build_type,
                source_type: format!("{:?}", app.source_type).to_lowercase(),
                docker_image: app.docker_image.clone(),
                registry_url: app.registry_url.clone(),
                registry_id: app.registry_id.clone(),
                repository: app.repository.clone(),
                owner: app.owner.clone(),
                branch: app.branch.clone(),
                build_path: app.build_path.clone(),
                dockerfile: app.dockerfile.clone(),
                docker_build_stage: app.docker_build_stage.clone(),
                build_args: app.build_args.clone(),
                build_secrets: app.build_secrets.clone(),
                command: app.command.clone(),
                args: app.args.as_ref().map(|v| v.to_string()),
                replicas: app.replicas,
                enable_submodules: app.enable_submodules,
                clean_cache: app.clean_cache,
                app_name: app.app_name.clone(),
                server_id: app.server_id.clone(),
                internal_port: None,
                is_preview: false,
                preview_deployment_id: None,
                log_path: deployment.log_path.clone(),
                ssh_key_path: None,
                git_token: None,
                gitea_url: None,
                stop_grace_period_swarm: None,
                ulimits_swarm: None,
                    mounts: None,
                    health_check: None,
                    networks: None,
                    placement_constraints: None,
                    ports: None,
                    memory_limit: None,
                    cpu_limit: None,
                    memory_reservation: None,
                    cpu_reservation: None,
            };

            let db = state.db.clone();
            let docker = state.docker.clone();
            let dep_id = deployment.deployment_id.clone();
            tokio::spawn(async move {
                let deploy_future =
                    Box::pin(oxploy_jobs::deploy::run_application_deploy(&db, &docker, job));
                match deploy_future.await {
                    Ok(_) => {
                        tracing::info!(deployment_id = %dep_id, "Bitbucket webhook deploy completed");
                    }
                    Err(e) => {
                        tracing::error!(deployment_id = %dep_id, error = %e, "Bitbucket webhook deploy failed");
                        let _ = oxploy_infra::db::services::core::update_deployment_status(
                            &db,
                            &dep_id,
                            oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                        )
                        .await;
                    }
                }
            });

            triggered.push(app_name);
        }
    }

    Ok(Json(serde_json::json!({
        "status": "triggered",
        "triggered_applications": triggered,
        "count": triggered.len(),
    })))
}

/// Test Bitbucket provider connection.
///
/// Maps to: `dokploy/server/api/routers/bitbucket.ts` -> `testConnection`
#[instrument(skip_all)]
pub async fn test_bitbucket_connection(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let bitbucket_provider = providers
        .into_iter()
        .find(|p| {
            matches!(
                p.provider_type,
                oxploy_infra::db::entities::enums::GitProviderType::Bitbucket
            )
        });

    match bitbucket_provider {
        Some(prov) => {
            use oxploy_infra::db::entities::bitbucket::Entity;
            let bitbucket_config = Entity::find()
                .filter(
                    oxploy_infra::db::entities::bitbucket::Column::GitProviderId
                        .eq(&prov.git_provider_id),
                )
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;

            let has_token = bitbucket_config
                .as_ref()
                .and_then(|c| c.access_token.as_ref())
                .is_some();

            Ok(Json(serde_json::json!({
                "status": if has_token { "ok" } else { "error" },
                "provider": prov.name,
                "has_token": has_token,
            })))
        }
        None => Err(ApiError::NotFound("No Bitbucket provider configured".to_string())),
    }
}

/// Request body for creating a Bitbucket provider.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateBitbucketProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub bitbucket_username: String,
    #[garde(length(min = 1, max = 255))]
    pub app_password: String,
    #[garde(skip)]
    pub bitbucket_workspace_name: Option<String>,
    #[garde(skip)]
    pub organization_id: Option<String>,
    #[garde(skip)]
    pub user_id: Option<String>,
}

/// Bitbucket provider response item.
#[derive(Debug, Serialize)]
pub struct BitbucketProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub created_at: String,
}

/// Create a new Bitbucket provider.
#[instrument(skip_all)]
pub async fn create_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateBitbucketProviderRequest>,
) -> Result<Json<BitbucketProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    body.validate()?;

    let org_id = body.organization_id.clone().unwrap_or_default();
    let user_id = body.user_id.clone().unwrap_or_default();

    let provider = oxploy_infra::db::services::infra::create_git_provider(
        &state.db,
        body.name.clone(),
        oxploy_infra::db::entities::enums::GitProviderType::Bitbucket,
        org_id,
        user_id,
    )
    .await?;

    // Create the Bitbucket sub-table record.
    let bb_record = oxploy_infra::db::entities::bitbucket::ActiveModel {
        git_provider_id: sea_orm::Set(provider.git_provider_id.clone()),
        bitbucket_username: sea_orm::Set(Some(body.bitbucket_username)),
        app_password: sea_orm::Set(Some(body.app_password)),
        bitbucket_workspace_name: sea_orm::Set(body.bitbucket_workspace_name),
        ..Default::default()
    };
    use sea_orm::ActiveModelTrait;
    bb_record.insert(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(BitbucketProviderResponse {
        id: provider.git_provider_id,
        name: provider.name,
        provider_type: serde_json::to_string(&provider.provider_type).unwrap_or_default(),
        created_at: provider.created_at,
    }))
}

/// List all Bitbucket providers.
#[instrument(skip_all)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<BitbucketProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let bb_providers: Vec<BitbucketProviderResponse> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Bitbucket)
        })
        .map(|p| BitbucketProviderResponse {
            id: p.git_provider_id,
            name: p.name,
            provider_type: serde_json::to_string(&p.provider_type).unwrap_or_default(),
            created_at: p.created_at,
        })
        .collect();
    Ok(Json(bb_providers))
}

/// Request body for updating a Bitbucket provider.
#[derive(Debug, serde::Deserialize, Validate)]
pub struct UpdateBitbucketProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
}

/// Update a Bitbucket provider by ID.
#[instrument(skip_all)]
pub async fn update_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateBitbucketProviderRequest>,
) -> Result<Json<BitbucketProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::GitProvider)?;
    body.validate()?;

    let provider = oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Bitbucket provider {id} not found")))?;

    if !matches!(
        provider.provider_type,
        oxploy_infra::db::entities::enums::GitProviderType::Bitbucket
    ) {
        return Err(ApiError::BadRequest("Provider is not a Bitbucket provider".to_owned()));
    }

    use sea_orm::{ActiveModelTrait, Set};
    let mut active: oxploy_infra::db::entities::git_provider::ActiveModel = provider.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    let updated = active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(BitbucketProviderResponse {
        id: updated.git_provider_id,
        name: updated.name,
        provider_type: serde_json::to_string(&updated.provider_type).unwrap_or_default(),
        created_at: updated.created_at,
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // ListBitbucketReposParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_bitbucket_repos_params_all_fields() {
        let json = r#"{"page": 5, "per_page": 25}"#;
        let params: ListBitbucketReposParams =
            serde_json::from_str(json).expect("deserialize ListBitbucketReposParams");
        assert_eq!(params.page, 5);
        assert_eq!(params.per_page, 25);
    }

    #[test]
    fn list_bitbucket_repos_params_defaults() {
        let json = r#"{}"#;
        let params: ListBitbucketReposParams =
            serde_json::from_str(json).expect("deserialize default ListBitbucketReposParams");
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 30);
    }

    // -----------------------------------------------------------------------
    // ListBitbucketBranchesParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_bitbucket_branches_params() {
        let json = r#"{"repo": "my-workspace/my-repo-slug"}"#;
        let params: ListBitbucketBranchesParams =
            serde_json::from_str(json).expect("deserialize ListBitbucketBranchesParams");
        assert_eq!(params.repo, "my-workspace/my-repo-slug");
    }

    // -----------------------------------------------------------------------
    // BitbucketTokenExchangeRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_token_exchange_request() {
        let json = r#"{
            "code": "bb_auth_code_999",
            "redirect_uri": "https://myapp.example.com/bitbucket/callback"
        }"#;
        let req: BitbucketTokenExchangeRequest =
            serde_json::from_str(json).expect("deserialize BitbucketTokenExchangeRequest");
        assert_eq!(req.code, "bb_auth_code_999");
        assert_eq!(req.redirect_uri, "https://myapp.example.com/bitbucket/callback");
    }

    // -----------------------------------------------------------------------
    // BitbucketTokenRefreshRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_token_refresh_request() {
        let json = r#"{"refresh_token": "bb_refresh_tok_123"}"#;
        let req: BitbucketTokenRefreshRequest =
            serde_json::from_str(json).expect("deserialize BitbucketTokenRefreshRequest");
        assert_eq!(req.refresh_token, "bb_refresh_tok_123");
    }

    // -----------------------------------------------------------------------
    // BitbucketRepoItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_repo_item_serialize_full() {
        let item = BitbucketRepoItem {
            full_name: "myworkspace/myrepo".to_string(),
            private: true,
            main_branch: "main".to_string(),
            description: Some("A Bitbucket repository".to_string()),
            clone_url: Some("https://bitbucket.org/myworkspace/myrepo.git".to_string()),
        };
        let val = serde_json::to_value(&item).expect("serialize BitbucketRepoItem");
        assert_eq!(val["full_name"], "myworkspace/myrepo");
        assert_eq!(val["private"], true);
        assert_eq!(val["main_branch"], "main");
        assert_eq!(val["description"], "A Bitbucket repository");
        assert_eq!(val["clone_url"], "https://bitbucket.org/myworkspace/myrepo.git");
    }

    #[test]
    fn bitbucket_repo_item_serialize_public_no_description_no_clone() {
        let item = BitbucketRepoItem {
            full_name: "workspace/public-repo".to_string(),
            private: false,
            main_branch: "develop".to_string(),
            description: None,
            clone_url: None,
        };
        let val = serde_json::to_value(&item).expect("serialize public BitbucketRepoItem");
        assert_eq!(val["private"], false);
        assert_eq!(val["description"], serde_json::Value::Null);
        assert_eq!(val["clone_url"], serde_json::Value::Null);
    }

    // -----------------------------------------------------------------------
    // BitbucketBranchItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_branch_item_serialize() {
        let item = BitbucketBranchItem {
            name: "feature/bitbucket-auth".to_string(),
            commit_sha: "ff00aabbccdd".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize BitbucketBranchItem");
        assert_eq!(val["name"], "feature/bitbucket-auth");
        assert_eq!(val["commit_sha"], "ff00aabbccdd");
    }

    // -----------------------------------------------------------------------
    // BitbucketTokenResponse (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn bitbucket_token_response_serialize_not_applicable() {
        let resp = BitbucketTokenResponse {
            status: "not_applicable".to_string(),
            message: "Bitbucket integration uses app password authentication, not OAuth."
                .to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize BitbucketTokenResponse");
        assert_eq!(val["status"], "not_applicable");
        assert_eq!(
            val["message"],
            "Bitbucket integration uses app password authentication, not OAuth."
        );
    }

    #[test]
    fn bitbucket_token_response_serialize_empty() {
        let resp = BitbucketTokenResponse { status: String::new(), message: String::new() };
        let val = serde_json::to_value(&resp).expect("serialize empty BitbucketTokenResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }
}
