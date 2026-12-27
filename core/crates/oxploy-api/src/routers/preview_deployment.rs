//! Preview deployment endpoints (PR-based preview environments).

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::routers::git_provider::detail_of;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::application::Model as ApplicationModel;
use oxploy_infra::db::entities::preview_deployment::Model as PreviewModel;
use oxploy_infra::server::ServerContext;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect, TransactionTrait};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for preview deployment resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PreviewDeploymentResponse {
    pub id: String,
    pub branch: String,
    pub pull_request_id: String,
    pub pull_request_number: String,
    pub pull_request_url: String,
    pub pull_request_title: String,
    pub app_name: String,
    pub application_id: String,
    pub status: String,
    pub created_at: String,
    /// The image tag of a preview made from a tag.
    pub docker_tag: Option<String>,
}

impl From<oxploy_infra::db::entities::preview_deployment::Model> for PreviewDeploymentResponse {
    fn from(m: oxploy_infra::db::entities::preview_deployment::Model) -> Self {
        Self {
            id: m.preview_deployment_id,
            branch: m.branch,
            pull_request_id: m.pull_request_id,
            pull_request_number: m.pull_request_number,
            pull_request_url: m.pull_request_url,
            pull_request_title: m.pull_request_title,
            app_name: m.app_name,
            application_id: m.application_id,
            status: format!("{:?}", m.preview_status).to_lowercase(),
            created_at: m.created_at,
            docker_tag: m.docker_tag,
        }
    }
}

async fn preview_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<PreviewModel, ApiError> {
    let missing = || ApiError::NotFound(format!("preview deployment {id} not found"));
    let preview = oxploy_infra::db::services::infra::find_preview_deployment_by_id(db, id)
        .await?
        .ok_or_else(missing)?;
    super::ownership::application(auth, db, &preview.application_id, action).await.map_err(
        |error| match error {
            ApiError::NotFound(_) => missing(),
            other => other,
        },
    )?;
    Ok(preview)
}

/// List preview deployments by application ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/preview-deployments",
    operation_id = "preview_deployment_list_preview_deployments",
    tag = "preview_deployment",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<PreviewDeploymentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_preview_deployments(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PreviewDeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::PreviewDeployment)?;
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    if !visible.unrestricted() {
        let mine: Vec<PreviewDeploymentResponse> =
            oxploy_infra::db::entities::preview_deployment::Entity::find()
                .all(&state.db)
                .await?
                .into_iter()
                .filter(|preview| visible.service(&preview.application_id))
                .map(PreviewDeploymentResponse::from)
                .collect();
        let total = mine.len();
        return Ok(Json(PaginatedResponse::from_slice(mine, &params, total)));
    }
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::preview_deployment::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<PreviewDeploymentResponse> =
        result.data.into_iter().map(PreviewDeploymentResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a preview deployment.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreatePreviewDeploymentRequest {
    #[garde(length(min = 1, max = 255))]
    pub branch: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_id: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_number: String,
    #[garde(length(min = 1, max = 1000))]
    pub pull_request_url: String,
    #[garde(length(max = 255))]
    pub pull_request_title: String,
    #[garde(length(min = 1, max = 255))]
    pub pull_request_comment_id: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub application_id: String,
}

/// Create a new preview deployment.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/preview-deployments",
    operation_id = "preview_deployment_create_preview_deployment",
    tag = "preview_deployment",
    request_body = CreatePreviewDeploymentRequest,
    responses((status = OK, body = PreviewDeploymentResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePreviewDeploymentRequest>,
) -> Result<Json<PreviewDeploymentResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::PreviewDeployment)?;
    super::ownership::application(&auth, &state.db, &body.application_id, Action::Create).await?;
    body.validate()?;
    let preview = oxploy_infra::db::services::infra::create_preview_deployment(
        &state.db,
        body.branch,
        body.pull_request_id,
        body.pull_request_number,
        body.pull_request_url,
        body.pull_request_title,
        body.pull_request_comment_id,
        body.app_name,
        body.application_id,
    )
    .await?;

    Ok(Json(PreviewDeploymentResponse::from(preview)))
}

/// Get a preview deployment by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/preview-deployments/{id}",
    operation_id = "preview_deployment_get_preview_deployment",
    tag = "preview_deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = PreviewDeploymentResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PreviewDeploymentResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::PreviewDeployment)?;
    let preview = preview_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(PreviewDeploymentResponse::from(preview)))
}

/// Delete a preview deployment by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/preview-deployments/{id}",
    operation_id = "preview_deployment_delete_preview_deployment",
    tag = "preview_deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_preview_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::PreviewDeployment)?;
    let preview = preview_for(&auth, &state.db, &id, Action::Delete).await?;
    let app = oxploy_infra::db::services::core::find_application_by_id(
        &state.db,
        &preview.application_id,
    )
    .await?;
    match app {
        Some(app) => {
            tear_down_preview(&state, &app, &preview).await.map_err(ApiError::Upstream)?;
        }
        None => {
            oxploy_infra::db::services::infra::delete_preview_deployment(&state.db, &id).await?;
        }
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Application-scoped preview deployment lifecycle endpoints
// ---------------------------------------------------------------------------

/// Request body for triggering a preview deploy from PR info.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PreviewDeployRequest {
    /// The branch name being previewed.
    #[garde(length(min = 1, max = 255))]
    pub branch: String,
    /// The full commit SHA to deploy.
    #[garde(length(min = 1, max = 64))]
    pub commit_sha: String,
    /// The pull request number.
    #[garde(range(min = 1))]
    pub pull_request_number: u64,
    /// The address of the pull request, over `http` or `https`. It is written
    /// on the row of a new preview where the application names no repository the
    /// address is built from (PRV-021).
    #[garde(length(max = 1000))]
    pub pull_request_url: Option<String>,
    /// Whether to auto-destroy this preview when the PR closes.
    ///
    /// Defaults to `true` if omitted.
    #[serde(default = "default_auto_destroy")]
    #[garde(skip)]
    pub auto_destroy: bool,
}

fn default_auto_destroy() -> bool {
    true
}

/// Response returned after triggering a preview deployment.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PreviewDeployResponse {
    /// The queued job ID.
    pub job_id: String,
    /// The preview deployment ID.
    pub preview_id: String,
    /// The generated subdomain for the preview.
    pub subdomain: String,
    /// Where the preview answers once its deploy is done: one address for
    /// each of the application's domains through its URL template, else the
    /// subdomain under the wildcard domain.
    pub addresses: Vec<String>,
    /// The lifecycle state of the preview.
    pub status: String,
}

/// What a preview deploy builds, and what the build may be given.
#[derive(Debug)]
pub(crate) struct PreviewBuild {
    /// The branch of the pull request the preview was made from.
    pub branch: String,
    /// The commit to build, when one is named: the clone is pinned to it, else
    /// it builds the head of `branch`.
    pub commit_sha: Option<String>,
    /// The pull request whose head `commit_sha` is, when that head is on no
    /// branch of the repository (PRV-014).
    ///
    /// It is one from a fork. The clone then takes no branch and fetches the
    /// head where GitHub keeps it.
    pub pull_request_head: Option<u64>,
    /// The author of the pull request is no collaborator of the repository
    /// (PRV-015).
    ///
    /// The build then runs code of anyone's. It gets the application's
    /// `previewEnv` overlay alone, and none of the production build args and
    /// build secrets.
    pub is_public_pull_request: bool,
    /// The GitHub account whose App installation GitHub was asked of the pull
    /// request through, where the clone takes a token of it (PRV-022).
    ///
    /// It is set for an application with a `git` source on github.com alone:
    /// the application names no account, so the job carries the one whose
    /// installation may read the repository. A `github` source takes the
    /// account of its application, as every deploy of it does.
    pub github_id: Option<String>,
    /// The image a preview of a Docker application made from a tag runs.
    pub docker_image: Option<String>,
}

impl PreviewBuild {
    /// What a request or a preview row names alone: `branch`, pinned to
    /// `commit_sha` when one is named, with nothing asked of GitHub. It is
    /// what an application that names no GitHub repository builds, since
    /// there is none to ask.
    fn unpinned(branch: impl Into<String>, commit_sha: Option<String>) -> Self {
        Self {
            branch: branch.into(),
            commit_sha,
            pull_request_head: None,
            is_public_pull_request: false,
            github_id: None,
            docker_image: None,
        }
    }
}

/// What the preview of pull request `pr_number` of `owner/repo` builds when it
/// is made by hand or deployed again: what a webhook builds for it (PRV-017).
///
/// GitHub is asked, through the App installation that speaks for the
/// repository (`pull_request_of` in [`super::github`]), what the head of the
/// pull request is and whether it comes from a fork. The branch built is the one
/// GitHub names the head of the pull request on, else `branch`.
///
/// A pull request of the repository itself is built as before: from
/// `commit_sha` where one is named, else from the head of its branch. One
/// from a fork gets the verdict a webhook gives it, asked through the account
/// that answered of the pull request alone (`fork_preview_through` in
/// [`super::github`], PRV-023): one the application gives no preview answers
/// [`ApiError::Conflict`] with the reason, and nothing is queued; one that is
/// built is pinned to the head GitHub names, which the clone fetches where
/// GitHub keeps it (PRV-014), and is built as a public one when its author is
/// no collaborator (PRV-015).
///
/// What a manual preview asks GitHub of one pull request: grouped so
/// the seam variant stays a three-argument call.
pub(crate) struct GithubPreviewAsk<'a> {
    /// The base repository's owner.
    pub owner: &'a str,
    /// The base repository's name.
    pub repo: &'a str,
    /// The pull request number.
    pub pr_number: u64,
    /// The branch the request names, where GitHub gives none.
    pub branch: &'a str,
    /// The commit the request names, where GitHub gives none better.
    pub commit_sha: Option<String>,
    /// The GitHub accounts to ask, in turn.
    pub ask: &'a (dyn Fn(&oxploy_infra::db::entities::github::Model) -> bool + Sync),
}

/// `owner/repo` is what the columns of a GitHub application name, and what a
/// `git` source is cloned from on github.com, as its clone reads the repository
/// ([`github_repository_of`]); an application that names neither is not asked.
///
/// Returns what GitHub said of the pull request, and what is built.
async fn github_preview_build(
    state: &AppState,
    app: &ApplicationModel,
    owner: &str,
    repo: &str,
    pr_number: u64,
    branch: &str,
    commit_sha: Option<String>,
) -> Result<(oxploy_providers::github::PullRequest, PreviewBuild), ApiError> {
    github_preview_build_with_filter(
        state,
        app,
        GithubPreviewAsk {
            owner,
            repo,
            pr_number,
            branch,
            commit_sha,
            ask: &crate::routers::github::on_github_itself,
        },
    )
    .await
}

/// [`github_preview_build`] with the GitHub accounts to ask given
/// instead of only those on GitHub itself: the seam the in-crate tests
/// ask through a fake enterprise account with. Production asks through
/// [`crate::routers::github::on_github_itself`] alone.
async fn github_preview_build_with_filter(
    state: &AppState,
    app: &ApplicationModel,
    request: GithubPreviewAsk<'_>,
) -> Result<(oxploy_providers::github::PullRequest, PreviewBuild), ApiError> {
    let GithubPreviewAsk { owner, repo, pr_number, branch, commit_sha, ask } = request;
    let (pull_request, account) =
        crate::routers::github::pull_request_of_with(state, app, owner, repo, pr_number, ask)
            .await?;
    let mut build = PreviewBuild {
        branch: pull_request.head_branch.clone().unwrap_or_else(|| branch.to_owned()),
        commit_sha: commit_sha.clone(),
        pull_request_head: None,
        is_public_pull_request: false,
        // A `git` source names no GitHub account of its own: the clone of its
        // preview takes a token of the one GitHub was asked through, whose
        // installation may then read the repository (PRV-022).
        github_id: matches!(app.source_type, oxploy_infra::db::entities::enums::SourceType::Git)
            .then_some(account.github_id.clone()),
        docker_image: None,
    };
    if pull_request.from_fork {
        let fork = crate::routers::github::fork_preview_through(
            &account.client,
            app,
            owner,
            repo,
            pull_request.author.as_deref(),
        )
        .await;
        if let Some(reason) = fork.blocked {
            return Err(ApiError::Conflict(format!(
                "the preview of this pull request is not built: {reason}"
            )));
        }
        // The clone fetches one commit of where GitHub keeps the head of a
        // fork, so the preview is built from that head; from the commit named
        // where GitHub gives none that is a commit.
        build.commit_sha = pull_request
            .head_sha
            .as_deref()
            .and_then(|sha| oxploy_domain::git_branch::validate_commit_sha(sha).ok())
            .or(commit_sha);
        build.pull_request_head = build.commit_sha.as_ref().map(|_| pr_number);
        build.is_public_pull_request = !fork.author_is_collaborator;
    }
    Ok((pull_request, build))
}

/// Queue the deploy of a preview (P05.S06).
///
/// Its deployment record, the deployments of the same preview it supersedes
/// and its job are written in one transaction, so a job the queue refuses
/// leaves neither record behind (JOB-022). What is built is [`PreviewBuild`].
/// The PR is built with the application's build pipeline and served as the
/// `oxploy-{subdomain}` service behind the preview's routes; the build secrets
/// are read back from the application by the worker, unless the pull request
/// is a public one.
///
/// Returns the ids of the deployment and of the job.
///
/// The deployment row names the preview it deploys (`isPreviewDeployment`,
/// `previewDeploymentId`), so `GET /deployments/type/preview` lists it and the
/// status poller does not take the application to be deploying (PRV-012).
pub(crate) async fn queue_preview_deploy(
    db: &sea_orm::DatabaseTransaction,
    data_dir: &str,
    app: &ApplicationModel,
    preview: &PreviewModel,
    build: &PreviewBuild,
    actor: oxploy_jobs::queue::Actor,
) -> Result<(String, String), ApiError> {
    let subdomain = preview.app_name.clone();
    let branch = build.branch.as_str();
    let deployment = oxploy_infra::db::services::core::create_deployment_of_preview(
        db,
        format!("preview-deploy-{subdomain}"),
        format!(
            "{}/deployments/{}/log",
            data_dir.trim_end_matches('/'),
            preview.preview_deployment_id
        ),
        app.application_id.clone(),
        preview.preview_deployment_id.clone(),
    )
    .await?;

    // Where a `github` source is cloned from: the pages of the GitHub its
    // account is on, github.com when it names none or its account is on
    // GitHub's own (GIT-029).
    let github_host =
        if matches!(app.source_type, oxploy_infra::db::entities::enums::SourceType::Github) {
            oxploy_jobs::deploy::github_clone_host(db, app.github_id.as_deref()).await?
        } else {
            None
        };

    let job = oxploy_jobs::job::DeployJob {
        deployment_id: deployment.deployment_id.clone(),
        application_id: app.application_id.clone(),
        environment_id: app.environment_id.clone(),
        build_type: app.build_type.into(),
        source_type: format!("{:?}", app.source_type).to_lowercase(),
        docker_image: build.docker_image.clone().or_else(|| app.docker_image.clone()),
        registry_url: app.registry_url.clone(),
        registry_id: app
            .build_registry_id
            .clone()
            .filter(|id| !id.is_empty())
            .or_else(|| app.registry_id.clone()),
        repository: app.repository.clone(),
        owner: app.owner.clone(),
        // The GitHub account whose App's token clones the repository where the
        // application names none of its own (PRV-022).
        github_id: build.github_id.clone(),
        github_host,
        // The PR branch is built, not the branch the application deploys.
        branch: (!branch.is_empty()).then(|| branch.to_owned()),
        build_path: app.build_path.clone(),
        dockerfile: app.dockerfile.clone(),
        docker_build_stage: app.docker_build_stage.clone(),
        // The preview's own build arguments, else the application's. A public
        // pull request gets the preview's alone, and no build secret: the
        // worker rehydrates none for it (PRV-015).
        build_args: if build.is_public_pull_request {
            app.preview_build_args.clone()
        } else {
            app.preview_build_args.clone().or_else(|| app.build_args.clone())
        },
        build_secrets: None,
        command: app.command.clone(),
        args: app.args.as_ref().map(|v| v.to_string()),
        replicas: 1,
        enable_submodules: app.enable_submodules,
        clean_cache: app.clean_cache,
        git_lfs_enabled: app.git_lfs_enabled,
        git_shallow_clone_enabled: app.git_shallow_clone_enabled,
        git_commit_sha: build.commit_sha.clone(),
        // The preview subdomain is the service app_name.
        app_name: subdomain,
        server_id: app.server_id.clone(),
        network_id: None,
        group_log_path: None,
        internal_port: app.preview_port,
        is_preview: true,
        preview_deployment_id: Some(preview.preview_deployment_id.clone()),
        log_path: deployment.log_path,
        ssh_key_path: None, // resolved from custom_git_ssh_key_id by the job
        git_token: None,
        gitea_url: None,
        data_dir: data_dir.to_owned(),
        rollback_id: None,
        pull_request_head: build.pull_request_head,
        is_public_pull_request: build.is_public_pull_request,
        // The columns of the host of a `gitlab`, `gitea` or `bitbucket` source,
        // which the clone reads before the four columns above (GIT-030).
        host_columns: oxploy_jobs::job::HostColumns::of(app),
    };

    // A preview supersedes the earlier deployments of that same preview
    // only, and before the new job is queued (JOB-008).
    oxploy_jobs::cancel::supersede(
        db,
        &app.application_id,
        Some(&preview.preview_deployment_id),
        app.cancel_superseded,
    )
    .await?;
    let new_job = oxploy_jobs::queue::NewJob::new(
        oxploy_infra::db::entities::enums::JobKind::Deploy,
        &job,
        job.server_id.as_deref(),
        actor,
    )
    .map_err(ApiError::from)?;
    let queued = oxploy_jobs::queue::enqueue_in(db, new_job).await.map_err(ApiError::from)?;
    Ok((deployment.deployment_id, queued.id))
}

/// Where a preview of pull request `pr_number` answers, as the worker writes
/// its routes: the application's URL template over each of its enabled
/// domains, else the subdomain under the wildcard domain.
pub(crate) async fn preview_addresses(
    state: &AppState,
    app: &ApplicationModel,
    subdomain: &str,
    pr_number: Option<u64>,
) -> Vec<String> {
    let wildcard = match app.preview_wildcard.as_deref().filter(|w| !w.is_empty()) {
        Some(own) => own.to_owned(),
        None => {
            oxploy_jobs::proxy_routes::default_wildcard_for_server(
                &state.db,
                app.server_id.as_deref(),
            )
            .await
        }
    };
    let routes = oxploy_jobs::proxy_routes::preview_routes_of(
        &state.db,
        app,
        subdomain,
        pr_number,
        app.preview_port,
        &wildcard,
    )
    .await;
    oxploy_jobs::proxy_routes::route_addresses(&routes)
}

pub(crate) async fn preview_limit_under_lock(
    tx: &sea_orm::DatabaseTransaction,
    app: &ApplicationModel,
    same: impl Fn(&PreviewModel) -> bool,
) -> Result<Option<(i32, usize)>, ApiError> {
    oxploy_infra::db::entities::application::Entity::find_by_id(app.application_id.clone())
        .lock_exclusive()
        .one(tx)
        .await?;
    let others = oxploy_infra::db::entities::preview_deployment::Entity::find()
        .filter(
            oxploy_infra::db::entities::preview_deployment::Column::ApplicationId
                .eq(app.application_id.as_str()),
        )
        .all(tx)
        .await?
        .iter()
        .filter(|preview| !same(preview))
        .count();
    Ok(oxploy_domain::preview::preview_limit_reached(app.preview_limit, others)
        .map(|limit| (limit, others)))
}

/// Whether `url` is an absolute address over `http` or `https`.
fn is_web_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// A name as one segment of the path to a repository: not empty, with no
/// slash, and without the `.git` a clone URL ends with.
fn repository_segment(name: &str) -> Option<&str> {
    let name = name.trim();
    let name = name.strip_suffix(".git").unwrap_or(name);
    (!name.is_empty() && !name.contains('/')).then_some(name)
}

/// The host and the path of a git URL, as the address of its pull requests is
/// built from them: `git.example.com` and `acme/api` for
/// `https://git.example.com/acme/api.git`.
///
/// A URL git clones from a host gives both: one with a scheme, and
/// `git@host:path`. A local path, a URL with no path to a repository and a
/// scheme git does not clone with give none. The port of an `http` or `https`
/// URL is kept, as the port its pages are served on; what the URL writes before
/// its host, a user or a token, is left out of it.
pub(crate) fn git_url_host_and_path(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    let (host, path) = if url.contains("://") {
        let parsed = url::Url::parse(url).ok()?;
        let http = matches!(parsed.scheme(), "http" | "https");
        if !http && !matches!(parsed.scheme(), "ssh" | "git") {
            return None;
        }
        let host = parsed.host_str()?;
        let port = if http { parsed.port() } else { None };
        let host = port.map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
        (host, parsed.path().to_owned())
    } else {
        // `git@host:path` has a colon before any slash.
        let (authority, path) = url.split_once(':')?;
        if authority.contains('/') || authority.len() == 1 {
            return None;
        }
        let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        (host.to_owned(), path.to_owned())
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).trim_end_matches('/');
    (!host.is_empty() && !path.is_empty()).then(|| (host, path.to_owned()))
}

/// The path to the repository `owner/repository` names on the host of its
/// source, as the address of its pull requests is built from it: `None` where
/// either is no path segment ([`repository_segment`]).
///
/// The owner of a GitLab project is the path of the namespace it is under,
/// `group/subgroup`, so there it is a path of segments; anywhere else it is
/// one.
fn repository_path(owner: Option<&str>, repository: Option<&str>, nested: bool) -> Option<String> {
    let repository = repository_segment(repository?)?;
    let owner = owner?;
    if !nested {
        return Some(format!("{}/{repository}", repository_segment(owner)?));
    }
    let namespace = owner.split('/').map(repository_segment).collect::<Option<Vec<_>>>()?;
    Some(format!("{}/{repository}", namespace.join("/")))
}

/// The address of the pull request `pr_number` of the repository
/// `owner/repository` names on the host the links of `source` stand on
/// ([`super::github::SourceHosts::pages_of`], GIT-038), and `None` where no
/// host is named or the owner or the repository is no path to a repository.
///
/// Each host keeps its pull requests under its own path.
fn hosted_pull_request_url(
    source: super::github::RepositorySource<'_>,
    hosts: &super::github::SourceHosts,
    owner: Option<&str>,
    repository: Option<&str>,
    pr_number: u64,
) -> Option<String> {
    use super::github::RepositorySource;
    let (pull_requests, nested) = match source {
        RepositorySource::Github(_) => ("/pull", false),
        RepositorySource::Gitlab(_) => ("/-/merge_requests", true),
        RepositorySource::Gitea(_) => ("/pulls", false),
        RepositorySource::Bitbucket => ("/pull-requests", false),
        RepositorySource::Azure(_) | RepositorySource::Git | RepositorySource::NoRepository => {
            return None;
        }
    };
    let path = repository_path(owner, repository, nested)?;
    Some(format!(
        "{}/{path}{pull_requests}/{pr_number}",
        hosts.pages_of(source)?.trim_end_matches('/')
    ))
}

/// The address of the pull request `pr_number` of an application that GitHub
/// was not asked of, for a preview made by hand (PRV-021).
///
/// A `git` source names its repository as its clone reads it
/// ([`super::github::git_repo_url`], GIT-060): the URL its `custom_git_url`
/// holds where that is not empty, and else the one its shared `repository`
/// holds where it is one of its own. It gives the host and the path
/// ([`git_url_host_and_path`]). A `github` source names it as the shared
/// `owner` and `repository`, the columns a GitHub webhook matches an
/// application on. A `gitlab`, `gitea` or `bitbucket` source names it as its
/// clone reads it ([`oxploy_jobs::job::HostColumns::of`], GIT-030): the owner
/// and the repository of its host where they hold something, and else the
/// shared two. The address stands on the host the clone goes to, which `hosts`
/// knows from the account the application names (GIT-033, GIT-038), on the path
/// that host keeps its pull requests under ([`hosted_pull_request_url`]).
///
/// A source that clones no repository names none. Where none is named, or the
/// owner or the repository is no path to a repository, the address is
/// `pull_request_url` as the request gives it, and none when the request gives
/// none: an address with no repository in it is no address.
fn manual_pull_request_url(
    app: &ApplicationModel,
    pr_number: u64,
    pull_request_url: Option<&str>,
    hosts: &super::github::SourceHosts,
) -> String {
    use super::github::RepositorySource;
    let named = match RepositorySource::from(app) {
        RepositorySource::Git => {
            super::github::git_repo_url(app.custom_git_url.as_deref(), app.repository.as_deref())
                .as_deref()
                .and_then(git_url_host_and_path)
                .map(|(host, path)| format!("https://{host}/{path}/pull/{pr_number}"))
        }
        RepositorySource::NoRepository => None,
        source => {
            let columns = oxploy_jobs::job::HostColumns::of(app);
            hosted_pull_request_url(
                source,
                hosts,
                columns.owner.as_deref().or(app.owner.as_deref()),
                columns.repository.as_deref().or(app.repository.as_deref()),
                pr_number,
            )
        }
    };
    named.or_else(|| pull_request_url.map(str::to_owned)).unwrap_or_default()
}

/// The `owner/repository` that a git URL names on github.com (PRV-022):
/// `acme/api` for `https://github.com/acme/api.git` and for
/// `git@github.com:acme/api.git`.
///
/// The host is read with no difference of case, as the owner and the
/// repository are (PRV-028), since a git URL is written by hand: so
/// `git@GitHub.com:acme/api.git` names `acme/api` as
/// `git@github.com:acme/api.git` does.
///
/// A URL of another host names none, and so does one whose path is not an
/// owner and a repository GitHub takes in the path of a request.
pub(crate) fn github_url_repository(url: &str) -> Option<(String, String)> {
    let (host, path) = git_url_host_and_path(url)?;
    host.eq_ignore_ascii_case("github.com")
        .then(|| crate::routers::github::split_repo(&path).ok())
        .flatten()
        .map(|(owner, repository)| (owner.to_owned(), repository.to_owned()))
}

/// The `owner/repository` on github.com that a `git` source is cloned from
/// (PRV-026, GIT-059), read as its clone reads the repository: what its
/// `custom_git_url` names where that is not empty, and else what the URL its
/// shared `repository` holds names where it is one of its own
/// ([`super::github::git_repo_url`], GIT-042), which is what a push is matched
/// by ([`super::git_provider::git_source_of_push`], GIT-051).
///
/// `None` where it is cloned from anywhere but github.com: a `custom_git_url`
/// that is not empty is the repository, whatever the shared column holds.
pub(crate) fn cloned_github_repository(
    custom_git_url: Option<&str>,
    repository: Option<&str>,
) -> Option<(String, String)> {
    github_url_repository(&super::github::git_repo_url(custom_git_url, repository)?)
}

/// The `owner/repository` GitHub is asked of the pull request of an
/// application (PRV-017, PRV-022): what the columns of a GitHub application
/// name, and what a `git` source is cloned from on github.com, as its clone
/// reads the repository ([`cloned_github_repository`], GIT-059).
///
/// An application with any other source names no GitHub repository, and is
/// asked of none. The error says that a GitHub application names no
/// repository, or one GitHub would not take in the path of a request.
fn github_repository_of(app: &ApplicationModel) -> Result<Option<(String, String)>, ApiError> {
    use oxploy_infra::db::entities::enums::SourceType;
    match app.source_type {
        SourceType::Github => crate::routers::github::application_repository(app)
            .map(|(owner, repo)| Some((owner.to_owned(), repo.to_owned()))),
        SourceType::Git => {
            Ok(cloned_github_repository(app.custom_git_url.as_deref(), app.repository.as_deref()))
        }
        _ => Ok(None),
    }
}

/// `POST /applications/{id}/preview-deploy`
///
/// Creates a preview deployment for the given application from pull request
/// information. The subdomain is auto-generated and the deployment is queued.
/// A preview the application already keeps for that pull request is deployed
/// again under its id and its subdomain, its status back to `idle` (PRV-011).
/// The preview limit of the application is enforced (PRV-006): over it, the
/// request is refused and nothing is queued.
///
/// An application whose source is GitHub is asked of GitHub what the head of
/// the pull request is, and is queued as a webhook queues it: a fork is built
/// from its head, and one the application gives no preview answers `409`
/// (PRV-017). An application with a `git` source whose repository is on
/// github.com is asked the same, through the App installation of the GitHub
/// account whose installation may read it (PRV-022, PRV-023). Any other
/// application builds what the request names, and the address of its new
/// preview is built from the repository the application names, or is
/// `pull_request_url` where it names none (PRV-021).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/preview-deploy",
    operation_id = "preview_deployment_preview_deploy",
    tag = "preview_deployment",
    params(("id" = String, Path)),
    request_body = PreviewDeployRequest,
    responses((status = OK, body = PreviewDeployResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn preview_deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(application_id): Path<String>,
    Json(body): Json<PreviewDeployRequest>,
) -> Result<(axum::http::StatusCode, Json<PreviewDeployResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::PreviewDeployment)?;
    super::ownership::application(&auth, &state.db, &application_id, Action::Execute).await?;

    body.validate()?;

    // The address of the pull request is shown as a link in the admin UI, so
    // it is taken as an address on the web alone.
    if let Some(url) = body.pull_request_url.as_deref()
        && !is_web_url(url)
    {
        return Err(super::field_validation_error(
            "pull_request_url",
            "pull_request_url must be an address over http or https".to_owned(),
        ));
    }

    // Verify the parent application exists.
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;

    // Check that preview deployments are enabled for this application.
    if app.is_preview_deployments_active != Some(true) {
        return Err(ApiError::BadRequest(
            "preview deployments are not enabled for this application".to_string(),
        ));
    }

    // The request names the commit to build: the clone is pinned to it.
    let pinned_commit_sha = crate::routers::application::validated_commit_sha(&body.commit_sha)?;

    // What is built (PRV-017, PRV-022): what GitHub says of the pull request
    // for an application whose repository GitHub can be asked of, else what
    // the request names.
    let (pull_request, build) = match github_repository_of(&app)? {
        Some((owner, repo)) => {
            let (pull_request, build) = github_preview_build(
                &state,
                &app,
                &owner,
                &repo,
                body.pull_request_number,
                &body.branch,
                pinned_commit_sha,
            )
            .await?;
            (Some(pull_request), build)
        }
        None => (None, PreviewBuild::unpinned(body.branch, pinned_commit_sha)),
    };

    // GitHub gives the address and the title of the pull request where it was
    // asked; the address of any other application is built from the repository
    // it names, on the host its clone goes to, or is the one the request gives
    // (PRV-021, GIT-033, GIT-038).
    let pull_request_url = if let Some(pull_request) = &pull_request {
        pull_request.html_url.clone()
    } else {
        let hosts = super::github::hosts_of(&state.db, (&app).into()).await?;
        manual_pull_request_url(
            &app,
            body.pull_request_number,
            body.pull_request_url.as_deref(),
            &hosts,
        )
    };

    // The preview record, its deployment record and the job are written in one
    // transaction: a job the queue refuses leaves neither record behind
    // (JOB-022). A preview the application already keeps for that pull request
    // is the one deployed again, under its id and its subdomain (PRV-011), and
    // keeps the address its row has.
    let tx = state.db.begin().await?;
    let pr_number = body.pull_request_number.to_string();
    if let Some((limit, others)) =
        preview_limit_under_lock(&tx, &app, |preview| preview.pull_request_number == pr_number)
            .await?
    {
        return Err(limit_conflict(&app, limit, others));
    }
    let preview = oxploy_infra::db::services::infra::upsert_preview_deployment(
        &tx,
        build.branch.clone(),
        body.pull_request_number.to_string(),
        body.pull_request_number.to_string(),
        pull_request_url,
        pull_request.map(|pull_request| pull_request.title),
        oxploy_domain::preview::generate_preview_subdomain(&app.app_name, body.pull_request_number),
        application_id.clone(),
    )
    .await?;
    let subdomain = preview.app_name.clone();

    // Spawn the real preview deployment: the PR branch is cloned, built with
    // the application's build pipeline, and served behind the preview's routes.
    let (deployment_id, job_id) = queue_preview_deploy(
        &tx,
        &state.config.data_dir,
        &app,
        &preview,
        &build,
        crate::routers::actor_of(&auth),
    )
    .await?;
    tx.commit().await?;

    let addresses =
        preview_addresses(&state, &app, &subdomain, Some(body.pull_request_number)).await;
    tracing::info!(
        preview_id = %preview.preview_deployment_id,
        deployment_id = %deployment_id,
        job_id = %job_id,
        "preview deployment queued"
    );

    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(PreviewDeployResponse {
            job_id,
            preview_id: preview.preview_deployment_id,
            subdomain,
            addresses,
            status: oxploy_domain::preview::PreviewLifecycle::Deploying.to_string(),
        }),
    ))
}

/// `POST /applications/{id}/preview-deploy/{preview_id}/redeploy`
///
/// Builds a preview again from the head of the branch it was made from
/// (PRV-005), superseding the deploy of that preview that may still run. The
/// preview keeps its id and its subdomain.
///
/// An application whose source is GitHub is asked of GitHub what the head of
/// the pull request is, and is queued as a webhook queues it: a fork is built
/// from its head, and one the application gives no preview answers `409`
/// (PRV-017). An application with a `git` source whose repository is on
/// github.com is asked the same, through the App installation of the GitHub
/// account whose installation may read it (PRV-022, PRV-023). Any other
/// application builds the head of that branch.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/preview-deploy/{preview_id}/redeploy",
    operation_id = "preview_deployment_redeploy_preview_deploy",
    tag = "preview_deployment",
    params(("id" = String, Path), ("preview_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn redeploy_preview_deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((application_id, preview_id)): Path<(String, String)>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::PreviewDeployment)?;
    super::ownership::application(&auth, &state.db, &application_id, Action::Execute).await?;
    let (app, preview) = preview_of_application(&state, &application_id, &preview_id).await?;

    // What is built (PRV-017, PRV-022).
    let build = match github_repository_of(&app)? {
        _ if preview.pull_request_number.is_empty() => {
            manual_build(&app, &preview.branch, preview.docker_tag.as_deref(), None)?
        }
        Some((owner, repo)) => {
            let pr_number = preview.pull_request_number.parse::<u64>().map_err(|_| {
                ApiError::Conflict(format!(
                    "the preview {preview_id} names no pull request number, so GitHub cannot be \
                     asked what the head of its pull request is"
                ))
            })?;
            github_preview_build(&state, &app, &owner, &repo, pr_number, &preview.branch, None)
                .await?
                .1
        }
        None => PreviewBuild::unpinned(preview.branch.clone(), None),
    };

    let tx = state.db.begin().await?;
    let (deployment_id, job_id) = queue_preview_deploy(
        &tx,
        &state.config.data_dir,
        &app,
        &preview,
        &build,
        crate::routers::actor_of(&auth),
    )
    .await?;
    tx.commit().await?;

    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "job_id": job_id,
            "deployment_id": deployment_id,
            "preview_id": preview.preview_deployment_id,
            "subdomain": preview.app_name,
        })),
    ))
}

fn limit_conflict(app: &ApplicationModel, limit: i32, others: usize) -> ApiError {
    ApiError::Conflict(format!(
        "the preview limit of {} is reached: it keeps at most {limit} preview(s) and {others} already stand",
        app.name
    ))
}

/// Request body for a preview made from a branch or from an image tag.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreatePreviewRequest {
    /// The branch to build, for an application built from Git.
    #[garde(length(min = 1, max = 255))]
    pub branch: Option<String>,
    /// The image tag to run, for a Docker application.
    #[garde(length(min = 1, max = 128))]
    pub tag: Option<String>,
    /// A commit of the branch to build instead of its head.
    #[garde(length(min = 1, max = 64))]
    pub commit_sha: Option<String>,
}

fn image_with_tag(image: &str, tag: &str) -> String {
    let image = image.split_once('@').map_or(image, |(name, _)| name);
    let name_start = image.rfind('/').map_or(0, |slash| slash + 1);
    let end = image[name_start..].find(':').map_or(image.len(), |colon| name_start + colon);
    format!("{}:{tag}", &image[..end])
}

fn is_image_tag(tag: &str) -> bool {
    tag.len() <= 128
        && tag.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn manual_build(
    app: &ApplicationModel,
    branch: &str,
    tag: Option<&str>,
    commit_sha: Option<String>,
) -> Result<PreviewBuild, ApiError> {
    use oxploy_infra::db::entities::enums::SourceType;
    let is_docker = matches!(app.source_type, SourceType::Docker);
    if let Some(tag) = tag {
        let image = app.docker_image.as_deref().filter(|image| !image.is_empty());
        let Some(image) = image.filter(|_| is_docker) else {
            return Err(super::field_validation_error(
                "tag",
                "only an application that runs a Docker image has previews of a tag".to_owned(),
            ));
        };
        if !is_image_tag(tag) {
            return Err(super::field_validation_error("tag", "not a valid image tag".to_owned()));
        }
        let mut build = PreviewBuild::unpinned("", None);
        build.docker_image = Some(image_with_tag(image, tag));
        return Ok(build);
    }
    if !matches!(
        app.source_type,
        SourceType::Git
            | SourceType::Github
            | SourceType::Gitlab
            | SourceType::Bitbucket
            | SourceType::Azure
            | SourceType::Gitea
    ) {
        return Err(super::field_validation_error(
            "branch",
            "only an application built from a Git repository has previews of a branch".to_owned(),
        ));
    }
    oxploy_domain::git_branch::validate_branch_name(branch)
        .map_err(|message| super::field_validation_error("branch", message))?;
    Ok(PreviewBuild::unpinned(branch, commit_sha))
}

/// `POST /applications/{id}/previews`
///
/// Makes and deploys a preview of a branch, for an application built from
/// Git, or of an image tag, for a Docker application, with no pull request.
/// Asking again for the same branch or tag deploys the preview there already
/// is.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/previews",
    operation_id = "preview_deployment_create_preview",
    tag = "preview_deployment",
    params(("id" = String, Path)),
    request_body = CreatePreviewRequest,
    responses((status = ACCEPTED, body = PreviewDeployResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_preview(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(application_id): Path<String>,
    Json(body): Json<CreatePreviewRequest>,
) -> Result<(axum::http::StatusCode, Json<PreviewDeployResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::PreviewDeployment)?;
    super::ownership::application(&auth, &state.db, &application_id, Action::Execute).await?;
    body.validate()?;
    if body.branch.is_some() == body.tag.is_some() {
        return Err(super::field_validation_error(
            "branch",
            "name a branch or a tag, and not both".to_owned(),
        ));
    }
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;
    if app.is_preview_deployments_active != Some(true) {
        return Err(ApiError::BadRequest(
            "preview deployments are not enabled for this application".to_string(),
        ));
    }
    let commit_sha = body
        .commit_sha
        .as_deref()
        .map(crate::routers::application::validated_commit_sha)
        .transpose()?
        .flatten();
    let branch = body.branch.unwrap_or_default();
    let build = manual_build(&app, &branch, body.tag.as_deref(), commit_sha)?;
    let (kind, reference) = body.tag.as_deref().map_or(("br", branch.as_str()), |tag| ("tag", tag));
    let same = |preview: &PreviewModel| {
        preview.pull_request_number.is_empty()
            && preview.docker_tag.as_deref() == body.tag.as_deref()
            && preview.branch == branch
    };

    let tx = state.db.begin().await?;
    if let Some((limit, others)) = preview_limit_under_lock(&tx, &app, same).await? {
        return Err(limit_conflict(&app, limit, others));
    }
    let preview = oxploy_infra::db::services::infra::upsert_ref_preview(
        &tx,
        &application_id,
        &branch,
        body.tag.as_deref(),
        oxploy_domain::preview::ref_preview_subdomain(
            &app.app_name,
            &application_id,
            kind,
            reference,
        ),
    )
    .await?;
    let (deployment_id, job_id) = queue_preview_deploy(
        &tx,
        &state.config.data_dir,
        &app,
        &preview,
        &build,
        crate::routers::actor_of(&auth),
    )
    .await?;
    tx.commit().await?;

    let subdomain = preview.app_name;
    let addresses = preview_addresses(&state, &app, &subdomain, None).await;
    tracing::info!(
        preview_id = %preview.preview_deployment_id,
        deployment_id = %deployment_id,
        job_id = %job_id,
        "preview deployment queued"
    );
    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(PreviewDeployResponse {
            job_id,
            preview_id: preview.preview_deployment_id,
            subdomain,
            addresses,
            status: oxploy_domain::preview::PreviewLifecycle::Deploying.to_string(),
        }),
    ))
}

/// The preview `preview_id` of the application `application_id`.
async fn preview_of_application(
    state: &AppState,
    application_id: &str,
    preview_id: &str,
) -> Result<(ApplicationModel, PreviewModel), ApiError> {
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;
    let preview =
        oxploy_infra::db::services::infra::find_preview_deployment_by_id(&state.db, preview_id)
            .await?
            .ok_or_else(|| {
                ApiError::NotFound(format!("preview deployment {preview_id} not found"))
            })?;
    if preview.application_id != application_id {
        return Err(ApiError::NotFound(format!(
            "preview deployment {preview_id} does not belong to application {application_id}"
        )));
    }
    Ok((app, preview))
}

/// Whether `tag` is an image built for the preview `preview_app_name`: the
/// repository it is tagged under ends with that name, whatever the registry,
/// the prefix or the tag it was built under. A preview is named after no
/// application, so nothing else is named so.
fn names_preview_image(tag: &str, preview_app_name: &str) -> bool {
    tag.rsplit_once(':')
        .map_or(tag, |(repository, _)| repository)
        .rsplit('/')
        .next()
        .is_some_and(|name| name == preview_app_name)
}

/// Remove, on `ctx`, the images built for the preview.
///
/// An image a container still uses is left for the cleanup that removes the
/// images nothing uses, and said in the log: it is no reason to keep the row.
async fn remove_preview_images(ctx: &ServerContext, preview_app_name: &str) {
    let tags: Vec<String> = match ctx.docker().list_images().await {
        Ok(images) => images
            .iter()
            .flat_map(|image| image.repo_tags.iter())
            .filter(|tag| names_preview_image(tag, preview_app_name))
            .cloned()
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "failed to list the images of a preview");
            return;
        }
    };
    for tag in tags {
        // A removed Swarm service's tasks take a moment to go, stopped
        // containers included: removing their image in that window is
        // refused, so try again while they settle (the same span
        // `wait_for_preview_containers` allows) instead of leaving the
        // image behind for good.
        for attempt in 0..PREVIEW_TASKS_GONE_TRIES {
            match ctx.docker().remove_image(&tag).await {
                Ok(_) => break,
                Err(e) if attempt + 1 < PREVIEW_TASKS_GONE_TRIES => {
                    tracing::debug!(image = %tag, error = %e, "the image of a preview is not removable yet");
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                Err(e) => {
                    tracing::warn!(image = %tag, error = %e, "failed to remove the image of a preview");
                }
            }
        }
    }
}

/// What a preview has on its application's server.
enum PreviewWorkload {
    /// There was one, and it was removed.
    Removed,
    /// There was none to remove.
    Absent,
}

/// Remove from the server `ctx` what the preview runs as: its Swarm service,
/// or its standalone containers, which carry the preview's name in their
/// `com.oxploy.app-name` label.
async fn remove_preview_workload(
    ctx: &ServerContext,
    preview_app_name: &str,
) -> Result<PreviewWorkload, String> {
    let docker = ctx.docker();
    match ctx.runtime_target() {
        oxploy_domain::RuntimeTarget::Swarm => {
            let service = oxploy_infra::docker::swarm_service_name(preview_app_name);
            match docker.remove_service(&service).await {
                Ok(()) => Ok(PreviewWorkload::Removed),
                Err(oxploy_infra::error::InfraError::Docker(
                    bollard::errors::Error::DockerResponseServerError {
                        status_code: 404 | 503,
                        ..
                    },
                )) => Ok(PreviewWorkload::Absent),
                Err(e) => Err(format!("failed to remove the Swarm service {service}: {e}")),
            }
        }
        oxploy_domain::RuntimeTarget::Standalone => {
            let ids = crate::routers::application::list_standalone_app_containers(
                docker,
                preview_app_name,
            )
            .await
            .map_err(|e| format!("failed to list the standalone containers of the preview: {e}"))?;
            if ids.is_empty() {
                return Ok(PreviewWorkload::Absent);
            }
            let mut failed = None;
            for cid in ids {
                if let Err(e) = docker.remove_container(&cid, true).await
                    && failed.is_none()
                {
                    failed = Some(format!("failed to remove the standalone container {cid}: {e}"));
                }
            }
            failed.map_or(Ok(PreviewWorkload::Removed), Err)
        }
    }
}

/// Remove from the server `ctx` of the application what the preview left
/// there.
///
/// That is what it runs as, its routes and the images built for it. `server_id`
/// is the server `ctx` is of, whose proxy is asked to read its files again.
/// The error says why the server could not be rid of what the preview runs as
/// or of its routes.
async fn remove_from_server(
    db: &sea_orm::DatabaseConnection,
    ctx: &ServerContext,
    server_id: Option<&str>,
    preview: &PreviewModel,
    data_dir: &str,
) -> Result<(), String> {
    let workload = remove_preview_workload(ctx, &preview.app_name).await?;
    // Swarm ends the tasks of a removed service on its own time: wait for them
    // to go, so the images they use can go too.
    if matches!(workload, PreviewWorkload::Removed)
        && ctx.runtime_target() == oxploy_domain::RuntimeTarget::Swarm
    {
        wait_for_preview_containers(ctx, &preview.app_name).await;
    }
    crate::routers::proxy_sync::remove_proxy_config(db, server_id, &preview.app_name, data_dir)
        .await
        .map_err(|e| detail_of(&e))?;
    remove_preview_images(ctx, &preview.app_name).await;
    oxploy_jobs::preview_data::remove_preview_data(ctx, data_dir, &preview.app_name).await?;
    Ok(())
}

/// Tear a preview down (P05.S06, PRV-004): a closed pull request, or a delete
/// through the API.
///
/// The deploys of the preview still queued or running are asked to stop. Then,
/// on the application's server, what the preview runs as goes, with its routes
/// and the images built for it, and on the build server the images too; then
/// the build directories its deploys left in the temp dir, its domain rows and
/// its own row. Last the server is swept once more (PRV-016): a deploy that
/// ran past its last point of cancellation may have written its service or its
/// routes between the first removal and the row's deletion.
///
/// The row stays, and the error says why, when the server could not be rid of
/// what the preview runs as or of its routes: a request can then be made
/// again, and nothing running is left behind with no row naming it.
pub(crate) async fn tear_down_preview(
    state: &AppState,
    app: &ApplicationModel,
    preview: &PreviewModel,
) -> Result<(), String> {
    let preview_id = preview.preview_deployment_id.as_str();
    let jobs = oxploy_jobs::queue::list_jobs(
        &state.db,
        oxploy_jobs::queue::JobFilter {
            application_id: Some(app.application_id.as_str()),
            preview: oxploy_jobs::queue::PreviewScope::Preview(preview_id),
            kinds: &[oxploy_infra::db::entities::enums::JobKind::Deploy],
            statuses: &[],
            ..Default::default()
        },
    )
    .await
    .map_err(|e| format!("failed to read the deploys of the preview: {e}"))?;
    let deployment_ids: Vec<String> = jobs
        .iter()
        .filter_map(|job| job.payload.get("deployment_id").and_then(|v| v.as_str()))
        .map(str::to_owned)
        .collect();
    let in_queue: Vec<_> = jobs
        .iter()
        .filter(|job| oxploy_jobs::queue::IN_QUEUE.contains(&job.status))
        .cloned()
        .collect();
    match oxploy_jobs::queue::cancel_jobs(&state.db, in_queue).await {
        Ok(cancelled) if !cancelled.cancelled.is_empty() || !cancelled.stopping.is_empty() => {
            tracing::info!(
                preview_id,
                cancelled = cancelled.cancelled.len(),
                stopping = cancelled.stopping.len(),
                "stopped the deploys of a preview being torn down"
            );
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(preview_id, error = %e, "failed to stop the deploys of a preview"),
    }

    let ctx = state
        .resolve_server(app.server_id.as_deref())
        .await
        .map_err(|e| format!("failed to reach the server of the application: {e}"))?;
    let outcome = remove_from_server(
        &state.db,
        &ctx,
        app.server_id.as_deref(),
        preview,
        &state.config.data_dir,
    )
    .await;
    ctx.close().await;
    outcome?;

    let build_server = app
        .build_server_id
        .as_deref()
        .filter(|id| !id.is_empty() && Some(*id) != app.server_id.as_deref());
    if let Some(build_server_id) = build_server
        && let Ok(build_ctx) = state.resolve_server(Some(build_server_id)).await
    {
        remove_preview_images(&build_ctx, &preview.app_name).await;
        build_ctx.close().await;
    }

    for deployment_id in &deployment_ids {
        for path in oxploy_jobs::deploy::deployment_temp_paths(deployment_id) {
            if let Err(e) = tokio::fs::remove_dir_all(&path).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "failed to remove what a deploy of a preview left in the temp dir"
                );
            }
        }
    }

    let domains = oxploy_infra::db::entities::domain::Entity::delete_many()
        .filter(oxploy_infra::db::entities::domain::Column::PreviewDeploymentId.eq(preview_id))
        .exec(&state.db)
        .await;
    if let Err(e) = domains {
        tracing::warn!(preview_id, error = %e, "failed to remove the domains of a preview");
    }

    oxploy_infra::db::services::infra::delete_preview_deployment(&state.db, preview_id)
        .await
        .map_err(|e| format!("failed to delete the preview deployment: {e}"))?;

    // A deploy that ran past its last point of cancellation may have written
    // its service or its routes between the removal above and the row's
    // deletion, and seen the row still there. It removes what it wrote once it
    // finds the row gone; from here nothing it writes is kept, so the server
    // is swept once more for what was written in between (PRV-016). What still
    // cannot be removed is only logged: the row is gone, and nothing names it.
    if let Ok(ctx) = state.resolve_server(app.server_id.as_deref()).await {
        let swept = remove_from_server(
            &state.db,
            &ctx,
            app.server_id.as_deref(),
            preview,
            &state.config.data_dir,
        )
        .await;
        ctx.close().await;
        if let Err(error) = swept {
            tracing::warn!(preview_id, error = %error, "a torn-down preview may have left something on its server");
        }
    }

    tracing::info!(preview_id, "preview deployment torn down");
    Ok(())
}

/// Wait for the containers of a removed Swarm service to go, so that no task
/// of the preview holds its image. At most [`PREVIEW_TASKS_GONE_TRIES`] tries
/// of a second: what still stands after them is left to the cleanup.
const PREVIEW_TASKS_GONE_TRIES: usize = 10;

async fn wait_for_preview_containers(ctx: &ServerContext, preview_app_name: &str) {
    let label = format!("com.oxploy.app-name={preview_app_name}");
    for _ in 0..PREVIEW_TASKS_GONE_TRIES {
        match ctx.docker().list_containers_by_label(&label).await {
            Ok(containers) if containers.is_empty() => return,
            Ok(_) => {}
            Err(e) => {
                tracing::debug!(error = %e, "failed to list the containers of a preview being torn down");
                return;
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

/// What tearing the previews of a closed pull request did.
#[derive(Debug, Default)]
pub(crate) struct ClosedPreviews {
    /// The ids of the previews that are gone.
    pub closed: Vec<String>,
    /// Each preview that is still there, with why.
    pub failed: Vec<serde_json::Value>,
}

impl ClosedPreviews {
    /// What the receiver answers for it. `authenticated_by` names the manual
    /// secret where one signed the webhook (GIT-026).
    pub(crate) fn answered(&self, authenticated_by: Option<&str>) -> Json<serde_json::Value> {
        let mut answer = serde_json::json!({
            "status": "closed",
            "previews": self.closed,
            "failed": self.failed,
            "count": self.closed.len(),
        });
        if let Some(by) = authenticated_by {
            answer["authenticated_by"] = serde_json::json!(by);
        }
        Json(answer)
    }
}

/// Tear down every preview of the pull request `pr_number` of the
/// applications of `owner/repo` (P05.S06, PRV-004): what GitHub says when a
/// pull request is closed. An application whose previews are off is included:
/// a preview that stands is torn down whatever its application does today.
///
/// The applications are those with a `github` source whose `owner` and
/// `repository` name the repository, and those with a `git` source that is
/// cloned from it on github.com, as its clone reads the repository (PRV-027,
/// GIT-059) ([`super::git_provider::application_of_repository`]), as a
/// `pull_request` webhook finds them for its previews (PRV-026), whatever the
/// branch its clone reads: a preview made by hand of such an application goes
/// with the pull request as one a webhook queued. No other source is matched,
/// whatever an earlier source left in the shared two (GIT-050). Each is matched
/// only where the host its clone goes to is the one the pull request came from
/// (`came_from`, GIT-065): the pages of the account a `github` source names,
/// read in one query, and github.com for a `git` source.
pub(crate) async fn close_pull_request_previews(
    state: &AppState,
    owner: &str,
    repo: &str,
    came_from: Option<&str>,
    pr_number: u64,
) -> Result<ClosedPreviews, ApiError> {
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let hosts = super::git_provider::github_source_hosts(state, &apps).await?;
    let apps: Vec<ApplicationModel> = apps
        .into_iter()
        .filter(|app| {
            super::git_provider::application_of_repository(app, owner, repo, came_from, &hosts)
        })
        .collect();
    close_previews_of(state, &apps, pr_number).await
}

/// Tear down the previews of the pull request `pr_number` that belong to
/// `apps`: what [`close_pull_request_previews`] does once its applications are
/// chosen, and what a closed pull request signed with the manual secret of
/// applications with no connected account does for those whose secret signed
/// it, and no other (GIT-026).
pub(crate) async fn close_previews_of(
    state: &AppState,
    apps: &[ApplicationModel],
    pr_number: u64,
) -> Result<ClosedPreviews, ApiError> {
    let ids: Vec<String> = apps.iter().map(|app| app.application_id.clone()).collect();
    let mut outcome = ClosedPreviews::default();
    if ids.is_empty() {
        return Ok(outcome);
    }
    let previews = oxploy_infra::db::entities::preview_deployment::Entity::find()
        .filter(
            oxploy_infra::db::entities::preview_deployment::Column::PullRequestNumber
                .eq(pr_number.to_string()),
        )
        .filter(oxploy_infra::db::entities::preview_deployment::Column::ApplicationId.is_in(ids))
        .all(&state.db)
        .await?;
    for preview in previews {
        let Some(app) = apps.iter().find(|app| app.application_id == preview.application_id) else {
            continue;
        };
        match tear_down_preview(state, app, &preview).await {
            Ok(()) => outcome.closed.push(preview.preview_deployment_id),
            Err(error) => {
                tracing::warn!(
                    preview_id = %preview.preview_deployment_id,
                    application_id = %app.application_id,
                    error = %error,
                    "a preview of a closed pull request is still there"
                );
                outcome.failed.push(serde_json::json!({
                    "preview_id": preview.preview_deployment_id,
                    "application": app.name,
                    "error": error,
                }));
            }
        }
    }
    Ok(outcome)
}

/// `DELETE /applications/{id}/preview-deploy/{preview_id}`
///
/// Tears a preview deployment down through [`tear_down_preview`]: what it
/// runs as, its routes, its images, its build directories and its rows.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/applications/{id}/preview-deploy/{preview_id}",
    operation_id = "preview_deployment_destroy_preview_deploy",
    tag = "preview_deployment",
    params(("id" = String, Path), ("preview_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn destroy_preview_deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((application_id, preview_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::PreviewDeployment)?;
    super::ownership::application(&auth, &state.db, &application_id, Action::Delete).await?;
    let (app, preview) = preview_of_application(&state, &application_id, &preview_id).await?;
    tear_down_preview(&state, &app, &preview).await.map_err(ApiError::Upstream)?;
    Ok(Json(serde_json::json!({"ok": true, "preview_id": preview_id})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_replaces_the_tag_or_digest_of_the_image() {
        assert_eq!(image_with_tag("nginx", "v2"), "nginx:v2");
        assert_eq!(image_with_tag("host:5000/app:1", "v2"), "host:5000/app:v2");
        assert_eq!(image_with_tag("host:5000/app@sha256:ab", "v2"), "host:5000/app:v2");
        assert!(is_image_tag("1.2-rc_3"));
        assert!(!is_image_tag("-x"));
        assert!(!is_image_tag("a b"));
    }

    #[test]
    fn test_preview_deploy_request_deserialize() {
        let json =
            r#"{"branch": "feature-x", "commit_sha": "abc123def456", "pull_request_number": 42}"#;
        let req: PreviewDeployRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.branch, "feature-x");
        assert_eq!(req.commit_sha, "abc123def456");
        assert_eq!(req.pull_request_number, 42);
        assert!(req.auto_destroy);
    }

    #[test]
    fn test_preview_deploy_request_no_auto_destroy() {
        let json = r#"{"branch": "main", "commit_sha": "deadbeef", "pull_request_number": 1, "auto_destroy": false}"#;
        let req: PreviewDeployRequest = serde_json::from_str(json).unwrap();
        assert!(!req.auto_destroy);
    }

    #[test]
    fn test_preview_deploy_response_serialization() {
        let resp = PreviewDeployResponse {
            job_id: "job-1".into(),
            preview_id: "preview-123".to_string(),
            subdomain: "pr-42-myapp".to_string(),
            addresses: vec!["http://42.example.com".to_owned()],
            status: "created".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["preview_id"], "preview-123");
        assert_eq!(json["subdomain"], "pr-42-myapp");
        assert_eq!(json["status"], "created");
    }
    #[test]
    fn github_url_repository_reads_the_host_with_no_case() {
        // PRV-028: a git URL written with the host in another case names
        // its repository on github.com as the lower-case one does.
        for url in [
            "git@GitHub.com:org/api.git",
            "git@github.com:org/api.git",
            "https://GitHub.com/org/api.git",
            "https://github.com/Org/Api.git",
        ] {
            let (owner, repo) =
                github_url_repository(url).unwrap_or_else(|| panic!("{url} names org/api"));
            assert!(owner.eq_ignore_ascii_case("org"), "{url}: {owner}");
            assert!(repo.eq_ignore_ascii_case("api"), "{url}: {repo}");
        }
        assert!(github_url_repository("git@GitLab.com:org/api.git").is_none());
        assert!(github_url_repository("https://github.com/org/api/extra").is_none());
    }

    /// PRV-022: a manual preview of a `git` source on github.com is
    /// asked of GitHub through an account, and a fork's head pins the
    /// build to that head with the account carried on it, where the
    /// author may write. The ask predicate is the seam's Permissive
    /// form: production passes `on_github_itself`.
    #[tokio::test]
    async fn github_preview_build_pins_a_fork_head_through_the_asked_account() {
        let _ = rustls::crypto::CryptoProvider::install_default(
            rustls::crypto::ring::default_provider(),
        );
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::{
            ApplicationStatus, BuildType, CertificateType, GitProviderType, SourceType,
        };
        use oxploy_test_support::fixtures::{FakeGitHub, FakeGitHubRoute};
        use sea_orm::{ActiveModelTrait as _, EntityTrait as _, Set};
        let state = AppState::new_test(oxploy_test_support::db::create_test_db_core().await);
        oxploy_test_support::fixtures::seed_user_org(&state.db, "user-prev", "org-prev")
            .await
            .unwrap();
        let stamp = chrono::Utc::now().naive_utc().format("%Y-%m-%dT%H:%M:%S%.fZ").to_string();
        oxploy_infra::db::entities::project::ActiveModel {
            project_id: Set("prj-prev".to_owned()),
            name: Set("Prev Project".to_owned()),
            description: Set(None),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            organization_id: Set("org-prev".to_owned()),
            env: Set(String::new()),
        }
        .insert(&state.db)
        .await
        .unwrap();
        oxploy_infra::db::entities::environment::ActiveModel {
            environment_id: Set("env-prev".to_owned()),
            name: Set("production".to_owned()),
            description: Set(None),
            created_at: Set(stamp.clone()),
            env: Set(String::new()),
            project_id: Set("prj-prev".to_owned()),
            is_default: Set(true),
        }
        .insert(&state.db)
        .await
        .unwrap();
        oxploy_infra::db::entities::application::ActiveModel {
            application_id: Set("app-prev".to_owned()),
            name: Set("prevapp".to_owned()),
            app_name: Set("prevapp".to_owned()),
            source_type: Set(SourceType::Git),
            build_type: Set(BuildType::Nixpacks),
            application_status: Set(ApplicationStatus::Idle),
            preview_certificate_type: Set(CertificateType::None),
            replicas: Set(1),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            environment_id: Set("env-prev".to_owned()),
            custom_git_url: Set(Some("https://github.com/acme/api.git".to_owned())),
            custom_git_branch: Set(Some("main".to_owned())),
            branch: Set(Some("main".to_owned())),
            repository: Set(Some("https://github.com/acme/api.git".to_owned())),
            is_preview_deployments_active: Set(Some(true)),
            ..Default::default()
        }
        .insert(&state.db)
        .await
        .unwrap();
        let app = oxploy_infra::db::entities::application::Entity::find_by_id("app-prev")
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        let head_sha = "a".repeat(40);
        let pr_body = format!(
            "{{\"number\":7,\"title\":\"Fork feat\",\"html_url\":\"https://github.com/acme/api/pull/7\",\"state\":\"open\",\"base\":{{\"ref\":\"main\",\"sha\":\"{}\",\"repo\":{{\"full_name\":\"acme/api\",\"id\":111,\"fork\":false}}}},\"head\":{{\"ref\":\"feat-x\",\"sha\":\"{}\",\"repo\":{{\"full_name\":\"outsider/api\",\"id\":222,\"fork\":true}}}},\"user\":{{\"login\":\"outsider\"}}}}",
            "b".repeat(40),
            head_sha
        );
        let fake = FakeGitHub::start(vec![
            FakeGitHubRoute {
                method: "POST",
                contains: "/access_tokens",
                status: 201,
                body: "{\"token\":\"fake-token\"}",
            },
            FakeGitHubRoute {
                method: "GET",
                contains: "/pulls/7",
                status: 200,
                body: Box::leak(pr_body.into_boxed_str()),
            },
            FakeGitHubRoute {
                method: "GET",
                contains: "/collaborators/outsider/permission",
                status: 200,
                body: "{\"permission\":\"write\"}",
            },
        ])
        .await;
        oxploy_infra::db::entities::git_provider::ActiveModel {
            git_provider_id: Set("gp-prev".to_owned()),
            name: Set("gp-prev".to_owned()),
            provider_type: Set(GitProviderType::Github),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
            organization_id: Set("org-prev".to_owned()),
            user_id: Set("user-prev".to_owned()),
            shared_with_organization: Set(false),
            broken_reason: Set(None),
            broken_at: Set(None),
        }
        .insert(&state.db)
        .await
        .unwrap();
        oxploy_infra::db::entities::github::ActiveModel {
            github_id: Set("gh-prev022".to_owned()),
            github_app_name: Set(None),
            github_app_id: Set(Some(7722)),
            github_client_id: Set(None),
            github_client_secret: Set(None),
            github_installation_id: Set(Some("71".to_owned())),
            github_private_key: Set(Some(oxploy_test_support::fixtures::TEST_RSA_PEM.to_owned())),
            github_webhook_secret: Set(None),
            git_provider_id: Set("gp-prev".to_owned()),
            github_url: Set(fake.base_url()),
            github_app_permissions: Set(None),
            github_app_events: Set(None),
            github_missing_permissions: Set(None),
            github_permissions_synced_at: Set(None),
            github_permissions_sync_error: Set(None),
        }
        .insert(&state.db)
        .await
        .unwrap();

        let (pr, build) = github_preview_build_with_filter(
            &state,
            &app,
            GithubPreviewAsk {
                owner: "acme",
                repo: "api",
                pr_number: 7,
                branch: "feat-x",
                commit_sha: Some(head_sha.clone()),
                ask: &|_| true,
            },
        )
        .await
        .unwrap();
        assert_eq!(pr.head_sha.as_deref(), Some(head_sha.as_str()));
        assert_eq!(build.branch, "feat-x");
        assert_eq!(build.commit_sha.as_deref(), Some(head_sha.as_str()));
        assert_eq!(build.pull_request_head, Some(7));
        assert_eq!(build.github_id.as_deref(), Some("gh-prev022"));
        assert!(!build.is_public_pull_request, "a writer's fork build is no public one");
    }
}
