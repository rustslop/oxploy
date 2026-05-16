//! Maps to: dokploy/routes/git-providers/gitea.ts
//!
//! Gitea-specific workflow handlers: repository listing, branch listing,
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

/// Query parameters for listing Gitea repositories.
#[derive(Debug, Deserialize)]
pub struct ListGiteaReposParams {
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

/// Query parameters for listing Gitea branches.
#[derive(Debug, Deserialize)]
pub struct ListGiteaBranchesParams {
    /// Gitea repository full name (owner/repo).
    pub repo: String,
}

/// Request body for exchanging an OAuth authorization code for a Gitea access token.
#[derive(Debug, Deserialize)]
pub struct GiteaTokenExchangeRequest {
    /// The authorization code received from Gitea OAuth callback.
    pub code: String,
    /// The redirect URI used in the authorization request.
    pub redirect_uri: String,
}

/// Request body for refreshing a Gitea access token.
#[derive(Debug, Deserialize)]
pub struct GiteaTokenRefreshRequest {
    /// The refresh token.
    pub refresh_token: String,
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// A Gitea repository item returned by `list_repositories`.
#[derive(Debug, Serialize)]
pub struct GiteaRepoItem {
    /// Full name (e.g. `owner/repo`).
    pub full_name: String,
    /// Whether the repo is private.
    pub private: bool,
    /// Default branch.
    pub default_branch: String,
    /// Description.
    pub description: Option<String>,
    /// HTTPS clone URL.
    pub clone_url: String,
    /// SSH clone URL.
    pub ssh_url: String,
}

/// A Gitea branch item.
#[derive(Debug, Serialize)]
pub struct GiteaBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit SHA.
    pub commit_sha: String,
}

/// Gitea token exchange / refresh response.
#[derive(Debug, Serialize)]
pub struct GiteaTokenResponse {
    /// Status of the operation.
    pub status: String,
    /// Human-readable message.
    pub message: String,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// List Gitea repositories accessible to the configured provider.
///
/// Filters git providers by `GitProviderType::Gitea`, queries the `gitea`
/// sub-table for credentials, then calls the Gitea API via
/// [`oxploy_providers::GiteaClient::list_repositories`].
#[instrument(skip_all)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListGiteaReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        })
        .collect();

    if gitea_providers.is_empty() {
        return Ok(Json(serde_json::json!({
            "repositories": [],
            "total": 0,
            "message": "No Gitea providers configured"
        })));
    }

    let mut all_repos = Vec::new();

    for prov in &gitea_providers {
        let gitea_config = match oxploy_infra::db::entities::gitea::Entity::find()
            .filter(
                oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await
        {
            Ok(Some(c)) => c,
            _ => continue,
        };

        let token = match &gitea_config.access_token {
            Some(t) => t.clone(),
            None => continue,
        };

        let client = oxploy_providers::gitea::GiteaClient::new(&gitea_config.gitea_url, &token);

        match client.list_repositories(Some(params.page as u32), Some(params.per_page as u32)).await
        {
            Ok(repos) => {
                for r in repos {
                    all_repos.push(serde_json::json!({
                        "full_name": r.full_name,
                        "private": r.private,
                        "default_branch": r.default_branch,
                        "description": r.description,
                        "clone_url": r.clone_url,
                        "ssh_url": r.ssh_url,
                    }));
                }
            }
            Err(e) => {
                tracing::warn!(provider = %prov.name, error = %e, "Gitea repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(serde_json::json!({
        "repositories": all_repos,
        "total": total,
    })))
}

/// List branches for a Gitea repository.
///
/// Takes the provider ID from the path and the repository (owner/repo)
/// from the query string. Attempts to use [`oxploy_providers::GiteaClient`]
/// if credentials are available on the provider record.
#[instrument(skip_all)]
pub async fn list_branches(
    auth: AuthUser,
    Path(provider_id): Path<String>,
    Query(params): Query<ListGiteaBranchesParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let provider =
        oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &provider_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("Gitea provider {provider_id} not found")))?;

    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
    {
        return Err(ApiError::BadRequest("Provider is not a Gitea provider".to_owned()));
    }

    let gitea_config = oxploy_infra::db::entities::gitea::Entity::find()
        .filter(
            oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&provider.git_provider_id),
        )
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("Gitea config not found for this provider".into()))?;

    let token = gitea_config
        .access_token
        .ok_or_else(|| ApiError::BadRequest("Gitea provider has no access token".into()))?;

    let client = oxploy_providers::gitea::GiteaClient::new(&gitea_config.gitea_url, &token);

    // params.repo is expected as "owner/repo"
    let (owner, repo) = params.repo.split_once('/').unwrap_or((&params.repo, &params.repo));

    match client.list_branches(owner, repo).await {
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

/// Exchange an OAuth authorization code for a Gitea access token.
///
/// Gitea uses OAuth 2.0 authorization code grant:
/// `POST {base_url}/login/oauth/access_token`.
#[instrument(skip_all)]
pub async fn get_access_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GiteaTokenExchangeRequest>,
) -> Result<Json<GiteaTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        })
        .collect();

    if gitea_providers.is_empty() {
        return Err(ApiError::NotFound("No Gitea providers configured".to_owned()));
    }

    for prov in &gitea_providers {
        if let Some(config) = oxploy_infra::db::entities::gitea::Entity::find()
            .filter(
                oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
        {
            let client_id = match &config.client_id {
                Some(id) => id.clone(),
                None => continue,
            };
            let client_secret = match &config.client_secret {
                Some(s) => s.clone(),
                None => continue,
            };

            let token_url =
                format!("{}/login/oauth/access_token", config.gitea_url.trim_end_matches('/'));
            let http = reqwest::Client::new();
            let resp = http
                .post(&token_url)
                .header("Accept", "application/json")
                .form(&[
                    ("grant_type", "authorization_code"),
                    ("code", &body.code),
                    ("redirect_uri", &body.redirect_uri),
                    ("client_id", &client_id),
                    ("client_secret", &client_secret),
                ])
                .send()
                .await;

            match resp {
                Ok(r) if r.status().is_success() => {
                    if let Ok(data) = r.json::<serde_json::Value>().await {
                        let mut active: oxploy_infra::db::entities::gitea::ActiveModel =
                            config.into();
                        if let Some(access) = data.get("access_token").and_then(|v| v.as_str()) {
                            active.access_token = sea_orm::Set(Some(access.to_string()));
                        }
                        if let Some(refresh) = data.get("refresh_token").and_then(|v| v.as_str()) {
                            active.refresh_token = sea_orm::Set(Some(refresh.to_string()));
                        }
                        if let Some(expires) = data.get("expires_in").and_then(|v| v.as_i64()) {
                            active.expires_at = sea_orm::Set(Some(expires as i32));
                        }
                        use sea_orm::ActiveModelTrait;
                        active.update(&state.db).await.map_err(|e| {
                            ApiError::Internal(format!("Failed to save Gitea tokens: {e}"))
                        })?;
                        return Ok(Json(GiteaTokenResponse {
                            status: "ok".to_owned(),
                            message: "Gitea access token obtained and stored".to_owned(),
                        }));
                    }
                }
                Ok(r) => {
                    let status = r.status();
                    let body_text = r.text().await.unwrap_or_default();
                    tracing::warn!(%status, %body_text, "Gitea token exchange failed");
                }
                Err(e) => {
                    tracing::warn!(%e, "Gitea token exchange request failed");
                }
            }
        }
    }

    Err(ApiError::Internal(
        "Could not complete Gitea token exchange — no provider with OAuth credentials found"
            .to_owned(),
    ))
}

/// Refresh an expired Gitea access token.
///
/// Uses Gitea's refresh token grant:
/// `POST {base_url}/login/oauth/access_token` with `grant_type=refresh_token`.
#[instrument(skip_all)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GiteaTokenRefreshRequest>,
) -> Result<Json<GiteaTokenResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        })
        .collect();

    if gitea_providers.is_empty() {
        return Err(ApiError::NotFound("No Gitea providers configured".to_owned()));
    }

    for prov in &gitea_providers {
        if let Some(config) = oxploy_infra::db::entities::gitea::Entity::find()
            .filter(
                oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id),
            )
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
        {
            let client_id = match &config.client_id {
                Some(id) => id.clone(),
                None => continue,
            };
            let client_secret = match &config.client_secret {
                Some(s) => s.clone(),
                None => continue,
            };

            let token_url =
                format!("{}/login/oauth/access_token", config.gitea_url.trim_end_matches('/'));
            let http = reqwest::Client::new();
            let resp = http
                .post(&token_url)
                .header("Accept", "application/json")
                .form(&[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", &body.refresh_token),
                    ("client_id", &client_id),
                    ("client_secret", &client_secret),
                ])
                .send()
                .await;

            match resp {
                Ok(r) if r.status().is_success() => {
                    if let Ok(data) = r.json::<serde_json::Value>().await {
                        let mut active: oxploy_infra::db::entities::gitea::ActiveModel =
                            config.into();
                        if let Some(access) = data.get("access_token").and_then(|v| v.as_str()) {
                            active.access_token = sea_orm::Set(Some(access.to_string()));
                        }
                        if let Some(refresh) = data.get("refresh_token").and_then(|v| v.as_str()) {
                            active.refresh_token = sea_orm::Set(Some(refresh.to_string()));
                        }
                        use sea_orm::ActiveModelTrait;
                        active.update(&state.db).await.map_err(|e| {
                            ApiError::Internal(format!("Failed to save Gitea tokens: {e}"))
                        })?;
                        return Ok(Json(GiteaTokenResponse {
                            status: "ok".to_owned(),
                            message: "Gitea access token refreshed".to_owned(),
                        }));
                    }
                }
                Ok(r) => {
                    let status = r.status();
                    let body_text = r.text().await.unwrap_or_default();
                    tracing::warn!(%status, %body_text, "Gitea token refresh failed");
                }
                Err(e) => {
                    tracing::warn!(%e, "Gitea token refresh request failed");
                }
            }
        }
    }

    Err(ApiError::Internal(
        "Could not refresh Gitea token — no provider with OAuth credentials found".to_owned(),
    ))
}

/// Handle incoming Gitea webhooks.
///
/// Receives raw webhook payload from Gitea, parses the event using the
/// provider library, and triggers a deploy for matching applications on push.
#[instrument(skip_all)]
pub async fn gitea_webhook(
    State(state): State<AppState>,
    auth: AuthUser,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let event = oxploy_providers::gitea::GiteaClient::parse_webhook_payload(&headers, &body, None)
        .map_err(|e| ApiError::BadRequest(format!("Invalid Gitea webhook: {e}")))?;

    tracing::info!(
        kind = ?event.kind,
        repository = %event.repository,
        "received Gitea webhook"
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
            format!("Gitea push to {branch}"),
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
                        tracing::info!(deployment_id = %dep_id, "Gitea webhook deploy completed");
                    }
                    Err(e) => {
                        tracing::error!(deployment_id = %dep_id, error = %e, "Gitea webhook deploy failed");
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

/// Request body for creating a Gitea provider.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateGiteaProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(url)]
    pub gitea_url: String,
    #[garde(length(min = 1, max = 512))]
    pub client_id: String,
    #[garde(length(min = 1, max = 512))]
    pub client_secret: String,
    #[garde(skip)]
    pub organization_id: Option<String>,
    #[garde(skip)]
    pub user_id: Option<String>,
}

/// Gitea provider response item.
#[derive(Debug, Serialize)]
pub struct GiteaProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub gitea_url: String,
    pub created_at: String,
}

/// Create a new Gitea provider.
#[instrument(skip_all)]
pub async fn create_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateGiteaProviderRequest>,
) -> Result<Json<GiteaProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::GitProvider)?;
    body.validate()?;

    let org_id = body.organization_id.clone().unwrap_or_default();
    let user_id = body.user_id.clone().unwrap_or_default();

    let provider = oxploy_infra::db::services::infra::create_git_provider(
        &state.db,
        body.name.clone(),
        oxploy_infra::db::entities::enums::GitProviderType::Gitea,
        org_id,
        user_id,
    )
    .await?;

    // Create the Gitea sub-table record with OAuth credentials.
    let gitea_record = oxploy_infra::db::entities::gitea::ActiveModel {
        git_provider_id: sea_orm::Set(provider.git_provider_id.clone()),
        gitea_url: sea_orm::Set(body.gitea_url.clone()),
        client_id: sea_orm::Set(Some(body.client_id)),
        client_secret: sea_orm::Set(Some(body.client_secret)),
        ..Default::default()
    };
    use sea_orm::ActiveModelTrait;
    gitea_record.insert(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(GiteaProviderResponse {
        id: provider.git_provider_id,
        name: provider.name,
        provider_type: serde_json::to_string(&provider.provider_type).unwrap_or_default(),
        gitea_url: body.gitea_url,
        created_at: provider.created_at,
    }))
}

/// List all Gitea providers.
#[instrument(skip_all)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<GiteaProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitea_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        })
        .collect();

    let mut items = Vec::with_capacity(gitea_providers.len());
    for p in gitea_providers {
        let gitea_url = oxploy_infra::db::entities::gitea::Entity::find()
            .filter(oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&p.git_provider_id))
            .one(&state.db)
            .await
            .ok()
            .flatten()
            .map(|c| c.gitea_url)
            .unwrap_or_default();
        items.push(GiteaProviderResponse {
            id: p.git_provider_id,
            name: p.name,
            provider_type: serde_json::to_string(&p.provider_type).unwrap_or_default(),
            gitea_url,
            created_at: p.created_at,
        });
    }
    Ok(Json(items))
}

/// Request body for updating a Gitea provider.
#[derive(Debug, serde::Deserialize, Validate)]
pub struct UpdateGiteaProviderRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
}

/// Update a Gitea provider by ID.
#[instrument(skip_all)]
pub async fn update_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateGiteaProviderRequest>,
) -> Result<Json<GiteaProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::GitProvider)?;
    body.validate()?;

    let provider = oxploy_infra::db::services::infra::find_git_provider_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Gitea provider {id} not found")))?;

    if !matches!(provider.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea) {
        return Err(ApiError::BadRequest("Provider is not a Gitea provider".to_owned()));
    }

    use sea_orm::{ActiveModelTrait, Set};
    let mut active: oxploy_infra::db::entities::git_provider::ActiveModel = provider.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    let updated = active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;

    let gitea_url = oxploy_infra::db::entities::gitea::Entity::find()
        .filter(oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&updated.git_provider_id))
        .one(&state.db)
        .await
        .ok()
        .flatten()
        .map(|c| c.gitea_url)
        .unwrap_or_default();

    Ok(Json(GiteaProviderResponse {
        id: updated.git_provider_id,
        name: updated.name,
        provider_type: serde_json::to_string(&updated.provider_type).unwrap_or_default(),
        gitea_url,
        created_at: updated.created_at,
    }))
}

/// Get the Gitea URL from the configured Gitea provider.
#[instrument(skip_all)]
pub async fn get_gitea_url(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;
    let gitea_provider = providers
        .into_iter()
        .find(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Gitea)
        });

    match gitea_provider {
        Some(prov) => {
            let gitea_config = oxploy_infra::db::entities::gitea::Entity::find()
                .filter(
                    oxploy_infra::db::entities::gitea::Column::GitProviderId.eq(&prov.git_provider_id),
                )
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;

            let url = gitea_config
                .as_ref()
                .map(|c| c.gitea_url.clone())
                .unwrap_or_default();

            Ok(Json(serde_json::json!({
                "gitea_url": url,
                "provider": prov.name,
            })))
        }
        None => Err(ApiError::NotFound("No Gitea provider configured".to_string())),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // ListGiteaReposParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_gitea_repos_params_all_fields() {
        let json = r#"{"page": 2, "per_page": 10}"#;
        let params: ListGiteaReposParams =
            serde_json::from_str(json).expect("deserialize ListGiteaReposParams");
        assert_eq!(params.page, 2);
        assert_eq!(params.per_page, 10);
    }

    #[test]
    fn list_gitea_repos_params_defaults() {
        let json = r#"{}"#;
        let params: ListGiteaReposParams =
            serde_json::from_str(json).expect("deserialize default ListGiteaReposParams");
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 30);
    }

    // -----------------------------------------------------------------------
    // ListGiteaBranchesParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn list_gitea_branches_params() {
        let json = r#"{"repo": "gitea-org/gitea-app"}"#;
        let params: ListGiteaBranchesParams =
            serde_json::from_str(json).expect("deserialize ListGiteaBranchesParams");
        assert_eq!(params.repo, "gitea-org/gitea-app");
    }

    // -----------------------------------------------------------------------
    // GiteaTokenExchangeRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_token_exchange_request() {
        let json = r#"{
            "code": "auth_code_xyz",
            "redirect_uri": "https://myapp.example.com/gitea/callback"
        }"#;
        let req: GiteaTokenExchangeRequest =
            serde_json::from_str(json).expect("deserialize GiteaTokenExchangeRequest");
        assert_eq!(req.code, "auth_code_xyz");
        assert_eq!(req.redirect_uri, "https://myapp.example.com/gitea/callback");
    }

    // -----------------------------------------------------------------------
    // GiteaTokenRefreshRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_token_refresh_request() {
        let json = r#"{"refresh_token": "gitea_refresh_abc123"}"#;
        let req: GiteaTokenRefreshRequest =
            serde_json::from_str(json).expect("deserialize GiteaTokenRefreshRequest");
        assert_eq!(req.refresh_token, "gitea_refresh_abc123");
    }

    // -----------------------------------------------------------------------
    // GiteaRepoItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_repo_item_serialize_full() {
        let item = GiteaRepoItem {
            full_name: "myorg/myrepo".to_string(),
            private: true,
            default_branch: "main".to_string(),
            description: Some("A private Gitea repo".to_string()),
            clone_url: "https://gitea.example.com/myorg/myrepo.git".to_string(),
            ssh_url: "git@gitea.example.com:myorg/myrepo.git".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize GiteaRepoItem");
        assert_eq!(val["full_name"], "myorg/myrepo");
        assert_eq!(val["private"], true);
        assert_eq!(val["default_branch"], "main");
        assert_eq!(val["description"], "A private Gitea repo");
        assert_eq!(val["clone_url"], "https://gitea.example.com/myorg/myrepo.git");
        assert_eq!(val["ssh_url"], "git@gitea.example.com:myorg/myrepo.git");
    }

    #[test]
    fn gitea_repo_item_serialize_public_no_description() {
        let item = GiteaRepoItem {
            full_name: "public/repo".to_string(),
            private: false,
            default_branch: "master".to_string(),
            description: None,
            clone_url: "https://gitea.example.com/public/repo.git".to_string(),
            ssh_url: "git@gitea.example.com:public/repo.git".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize public GiteaRepoItem");
        assert_eq!(val["private"], false);
        assert_eq!(val["description"], serde_json::Value::Null);
    }

    // -----------------------------------------------------------------------
    // GiteaBranchItem (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_branch_item_serialize() {
        let item = GiteaBranchItem {
            name: "release/v2".to_string(),
            commit_sha: "deadbeef1234".to_string(),
        };
        let val = serde_json::to_value(&item).expect("serialize GiteaBranchItem");
        assert_eq!(val["name"], "release/v2");
        assert_eq!(val["commit_sha"], "deadbeef1234");
    }

    // -----------------------------------------------------------------------
    // GiteaTokenResponse (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn gitea_token_response_serialize_ok() {
        let resp = GiteaTokenResponse {
            status: "ok".to_string(),
            message: "Gitea access token obtained and stored".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GiteaTokenResponse");
        assert_eq!(val["status"], "ok");
        assert_eq!(val["message"], "Gitea access token obtained and stored");
    }

    #[test]
    fn gitea_token_response_serialize_empty() {
        let resp = GiteaTokenResponse { status: String::new(), message: String::new() };
        let val = serde_json::to_value(&resp).expect("serialize empty GiteaTokenResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }
}
