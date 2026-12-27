//! Azure DevOps Services and Server: the pickers, the connection test and the
//! push service hook (GIT-077).

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::git_provider::{self, GitProviderTestResponse};
use crate::routers::manual_webhook::{self, Delivered, ManualWebhookHost, Push};
use crate::state::AppState;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::application::Model as ApplicationModel;
use oxploy_infra::db::entities::azure_devops;
use oxploy_infra::db::entities::enums::{GitProviderType, SourceType};
use oxploy_infra::db::entities::git_provider::Model as GitProviderModel;
use oxploy_providers::azure::{self, AzureDevOpsClient, BranchUpdate};
use oxploy_providers::webhook::{has_skip_keyword, secret_matches};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// A project of the connected organization.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AzureProjectItem {
    /// Project id.
    pub id: String,
    /// Project name.
    pub name: String,
}

/// A repository of the connected organization.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AzureRepositoryItem {
    /// The project it is in.
    pub project: String,
    /// Repository name.
    pub name: String,
    /// `project/name`.
    pub full_name: String,
    /// Default branch.
    pub default_branch: Option<String>,
}

/// A branch of a repository.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AzureBranchItem {
    /// Branch name.
    pub name: String,
    /// Tip commit id.
    pub commit_sha: String,
}

/// What `GET /azure/{id}/repositories` takes.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AzureRepositoriesParams {
    /// Keep to one project.
    pub project: Option<String>,
}

/// What `GET /azure/{id}/branches` takes.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AzureBranchesParams {
    /// The repository, as `project/repository`.
    pub repo: String,
}

fn name_of(value: &str) -> Result<&str, ApiError> {
    let plain = !value.is_empty()
        && value.len() <= 256
        && value != "."
        && value != ".."
        && !value.chars().any(|c| c.is_control() || c == '/' || c == '\\');
    if plain {
        Ok(value)
    } else {
        Err(ApiError::BadRequest("not an Azure DevOps project or repository name".to_owned()))
    }
}

pub(crate) fn project_and_repository(repo: &str) -> Result<(&str, &str), ApiError> {
    let (project, repository) = repo
        .split_once('/')
        .ok_or_else(|| ApiError::BadRequest("repo must be project/repository".to_owned()))?;
    Ok((name_of(project)?, name_of(repository)?))
}

pub(crate) async fn account_of(
    state: &AppState,
    provider: &GitProviderModel,
) -> Result<azure_devops::Model, ApiError> {
    azure_devops::Entity::find()
        .filter(azure_devops::Column::GitProviderId.eq(&provider.git_provider_id))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("the provider has no Azure DevOps account".to_owned()))
}

pub(crate) fn client_of(
    state: &AppState,
    account: &azure_devops::Model,
) -> Result<AzureDevOpsClient, ApiError> {
    oxploy_infra::outbound::check_url(&account.organization_url)
        .map_err(|why| ApiError::BadRequest(format!("the organization URL is refused: {why}")))?;
    let token = oxploy_jobs::git_token::azure_token(
        state.encryption_key.as_deref().map(Vec::as_slice),
        account,
    )
    .map_err(|error| ApiError::Upstream(error.to_string()))?
    .ok_or_else(|| ApiError::BadRequest("the Azure DevOps account has no token".to_owned()))?;
    let http = oxploy_infra::outbound::guarded_client(
        reqwest::Client::builder().timeout(REQUEST_TIMEOUT),
        0,
    )
    .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(AzureDevOpsClient::new(&account.organization_url, &token, http))
}

async fn client_for_use(
    state: &AppState,
    auth: &AuthUser,
    provider_id: &str,
) -> Result<AzureDevOpsClient, ApiError> {
    let provider = git_provider::provider_for_use(&state.db, auth, provider_id).await?;
    if provider.provider_type != GitProviderType::Azure {
        return Err(ApiError::BadRequest("Provider is not an Azure DevOps provider".to_owned()));
    }
    client_of(state, &account_of(state, &provider).await?)
}

fn upstream(error: oxploy_providers::ProviderError) -> ApiError {
    match error {
        oxploy_providers::ProviderError::NotFound { resource, .. } => {
            ApiError::NotFound(format!("Azure DevOps knows no {resource}"))
        }
        error => ApiError::Upstream(error.to_string()),
    }
}

/// The projects of the organization of a provider.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/azure/{id}/projects",
    operation_id = "azure_list_projects",
    tag = "azure",
    params(("id" = String, Path)),
    responses((status = OK, body = [AzureProjectItem])),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_projects(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<AzureProjectItem>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let client = client_for_use(&state, &auth, &id).await?;
    let projects = client.list_projects().await.map_err(upstream)?;
    Ok(Json(projects.into_iter().map(|p| AzureProjectItem { id: p.id, name: p.name }).collect()))
}

/// The repositories the account of a provider can read.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/azure/{id}/repositories",
    operation_id = "azure_list_repositories",
    tag = "azure",
    params(("id" = String, Path), AzureRepositoriesParams),
    responses((status = OK, body = [AzureRepositoryItem])),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_repositories(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<AzureRepositoriesParams>,
) -> Result<Json<Vec<AzureRepositoryItem>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let project = params.project.as_deref().map(name_of).transpose()?;
    let client = client_for_use(&state, &auth, &id).await?;
    let repositories = client.list_repositories(project).await.map_err(upstream)?;
    Ok(Json(
        repositories
            .into_iter()
            .map(|r| AzureRepositoryItem {
                full_name: format!("{}/{}", r.project, r.name),
                project: r.project,
                name: r.name,
                default_branch: r.default_branch,
            })
            .collect(),
    ))
}

/// The branches of a repository.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/azure/{id}/branches",
    operation_id = "azure_list_branches",
    tag = "azure",
    params(("id" = String, Path), AzureBranchesParams),
    responses((status = OK, body = [AzureBranchItem])),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_branches(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<AzureBranchesParams>,
) -> Result<Json<Vec<AzureBranchItem>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let (project, repository) = project_and_repository(&params.repo)?;
    let client = client_for_use(&state, &auth, &id).await?;
    let branches = client.list_branches(project, repository).await.map_err(upstream)?;
    Ok(Json(
        branches
            .into_iter()
            .map(|b| AzureBranchItem { name: b.name, commit_sha: b.commit_sha })
            .collect(),
    ))
}

/// Read a file of a repository.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/azure/{id}/file",
    operation_id = "azure_read_file",
    tag = "azure",
    params(("id" = String, Path), super::repository_file::ReadFileParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_file(
    auth: AuthUser,
    Path(id): Path<String>,
    Query(params): Query<super::repository_file::ReadFileParams>,
    State(state): State<AppState>,
) -> Result<Json<super::repository_file::RepositoryFileResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let provider = super::repository_file::provider_of(
        &state,
        &auth,
        &id,
        GitProviderType::Azure,
        "Azure DevOps",
    )
    .await?;
    super::repository_file::read(&state, &provider, &params).await.map(Json)
}

pub(crate) async fn test_connection(
    state: &AppState,
    provider: &GitProviderModel,
) -> Result<GitProviderTestResponse, ApiError> {
    let client = match account_of(state, provider).await {
        Ok(account) => client_of(state, &account),
        Err(error) => Err(error),
    };
    let client = match client {
        Ok(client) => client,
        Err(error) => {
            return Ok(GitProviderTestResponse::not_configured(
                provider,
                &git_provider::detail_of(&error),
            ));
        }
    };
    Ok(match client.check_connection().await {
        Ok(count) => GitProviderTestResponse::success(provider, count),
        Err(failure) => GitProviderTestResponse::refused(provider, &failure),
    })
}

/// Handle an Azure DevOps `git.push` service hook.
///
/// Public endpoint. The hook authenticates with HTTP basic authentication
/// whose password is the webhook secret of an Azure DevOps account, which
/// deploys the applications that name that account, or the manual secret of an
/// application with a `git` source. A delivery no secret matches is `401`.
/// Tags and deleted branches deploy nothing.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/azure/webhook",
    operation_id = "azure_webhook",
    tag = "azure",
    responses((status = OK, body = Object)),
)]
pub async fn azure_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let incoming =
        super::webhook_delivery::Incoming::read(ManualWebhookHost::Azure, &headers, &body);
    let answer = received(&state, &headers, &body).await;
    super::webhook_delivery::record(&state, incoming, &answer).await;
    answer
}

fn ignored(message: &str) -> Json<serde_json::Value> {
    Json(serde_json::json!({"status": "ignored", "message": message}))
}

async fn accounts_signed_by(
    state: &AppState,
    password: &str,
) -> Result<Vec<azure_devops::Model>, ApiError> {
    let key = state.encryption_key.as_deref();
    let mut signed = Vec::new();
    for account in azure_devops::Entity::find().all(&state.db).await? {
        let Some(stored) = account.webhook_secret.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        match crate::crypto::decrypt_value(key, stored) {
            Ok(secret) if secret_matches(password, &secret) => signed.push(account),
            Ok(_) => {}
            Err(error) => warn!(
                account = %account.azure_devops_id,
                error = %error,
                "the webhook secret of an Azure DevOps account cannot be read"
            ),
        }
    }
    Ok(signed)
}

async fn manual_secret_known(state: &AppState, password: &str) -> Result<bool, ApiError> {
    let key = state.encryption_key.as_deref();
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    Ok(apps.iter().any(|app| {
        app.manual_webhook_secret_azure
            .as_deref()
            .and_then(|stored| crate::crypto::decrypt_value(key, stored).ok())
            .is_some_and(|secret| secret_matches(password, &secret))
    }))
}

fn deploys_from(
    app: &ApplicationModel,
    account: &azure_devops::Model,
    remote_key: &str,
    branch: &str,
) -> bool {
    if app.source_type != SourceType::Azure
        || app.azure_devops_id.as_deref() != Some(account.azure_devops_id.as_str())
    {
        return false;
    }
    let columns = oxploy_jobs::job::HostColumns::of(app);
    let Some(repository) = columns.repository.as_deref().or(app.repository.as_deref()) else {
        return false;
    };
    let cloned = if oxploy_jobs::deploy::is_own_url(repository) {
        repository.to_owned()
    } else {
        let Some(project) = columns.owner.as_deref().or(app.owner.as_deref()) else {
            return false;
        };
        azure::clone_url(&account.organization_url, project, repository)
    };
    columns.branch.as_deref().or(app.branch.as_deref()) == Some(branch)
        && azure::repository_key(&cloned).as_deref() == Some(remote_key)
}

async fn changed_files(
    state: &AppState,
    account: &azure_devops::Model,
    push: &azure::Push,
    update: &BranchUpdate,
) -> Option<Vec<String>> {
    let base = update.old_commit.as_deref()?;
    let found = match client_of(state, account) {
        Ok(client) => client
            .changed_files(&push.project, &push.repository, base, &update.new_commit)
            .await
            .map_err(upstream),
        Err(error) => Err(error),
    };
    match found {
        Ok(files) => files,
        Err(error) => {
            warn!(
                error = %git_provider::detail_of(&error),
                "the changed files of an Azure DevOps push could not be read; applications with watch paths are deployed without looking at them"
            );
            None
        }
    }
}

async fn received(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Json<serde_json::Value>, ApiError> {
    let password = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(manual_webhook::basic_password)
        .filter(|password| !password.is_empty())
        .ok_or(ApiError::Unauthorized)?;
    let payload: serde_json::Value = serde_json::from_slice(body)
        .map_err(|e| ApiError::BadRequest(format!("Invalid Azure DevOps webhook: {e}")))?;
    let signed = accounts_signed_by(state, &password).await?;
    let authenticated = !signed.is_empty() || manual_secret_known(state, &password).await?;
    if !authenticated {
        return Err(ApiError::Unauthorized);
    }
    if payload["eventType"].as_str() != Some("git.push") {
        return Ok(ignored("Only git.push events deploy"));
    }
    let push = azure::parse_push(&payload).ok_or_else(|| {
        ApiError::BadRequest(
            "the payload names no repository and ref updates: set \"Resource details to send\" \
             to All on the service hook"
                .to_owned(),
        )
    })?;
    if push.updates.is_empty() {
        return Ok(ignored("The push moved no branch"));
    }
    let remote_key = azure::repository_key(&push.remote_url)
        .ok_or_else(|| ApiError::BadRequest("the payload's remoteUrl is not a URL".to_owned()))?;
    let segments: Vec<&str> = push.remote_url.trim_end_matches('/').rsplitn(4, '/').collect();
    let (name_segment, project_segment) = match segments.as_slice() {
        [name, "_git", project, ..] => (*name, format!("{project}/_git")),
        _ => (push.repository.as_str(), format!("{}/_git", push.project)),
    };
    let instance = git_provider::push_host(ManualWebhookHost::Azure, &payload);
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;

    let mut triggered: Vec<String> = Vec::new();
    for update in &push.updates {
        if has_skip_keyword(&update.message) {
            continue;
        }
        let manual = manual_webhook::deliver(
            state,
            ManualWebhookHost::Azure,
            headers,
            body,
            Push {
                owner: Some(&project_segment),
                repository: name_segment,
                branch: &update.branch,
                instance: instance.as_deref(),
            },
            &update.message,
            None,
        )
        .await;
        match manual {
            Ok(Delivered::Answer(Ok(Json(answer)))) => {
                let names = answer["triggered_applications"].as_array();
                triggered.extend(
                    names.into_iter().flatten().filter_map(|n| n.as_str().map(str::to_owned)),
                );
            }
            Ok(Delivered::Answer(Err(error))) => return Err(error),
            Err(error) if signed.is_empty() || !matches!(error, ApiError::Unauthorized) => {
                return Err(error);
            }
            Ok(Delivered::Unsigned) | Err(_) => {}
        }
        for account in &signed {
            let mut matching: Vec<ApplicationModel> = apps
                .iter()
                .filter(|app| deploys_from(app, account, &remote_key, &update.branch))
                .cloned()
                .collect();
            if matching.is_empty() {
                continue;
            }
            let files = if matching.iter().any(|app| app.watch_paths.is_some()) {
                changed_files(state, account, &push, update).await
            } else {
                Some(Vec::new())
            };
            if files.is_none() {
                manual_webhook::ignore_watch_paths(&mut matching);
            }
            triggered.extend(
                git_provider::spawn_deploys_for_apps(
                    state,
                    "Azure DevOps",
                    matching,
                    &files.unwrap_or_default(),
                )
                .await?,
            );
        }
    }

    Ok(Json(serde_json::json!({
        "status": if triggered.is_empty() { "ignored" } else { "triggered" },
        "count": triggered.len(),
        "triggered_applications": triggered,
    })))
}
