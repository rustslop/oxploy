//! Compose management endpoints.

#![allow(missing_docs, clippy::double_ended_iterator_last)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::log_window::{LogRange, LogWindow, labelled_container, read_window};
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::groups::{Capability, CapabilityResource};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::ApplicationStatus;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::application::{
    CancelDeploymentResponse, CleanQueuesResponse, ClearDeploymentsResponse, DeployByTokenResponse,
    EnvTextResponse, KillBuildResponse, OperationOkResponse, RefreshTokenResponse,
};
use super::registry::PullCredentials;

/// Response for compose resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposeResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub description: Option<String>,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub network_id: Option<String>,
    pub compose_source_type: String,
    pub compose_type: String,
    pub compose_status: String,
    pub repo_url: Option<String>,
    pub branch: Option<String>,
    /// Stored raw compose YAML (J-24, run 6): the FE editor
    /// (`ComposeDetail.svelte`) initializes from `compose.compose_content`,
    /// which the response never carried, so the editor always opened empty.
    /// This is the user-authored `compose_file` column verbatim — the same
    /// content the FE round-trips on save; no resolved env/secret material.
    pub compose_content: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Compose command that builds the images before the stack starts (CMP-012); empty when the start command builds.
    pub build_command: String,
    /// Whether the compose file deploys exactly as given, with no labels or networks (CMP-013).
    pub raw_mode: bool,
    /// The compose files applied after the compose file, in order (CMP-017).
    pub compose_files: Vec<String>,
    /// Whether a deploy starts nothing when no service changed since the last one (CMP-018).
    pub only_if_changed: bool,
}

/// What deploying a compose answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposeDeployResponse {
    pub job_id: String,
    #[serde(rename = "deploymentId")]
    pub deployment_id: String,
    pub status: String,
}

/// What stopping a compose answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposeStopResponse {
    pub ok: bool,
    pub stopped: bool,
}

/// What starting a compose answers: either it started, or it fell back to a
/// full deploy.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposeStartResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    #[serde(rename = "deploymentId", skip_serializing_if = "Option::is_none")]
    pub deployment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// What committing an edit of a Git-backed compose file answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposeCommitResponse {
    pub commit: String,
    pub branch: String,
    pub path: String,
    pub message: String,
}

/// The logs of a compose service.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposeLogsResponse {
    pub logs: String,
    #[serde(rename = "containerId")]
    pub container_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// Whether the range holds older lines than the ones returned.
    pub truncated: bool,
    /// The time of the oldest line read, as RFC 3339.
    #[serde(rename = "first_timestamp")]
    pub first_timestamp: Option<String>,
    /// The time of the newest line read, as RFC 3339.
    #[serde(rename = "last_timestamp")]
    pub last_timestamp: Option<String>,
}

/// The source type of a compose file.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposeSourceTypeResponse {
    #[serde(rename = "sourceType")]
    pub source_type: String,
}

/// The compose content a deploy would write.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ConvertedComposeResponse {
    #[serde(rename = "composeFile")]
    pub compose_file: String,
}

/// The command a compose service starts with.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DefaultCommandResponse {
    pub command: String,
}

/// The tags of a template and the template that was asked for.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TemplateTagsResponse {
    pub tags: Vec<String>,
    #[serde(rename = "templateId")]
    pub template_id: Option<String>,
}

/// One domain a processed template resolved.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TemplateProcessedDomain {
    pub service_name: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

/// One file mount a processed template resolved.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TemplateProcessedMount {
    pub file_path: String,
    pub content: String,
}

/// The environment, domains and mounts a template processes to.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProcessTemplateResponse {
    pub envs: Vec<String>,
    pub domains: Vec<TemplateProcessedDomain>,
    pub mounts: Vec<TemplateProcessedMount>,
}

/// One suggested template for a compose prompt.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiSuggestion {
    pub template_id: String,
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub format: TemplateFormat,
    pub score: usize,
}

/// The templates suggested for a compose prompt and how the remote catalog
/// was got.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AiSuggestResponse {
    pub suggestions: Vec<AiSuggestion>,
    pub remote: RemoteSource,
}

/// The response of a compose from its row alone, with no account read: what
/// [`ComposeResponse::read`] answers where the account it names is gone.
impl From<oxploy_infra::db::entities::compose::Model> for ComposeResponse {
    fn from(m: oxploy_infra::db::entities::compose::Model) -> Self {
        Self::linked_on(m, &super::github::SourceHosts::default())
    }
}

/// The `branch` the response of a compose names (GIT-043, GIT-057): the one
/// its clone reads, as `compose_clone_branch` of `oxploy-jobs` reads it. For a
/// `git` source it is the one its `custom_git_branch` holds where that is not
/// empty and else the shared `branch`
/// ([`oxploy_jobs::deploy::git_clone_branch`]). For a `gitlab`, `gitea` or
/// `bitbucket` source it is the one of the column of its host where that holds
/// something but blanks, and else the shared `branch`
/// ([`oxploy_jobs::deploy::compose_source_columns`]), as the response of an
/// application names it (GIT-039), so that a `PATCH` answers the branch it
/// wrote. For any other source it is the shared `branch` as it is stored.
fn compose_branch(m: &oxploy_infra::db::entities::compose::Model) -> Option<String> {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;

    if m.source_type == SourceTypeCompose::Git {
        oxploy_jobs::deploy::git_clone_branch(m.custom_git_branch.as_deref(), m.branch.as_deref())
    } else {
        oxploy_jobs::deploy::compose_source_columns(m).branch.map(str::to_owned)
    }
}

impl ComposeResponse {
    /// The response of `m` with `repo_url` on the host its clone goes to, as
    /// `hosts` knows the accounts (GIT-033, GIT-038), and with the `branch`
    /// its clone reads ([`compose_branch`], GIT-043, GIT-057).
    fn linked_on(
        m: oxploy_infra::db::entities::compose::Model,
        hosts: &super::github::SourceHosts,
    ) -> Self {
        let compose_files = m.extra_compose_files();
        let repo_url = super::github::compose_repo_url(&m, hosts);
        let branch = compose_branch(&m);
        Self {
            id: m.compose_id,
            name: m.name,
            app_name: m.app_name,
            description: m.description,
            environment_id: m.environment_id,
            server_id: m.server_id,
            network_id: m.network_id,
            compose_source_type: format!("{:?}", m.source_type).to_lowercase(),
            compose_type: compose_type_name(m.compose_type).to_owned(),
            compose_status: format!("{:?}", m.compose_status).to_lowercase(),
            repo_url,
            branch,
            compose_content: Some(m.compose_file),
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
            build_command: m.build_command,
            raw_mode: m.raw_mode,
            compose_files,
            only_if_changed: m.only_if_changed,
        }
    }

    /// The response of `m` as the routes answer it: [`Self::linked_on`] on
    /// the host its clone goes to, read from the account it names (GIT-033,
    /// GIT-038).
    ///
    /// # Errors
    ///
    /// [`ApiError::Internal`] when the account could not be read.
    pub(crate) async fn read(
        db: &sea_orm::DatabaseConnection,
        compose: oxploy_infra::db::entities::compose::Model,
    ) -> Result<Self, ApiError> {
        let hosts = super::github::hosts_of(db, (&compose).into()).await?;
        Ok(Self::linked_on(compose, &hosts))
    }
}

/// The responses of `composes`, each `repo_url` on the host its clone goes
/// to, the accounts read in one query for each host (GIT-033, GIT-038).
///
/// # Errors
///
/// [`ApiError::Internal`] when the accounts could not be read.
async fn compose_responses(
    db: &sea_orm::DatabaseConnection,
    composes: Vec<oxploy_infra::db::entities::compose::Model>,
) -> Result<Vec<ComposeResponse>, ApiError> {
    let hosts = super::github::SourceHosts::read(
        db,
        composes.iter().map(super::github::RepositorySource::from),
    )
    .await?;
    Ok(composes.into_iter().map(|compose| ComposeResponse::linked_on(compose, &hosts)).collect())
}

/// Scoping query for the compose list (J-17, run 6).
///
/// The handler previously read only `{page, per_page}` (despite its
/// "filtered by environment" doc) and always returned the whole table.
/// `project_id` scopes through the project's environments;
/// `environment_id` scopes to one environment.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListComposesQuery {
    /// Scope to a project (resolved through its environments).
    pub project_id: Option<String>,
    /// Scope to a single environment.
    pub environment_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListComposesQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// List compose services, optionally scoped by project/environment.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose",
    operation_id = "compose_list_composes",
    tag = "compose",
    params(ListComposesQuery),
    responses((status = OK, body = PaginatedResponse<ComposeResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_composes(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListComposesQuery>,
) -> Result<Json<PaginatedResponse<ComposeResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let params = query.pagination();
    let composes = if let Some(env_id) = query.environment_id {
        oxploy_infra::db::entities::compose::Entity::find()
            .filter(oxploy_infra::db::entities::compose::Column::EnvironmentId.eq(env_id))
            .all(&state.db)
            .await?
    } else if let Some(project_id) = query.project_id {
        let env_ids: Vec<String> =
            oxploy_infra::db::services::core::find_environments_by_project(&state.db, &project_id)
                .await?
                .into_iter()
                .map(|e| e.environment_id)
                .collect();
        if env_ids.is_empty() {
            Vec::new()
        } else {
            oxploy_infra::db::entities::compose::Entity::find()
                .filter(oxploy_infra::db::entities::compose::Column::EnvironmentId.is_in(env_ids))
                .all(&state.db)
                .await?
        }
    } else {
        oxploy_infra::db::services::infra::paginate::<oxploy_infra::db::entities::compose::Entity>(
            &state.db,
            params.page as u64,
            params.limit(),
        )
        .await?
        .data
    };
    let allowed_envs = auth.allowed_environment_ids(&state.db).await?;
    let composes: Vec<_> = composes
        .into_iter()
        .filter(|c| {
            allowed_envs.as_ref().is_none_or(|set| set.contains(&c.environment_id))
                && auth.can_access_service(&c.compose_id)
        })
        .collect();
    let total = composes.len();
    let items = compose_responses(&state.db, composes).await?;
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a compose service.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateComposeRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(length(min = 1))]
    pub project_id: String,
    /// Explicit environment to parent the compose to. When absent the
    /// project's default (or first) environment is used — the project id is
    /// never stored as the environment id (run-2 finding 8).
    #[garde(skip)]
    pub environment_id: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(skip)]
    pub network_id: Option<String>,
    #[garde(skip)]
    pub compose_source_type: Option<String>,
    #[garde(skip)]
    pub repo_url: Option<String>,
    #[garde(skip)]
    pub branch: Option<String>,
    #[garde(skip)]
    pub compose_content: Option<String>,
    #[garde(skip)]
    pub owner: Option<String>,
    #[garde(skip)]
    pub repository: Option<String>,
    #[garde(skip)]
    pub custom_git_url: Option<String>,
    #[garde(skip)]
    pub custom_git_branch: Option<String>,
    #[garde(skip)]
    pub auto_deploy: Option<bool>,
    #[garde(skip)]
    pub trigger_type: Option<String>,
    #[garde(skip)]
    pub watch_paths: Option<Vec<String>>,
    #[garde(skip)]
    pub command: Option<String>,
    #[garde(skip)]
    pub compose_path: Option<String>,
    #[garde(skip)]
    pub enable_submodules: Option<bool>,
    /// Compose command that builds the images before the stack starts
    /// (CMP-012). Sanitized like the start command, here at save time.
    #[garde(skip)]
    pub build_command: Option<String>,
    /// Deploy the compose file exactly as given: no domain labels, no
    /// networks, no suffix (CMP-013).
    #[garde(skip)]
    pub raw_mode: Option<bool>,
    /// The compose files applied after the compose file, in order (CMP-017):
    /// each overrides the one before it, as `docker compose -f a -f b` reads
    /// them. A path is relative to the compose code directory.
    #[garde(skip)]
    pub compose_files: Option<Vec<String>>,
    /// Start nothing on a deploy where no service changed since the last one,
    /// and only the services that did (CMP-018).
    #[garde(skip)]
    pub only_if_changed: Option<bool>,
    /// `docker-compose` (the default) or `stack` for a Swarm stack (CMP-004).
    #[garde(skip)]
    pub compose_type: Option<String>,
    /// The GitHub account (for its App) a `github` compose clones with
    /// (CMP-028, CMP-036).
    #[garde(skip)]
    pub github_id: Option<String>,
}

/// The most compose files a compose lists after its own.
const MAX_EXTRA_COMPOSE_FILES: usize = 16;

/// The longest path a listed compose file may have.
const MAX_COMPOSE_FILE_PATH: usize = 255;

/// The compose files a request lists after the compose file (CMP-017).
///
/// Each is checked as `composePath` is: a relative path inside the compose code
/// directory. The same file is not listed twice.
fn validate_compose_files(files: &[String]) -> Result<Vec<String>, ApiError> {
    let invalid = |reason: String| super::field_validation_error("compose_files", reason);
    if files.len() > MAX_EXTRA_COMPOSE_FILES {
        return Err(invalid(format!(
            "at most {MAX_EXTRA_COMPOSE_FILES} compose files can follow the compose file, not {}",
            files.len()
        )));
    }
    let mut seen = std::collections::HashSet::new();
    for file in files {
        if file.trim().is_empty()
            || file.len() > MAX_COMPOSE_FILE_PATH
            || oxploy_jobs::compose_builder::ensure_relative_path(file).is_err()
        {
            return Err(invalid(format!(
                "compose file {file:?} is not a path inside the compose code directory: use a \
                 relative path of at most {MAX_COMPOSE_FILE_PATH} characters with no '..' in it"
            )));
        }
        if !seen.insert(file) {
            return Err(invalid(format!("compose file {file:?} is listed twice")));
        }
    }
    Ok(files.to_vec())
}

/// The 422 that answers a compose build command the deploy would refuse
/// (CMP-012): it goes through the start command's sanitizer, so a shell
/// character is refused when it is saved and not only when a deploy fails.
fn validate_build_command(command: &str) -> Result<String, ApiError> {
    oxploy_jobs::compose_builder::sanitize_command(command).map_err(|err| match err {
        oxploy_jobs::JobError::DeployFailed(reason) => {
            super::field_validation_error("build_command", reason)
        }
        other => super::field_validation_error("build_command", other.to_string()),
    })
}

/// Answer 422 when a compose would be raw mode with an option raw mode cannot
/// honor (CMP-013). The arguments are the values the compose would have after
/// the change.
fn reject_raw_mode_conflicts(
    raw_mode: bool,
    randomize: bool,
    isolated_deployment: bool,
    network_id: Option<&str>,
    only_if_changed: bool,
) -> Result<(), ApiError> {
    match oxploy_jobs::compose_builder::raw_mode_conflicts(
        raw_mode,
        randomize,
        isolated_deployment,
        network_id,
        only_if_changed,
    )
    .first()
    {
        Some(conflict) => {
            Err(super::field_validation_error(conflict.field, conflict.reason.clone()))
        }
        None => Ok(()),
    }
}

/// The 422 that answers a deploy of the compose file `content`: what its
/// project's policy refuses and, when `validate` is set, what no deploy could
/// start (CMP-021). Nothing is queued for a file refused here.
fn refuse_undeployable(
    policy: oxploy_domain::compose::policy::ComposePolicy,
    content: &str,
    validate: bool,
) -> Result<(), ApiError> {
    let mut reasons = Vec::new();
    if policy.refuses_anything() {
        let violations = oxploy_jobs::compose_builder::policy_violations(content, &policy)
            .map_err(|e| super::field_validation_error("compose_content", e.to_string()))?;
        reasons.extend(violations.iter().map(|violation| violation.reason()));
    }
    if validate {
        reasons.extend(oxploy_jobs::compose_builder::compose_file_problems(content));
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(super::field_validation_error(
            "compose_content",
            oxploy_jobs::compose_builder::joined_reasons(&reasons),
        ))
    }
}

/// Refuse a deploy of `compose` before anything is queued, when the file a
/// deploy would read is held in Oxploy (CMP-021): the project's policy and,
/// for a file that is the whole stack, the validation. A Git-backed compose is
/// read by its worker, which refuses there; a compose with files of its own is
/// validated on the merge the worker makes.
pub(crate) async fn ensure_deployable(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;
    if !matches!(compose.source_type, SourceTypeCompose::Raw) {
        return Ok(());
    }
    let policy = super::compose_policy::of_compose(&state.db, compose).await?;
    let whole_file = !compose.raw_mode && compose.extra_compose_files().is_empty();
    refuse_undeployable(policy, &compose.compose_file, whole_file)
}

/// Create a new compose service.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose",
    operation_id = "compose_create_compose",
    tag = "compose",
    request_body = CreateComposeRequest,
    responses((status = OK, body = ComposeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateComposeRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Compose)?;
    crate::tenancy::require_named_server(&auth, &state.db, body.server_id.as_deref()).await?;
    super::git_provider::require_account_use(
        &state.db,
        &auth,
        oxploy_infra::db::entities::enums::GitProviderType::Github,
        body.github_id.as_deref(),
    )
    .await?;
    super::require_attach_to_server(&auth, body.server_id.as_deref(), None)?;
    body.validate()?;
    // J-22 (run 6): the name doubles as `app_name` and later becomes a
    // docker CLI argv token (`docker compose -p <name>`, `docker stack rm`)
    // — reject invalid charsets (flag/path injection) with a 400 before any
    // insert.
    super::validate_name_arg(&body.name)?;

    let (resolved_server_id, resolved_network_id) =
        super::network::resolve_and_validate_target_network(
            &state.db,
            body.server_id.as_deref(),
            None,
            body.network_id.as_deref(),
        )
        .await?;
    let build_command = body.build_command.as_deref().map(validate_build_command).transpose()?;
    let raw_mode = body.raw_mode.unwrap_or(false);
    let only_if_changed = body.only_if_changed.unwrap_or(false);
    let compose_files = body.compose_files.as_deref().map(validate_compose_files).transpose()?;
    reject_raw_mode_conflicts(
        raw_mode,
        false,
        false,
        resolved_network_id.as_deref(),
        only_if_changed,
    )?;

    // Resolve the environment the compose is parented to: an explicit
    // `environment_id` wins (validated to exist); otherwise the project's
    // default environment. Never the project id itself (run-2 finding 8).
    let environment_id = if let Some(eid) = body.environment_id.as_deref() {
        oxploy_infra::db::services::core::find_environment_by_id(&state.db, eid)
            .await?
            .ok_or_else(|| ApiError::BadRequest(format!("environment {eid} not found")))?;
        eid.to_owned()
    } else {
        let envs = oxploy_infra::db::services::core::find_environments_by_project(
            &state.db,
            &body.project_id,
        )
        .await?;
        envs.iter()
            .find(|e| e.is_default)
            .or_else(|| envs.first())
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| {
                ApiError::BadRequest(format!(
                    "no environment found for project {}",
                    body.project_id
                ))
            })?
    };

    crate::tenancy::require_target_environment(&auth, &state.db, &environment_id, Action::Create)
        .await?;
    let source_type = created_source_type(body.compose_source_type.as_deref())?;
    let trigger_type = created_trigger_type(body.trigger_type.as_deref())?;
    let compose_type = created_compose_type(body.compose_type.as_deref())?;
    let compose = oxploy_infra::db::services::core::create_compose(
        &state.db,
        body.name.clone(),
        body.name.clone(), // app_name
        environment_id,
        body.compose_content.unwrap_or_default(),
        source_type,
    )
    .await?;

    // Apply optional fields via update.
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = compose.clone().into();
    if let Some(desc) = body.description {
        active.description = Set(Some(desc));
    }
    if body.server_id.is_some() || resolved_server_id.is_some() {
        active.server_id = Set(resolved_server_id);
    }
    if resolved_network_id.is_some() {
        active.network_id = Set(resolved_network_id);
    }
    if let Some(branch) = body.branch {
        active.branch = Set(Some(branch));
    }
    if let Some(ref repo_url) = body.repo_url {
        active.repository = Set(repo_url.split('/').last().map(|s| s.to_string()));
    }
    if let Some(repository) = body.repository {
        active.repository = Set(Some(repository));
    }
    if let Some(owner) = body.owner {
        active.owner = Set(Some(owner));
    }
    if let Some(url) = body.custom_git_url {
        active.custom_git_url = Set(Some(url));
    }
    if let Some(branch) = body.custom_git_branch {
        active.custom_git_branch = Set(Some(branch));
    }
    if let Some(auto_deploy) = body.auto_deploy {
        active.auto_deploy = Set(Some(auto_deploy));
    }
    if let Some(parsed) = trigger_type {
        active.trigger_type = Set(Some(parsed));
    }
    if let Some(watch_paths) = body.watch_paths {
        active.watch_paths = Set(Some(watch_paths));
    }
    if let Some(command) = body.command {
        active.command = Set(command);
    }
    if let Some(compose_path) = body.compose_path {
        // `composePath` is joined to the compose code dir at deploy time —
        // reject traversal/absolute values at the write boundary (judge
        // compose-templates round 10, finding 1).
        validate_compose_path(&compose_path)?;
        active.compose_path = Set(compose_path);
    }
    if let Some(enable_submodules) = body.enable_submodules {
        active.enable_submodules = Set(enable_submodules);
    }
    if let Some(command) = build_command {
        active.build_command = Set(command);
    }
    if let Some(kind) = compose_type {
        active.compose_type = Set(kind);
    }
    if let Some(github_id) = body.github_id {
        active.github_id = Set(Some(github_id));
    }
    active.raw_mode = Set(raw_mode);
    active.only_if_changed = Set(only_if_changed);
    if let Some(files) = compose_files {
        active.compose_files = Set(Some(serde_json::json!(files)));
    }

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::read(&state.db, updated).await?))
}

/// Validate a user-provided `composePath` (RFC 9457 400 on traversal).
fn validate_compose_path(path: &str) -> Result<(), ApiError> {
    oxploy_jobs::compose_builder::ensure_relative_path(path)
        .map_err(|e| ApiError::BadRequest(format!("composePath rejected: {e}")))
}

/// Get a compose service by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/{id}",
    operation_id = "compose_get_compose",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ComposeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    auth.require_env_and_service_access(
        &state.db,
        &compose.environment_id,
        &compose.compose_id,
        Action::Read,
        &format!("compose {id}"),
    )
    .await?;
    Ok(Json(ComposeResponse::read(&state.db, compose).await?))
}

/// Request body for updating a compose service.
///
/// Git source fields (compose-templates task 11) round-trip the full
/// upstream `update` shape: `sourceType`, per-provider repo/owner/branch,
/// `customGitUrl`/`customGitBranch`, `autoDeploy`, `triggerType`,
/// `watchPaths`, plus the deploy-shaping fields (`command`, `composePath`,
/// `enableSubmodules`, `suffix`, `randomize`, `createEnvFile`).
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateComposeRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub network_id: Option<Option<String>>,
    #[garde(skip)]
    pub compose_content: Option<String>,
    #[garde(skip)]
    pub compose_source_type: Option<String>,
    #[garde(skip)]
    pub repository: Option<String>,
    #[garde(skip)]
    pub owner: Option<String>,
    #[garde(skip)]
    pub branch: Option<String>,
    #[garde(skip)]
    pub custom_git_url: Option<String>,
    #[garde(skip)]
    pub custom_git_branch: Option<String>,
    #[garde(skip)]
    pub auto_deploy: Option<bool>,
    #[garde(skip)]
    pub trigger_type: Option<String>,
    #[garde(skip)]
    pub watch_paths: Option<Vec<String>>,
    #[garde(skip)]
    pub command: Option<String>,
    #[garde(skip)]
    pub compose_path: Option<String>,
    #[garde(skip)]
    pub enable_submodules: Option<bool>,
    #[garde(skip)]
    pub randomize: Option<bool>,
    #[garde(skip)]
    pub suffix: Option<String>,
    #[garde(skip)]
    pub create_env_file: Option<bool>,
    /// Compose command that builds the images before the stack starts
    /// (CMP-012). Sanitized like the start command, here at save time.
    #[garde(skip)]
    pub build_command: Option<String>,
    /// Deploy the compose file exactly as given: no domain labels, no
    /// networks, no suffix (CMP-013).
    #[garde(skip)]
    pub raw_mode: Option<bool>,
    /// The compose files applied after the compose file, in order (CMP-017).
    /// An empty list removes them all.
    #[garde(skip)]
    pub compose_files: Option<Vec<String>>,
    /// Start nothing on a deploy where no service changed since the last one,
    /// and only the services that did (CMP-018).
    #[garde(skip)]
    pub only_if_changed: Option<bool>,
    /// `docker-compose` (the default) or `stack` for a Swarm stack (CMP-004).
    #[garde(skip)]
    pub compose_type: Option<String>,
    /// The GitHub account (for its App) a `github` compose clones with
    /// (CMP-028, CMP-036).
    #[garde(skip)]
    pub github_id: Option<String>,
    /// The Azure DevOps account an `azure` compose clones with (GIT-077).
    #[garde(skip)]
    pub azure_devops_id: Option<String>,
    #[garde(skip)]
    pub azure_project: Option<String>,
    #[garde(skip)]
    pub azure_repository: Option<String>,
    #[garde(skip)]
    pub azure_branch: Option<String>,
}

/// Parse a `sourceType` string into the compose source enum.
fn parse_source_type(value: &str) -> Option<oxploy_infra::db::entities::enums::SourceTypeCompose> {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;
    match value {
        "github" => Some(SourceTypeCompose::Github),
        "gitlab" => Some(SourceTypeCompose::Gitlab),
        "bitbucket" => Some(SourceTypeCompose::Bitbucket),
        "gitea" => Some(SourceTypeCompose::Gitea),
        "azure" => Some(SourceTypeCompose::Azure),
        "git" => Some(SourceTypeCompose::Git),
        "raw" => Some(SourceTypeCompose::Raw),
        _ => None,
    }
}

fn unknown_source_type(value: &str) -> ApiError {
    ApiError::BadRequest(format!(
        "unknown compose source type {value:?}: compose_source_type must be one of github, \
         gitlab, bitbucket, gitea, azure, git, raw"
    ))
}

fn created_source_type(
    named: Option<&str>,
) -> Result<oxploy_infra::db::entities::enums::SourceTypeCompose, ApiError> {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;
    match named {
        Some(value) => parse_source_type(value).ok_or_else(|| unknown_source_type(value)),
        None => Ok(SourceTypeCompose::Raw),
    }
}

/// Parse a `triggerType` string into the enum.
fn parse_trigger_type(value: &str) -> Option<oxploy_infra::db::entities::enums::TriggerType> {
    use oxploy_infra::db::entities::enums::TriggerType;
    match value {
        "push" => Some(TriggerType::Push),
        "tag" => Some(TriggerType::Tag),
        _ => None,
    }
}

fn unknown_trigger_type(value: &str) -> ApiError {
    ApiError::BadRequest(format!(
        "unknown trigger type {value:?}: trigger_type must be one of push, tag"
    ))
}

/// Parse a `compose_type` string into the compose type enum (CMP-004):
/// `docker-compose` for a standalone project, `stack` for a Swarm stack.
fn parse_compose_type(
    value: &str,
) -> Result<oxploy_infra::db::entities::enums::ComposeType, ApiError> {
    use oxploy_infra::db::entities::enums::ComposeType;
    match value {
        "docker-compose" => Ok(ComposeType::DockerCompose),
        "stack" => Ok(ComposeType::Stack),
        _ => Err(ApiError::BadRequest(format!(
            "unknown compose type {value:?}: compose_type must be one of docker-compose, stack"
        ))),
    }
}

/// The compose type a request names, when it names one.
fn created_compose_type(
    named: Option<&str>,
) -> Result<Option<oxploy_infra::db::entities::enums::ComposeType>, ApiError> {
    named.map(parse_compose_type).transpose()
}

/// How a compose type is written in answers.
fn compose_type_name(kind: oxploy_infra::db::entities::enums::ComposeType) -> &'static str {
    use oxploy_infra::db::entities::enums::ComposeType;
    match kind {
        ComposeType::DockerCompose => "docker-compose",
        ComposeType::Stack => "stack",
    }
}

fn created_trigger_type(
    named: Option<&str>,
) -> Result<Option<oxploy_infra::db::entities::enums::TriggerType>, ApiError> {
    match named {
        Some(value) => {
            parse_trigger_type(value).map(Some).ok_or_else(|| unknown_trigger_type(value))
        }
        None => Ok(None),
    }
}

/// The columns `PATCH /compose/{id}` writes a `branch`, an `owner` and a
/// `repository` to (GIT-057).
///
/// The clone of a `gitlab`, `gitea` or `bitbucket` compose reads the columns
/// of its host before the shared `branch`, `owner` and `repository` where they
/// hold something but blanks (GIT-034), so a value written to a shared column
/// alone is cloned by none. Each value is written to the column that is read
/// first, as `PATCH /applications/{id}` writes it (GIT-035). A `branch` of a
/// `git` compose goes to its `custom_git_branch` where that is not empty, and
/// else to the shared `branch` (GIT-047), and a `repository` to its
/// `custom_git_url` where that is not empty, and else to the shared
/// `repository` (GIT-046).
#[derive(Debug, Clone, Copy)]
struct SourceColumns {
    branch: oxploy_infra::db::entities::compose::Column,
    owner: oxploy_infra::db::entities::compose::Column,
    repository: oxploy_infra::db::entities::compose::Column,
}

impl SourceColumns {
    /// The columns the clone of `compose` reads first for the source `source`,
    /// the one it has once the request is written: a column of the host of a
    /// `gitlab`, `gitea` or `bitbucket` source that holds something, and else
    /// the shared one. For a `git` source it is `custom_git_branch` and
    /// `custom_git_url` where those are not empty, blanks included, as the
    /// clone reads them (GIT-047, GIT-046).
    fn of(
        compose: &oxploy_infra::db::entities::compose::Model,
        source: oxploy_infra::db::entities::enums::SourceTypeCompose,
    ) -> Self {
        use oxploy_infra::db::entities::compose::Column as C;
        use oxploy_infra::db::entities::enums::SourceTypeCompose;

        let held = |value: &Option<String>| value.as_deref().is_some_and(|v| !v.trim().is_empty());
        let mut columns = Self { branch: C::Branch, owner: C::Owner, repository: C::Repository };
        match source {
            SourceTypeCompose::Gitlab => {
                if held(&compose.gitlab_branch) {
                    columns.branch = C::GitlabBranch;
                }
                if held(&compose.gitlab_path_namespace) {
                    columns.owner = C::GitlabPathNamespace;
                } else if held(&compose.gitlab_owner) {
                    columns.owner = C::GitlabOwner;
                }
                if held(&compose.gitlab_repository) {
                    columns.repository = C::GitlabRepository;
                }
            }
            SourceTypeCompose::Gitea => {
                if held(&compose.gitea_branch) {
                    columns.branch = C::GiteaBranch;
                }
                if held(&compose.gitea_owner) {
                    columns.owner = C::GiteaOwner;
                }
                if held(&compose.gitea_repository) {
                    columns.repository = C::GiteaRepository;
                }
            }
            SourceTypeCompose::Bitbucket => {
                if held(&compose.bitbucket_branch) {
                    columns.branch = C::BitbucketBranch;
                }
                if held(&compose.bitbucket_owner) {
                    columns.owner = C::BitbucketOwner;
                }
                if held(&compose.bitbucket_repository_slug) {
                    columns.repository = C::BitbucketRepositorySlug;
                } else if held(&compose.bitbucket_repository) {
                    columns.repository = C::BitbucketRepository;
                }
            }
            SourceTypeCompose::Azure => {
                if held(&compose.azure_branch) {
                    columns.branch = C::AzureBranch;
                }
                if held(&compose.azure_project) {
                    columns.owner = C::AzureProject;
                }
                if held(&compose.azure_repository) {
                    columns.repository = C::AzureRepository;
                }
            }
            SourceTypeCompose::Git => {
                if compose.custom_git_branch.as_deref().is_some_and(|custom| !custom.is_empty()) {
                    columns.branch = C::CustomGitBranch;
                }
                if compose.custom_git_url.as_deref().is_some_and(|custom| !custom.is_empty()) {
                    columns.repository = C::CustomGitUrl;
                }
            }
            SourceTypeCompose::Github | SourceTypeCompose::Raw => {}
        }
        columns
    }
}

/// Update a compose service by ID.
///
/// A `branch`, an `owner` and a `repository` go to the columns the clone of
/// the compose reads first ([`SourceColumns`], GIT-057): those of the host of
/// a `gitlab`, `gitea` or `bitbucket` compose where they hold something, and
/// else the shared `branch`, `owner` and `repository`. A `branch` of a `git`
/// compose goes to its `custom_git_branch` where that is not empty (GIT-047),
/// and a `repository` to its `custom_git_url` where that is not empty
/// (GIT-046). A `custom_git_url` or a `custom_git_branch` the request names
/// itself is written after those and wins.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/compose/{id}",
    operation_id = "compose_update_compose",
    tag = "compose",
    params(("id" = String, Path)),
    request_body = UpdateComposeRequest,
    responses((status = OK, body = ComposeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateComposeRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    crate::tenancy::require_named_server(&auth, &state.db, body.server_id.as_deref()).await?;
    super::git_provider::require_account_use(
        &state.db,
        &auth,
        oxploy_infra::db::entities::enums::GitProviderType::Github,
        body.github_id.as_deref(),
    )
    .await?;
    super::git_provider::require_account_use(
        &state.db,
        &auth,
        oxploy_infra::db::entities::enums::GitProviderType::Azure,
        body.azure_devops_id.as_deref(),
    )
    .await?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    super::require_attach_to_server(
        &auth,
        body.server_id.as_deref(),
        existing.server_id.as_deref(),
    )?;

    let requested_network_id = match body.network_id.as_ref() {
        Some(opt) => opt.as_deref(),
        None => existing.network_id.as_deref(),
    };
    let (resolved_server_id, resolved_network_id) =
        super::network::resolve_and_validate_target_network(
            &state.db,
            body.server_id.as_deref(),
            existing.server_id.as_deref(),
            requested_network_id,
        )
        .await?;
    let build_command = body.build_command.as_deref().map(validate_build_command).transpose()?;
    // Raw mode cannot suffix, label or attach: a change that would leave it
    // with an option that does one of those is refused, not ignored (CMP-013).
    reject_raw_mode_conflicts(
        body.raw_mode.unwrap_or(existing.raw_mode),
        body.randomize.unwrap_or(existing.randomize),
        existing.isolated_deployment,
        requested_network_id,
        body.only_if_changed.unwrap_or(existing.only_if_changed),
    )?;
    let compose_files = body.compose_files.as_deref().map(validate_compose_files).transpose()?;

    let existing_server_id = existing.server_id.clone();
    // The source the compose has once the request is written: its own, or the
    // one the request names. The columns a value goes to are chosen for that
    // one, so a request that changes the source writes where the clone reads
    // from then on.
    let source = match body.compose_source_type.as_deref() {
        Some(named) => parse_source_type(named).ok_or_else(|| unknown_source_type(named))?,
        None => existing.source_type,
    };
    let source_columns = SourceColumns::of(&existing, source);
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(desc) = body.description {
        active.description = Set(Some(desc));
    }
    if body.server_id.is_some() || resolved_server_id != existing_server_id {
        active.server_id = Set(resolved_server_id);
    }
    if body.network_id.is_some() {
        active.network_id = Set(resolved_network_id);
    }
    if let Some(compose_content) = body.compose_content {
        active.compose_file = Set(compose_content);
    }
    if body.compose_source_type.is_some() {
        active.source_type = Set(source);
    }
    if let Some(repository) = body.repository {
        active.set(source_columns.repository, Some(repository).into());
    }
    if let Some(owner) = body.owner {
        active.set(source_columns.owner, Some(owner).into());
    }
    if let Some(branch) = body.branch {
        active.set(source_columns.branch, Some(branch).into());
    }
    if let Some(url) = body.custom_git_url {
        active.custom_git_url = Set(Some(url));
    }
    if let Some(branch) = body.custom_git_branch {
        active.custom_git_branch = Set(Some(branch));
    }
    if let Some(auto_deploy) = body.auto_deploy {
        active.auto_deploy = Set(Some(auto_deploy));
    }
    if let Some(ref trigger) = body.trigger_type {
        let parsed = parse_trigger_type(trigger).ok_or_else(|| unknown_trigger_type(trigger))?;
        active.trigger_type = Set(Some(parsed));
    }
    if let Some(watch_paths) = body.watch_paths {
        active.watch_paths = Set(Some(watch_paths));
    }
    if let Some(command) = body.command {
        active.command = Set(command);
    }
    if let Some(compose_path) = body.compose_path {
        // Same traversal guard as create (judge round 10, finding 1).
        validate_compose_path(&compose_path)?;
        active.compose_path = Set(compose_path);
    }
    if let Some(enable_submodules) = body.enable_submodules {
        active.enable_submodules = Set(enable_submodules);
    }
    if let Some(randomize) = body.randomize {
        active.randomize = Set(randomize);
    }
    if let Some(suffix) = body.suffix {
        active.suffix = Set(suffix);
    }
    if let Some(create_env_file) = body.create_env_file {
        active.create_env_file = Set(create_env_file);
    }
    if let Some(command) = build_command {
        active.build_command = Set(command);
    }
    if let Some(raw_mode) = body.raw_mode {
        active.raw_mode = Set(raw_mode);
    }
    if let Some(files) = compose_files {
        active.compose_files = Set(Some(serde_json::json!(files)));
    }
    if let Some(named) = body.compose_type.as_deref() {
        active.compose_type = Set(parse_compose_type(named)?);
    }
    if let Some(github_id) = body.github_id {
        active.github_id = Set(Some(github_id));
    }
    if let Some(id) = body.azure_devops_id {
        active.azure_devops_id = Set(Some(id).filter(|id| !id.is_empty()));
    }
    if let Some(project) = body.azure_project {
        active.azure_project = Set(Some(project));
    }
    if let Some(repository) = body.azure_repository {
        active.azure_repository = Set(Some(repository));
    }
    if let Some(branch) = body.azure_branch {
        active.azure_branch = Set(Some(branch));
    }
    if let Some(only_if_changed) = body.only_if_changed {
        // The first deploy under the option is a full one: what a deploy
        // started before it was turned on is not known to match (CMP-018).
        if only_if_changed {
            active.service_hashes = Set(None);
        }
        active.only_if_changed = Set(only_if_changed);
    }

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::read(&state.db, updated).await?))
}

/// Query parameters for deleting a compose service.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DeleteComposeParams {
    /// Tear down docker volumes with the stack (upstream `deleteVolumes`).
    /// Only a standalone compose can: on a Swarm stack the request is refused
    /// (CMP-032), since `docker stack rm` removes no volume.
    #[serde(default)]
    pub delete_volumes: bool,
    /// Says that `delete_volumes` is meant (CMP-024). The teardown deletes
    /// every named volume of the stack with its data, so a delete that asks
    /// for it without this is refused and removes nothing.
    #[serde(default)]
    pub confirm_delete_volumes: bool,
}

/// The volume decision of a delete request (CMP-024).
///
/// `docker compose down --volumes` deletes every named volume of the stack, so
/// the flag counts only when the request confirms it, and only a standalone
/// compose can do it: `docker stack rm` removes no volume, so a delete that
/// asks for the volumes of a Swarm stack is refused rather than answered with
/// them left (CMP-032, as a fresh-volumes deploy is, D-08).
fn requested_delete_volumes(
    params: &DeleteComposeParams,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<bool, ApiError> {
    if !params.delete_volumes {
        return Ok(false);
    }
    if !params.confirm_delete_volumes {
        return Err(super::field_validation_error(
            "confirm_delete_volumes",
            "delete_volumes removes every named volume of this stack with its data; send \
             confirm_delete_volumes: true to say you mean it"
                .to_owned(),
        ));
    }
    if matches!(compose.compose_type, oxploy_infra::db::entities::enums::ComposeType::Stack) {
        return Err(super::field_validation_error(
            "delete_volumes",
            "deleting volumes is not supported on a Swarm stack: docker stack has no \
             down --volumes; switch the compose to the docker-compose type or leave the \
             flag out"
                .to_owned(),
        ));
    }
    Ok(true)
}

/// Delete a compose service by ID.
///
/// Full cleanup (compose-templates task 3): disconnect the isolated network
/// from the proxy's, `docker compose down` (optionally `--volumes`) or
/// `docker stack rm`, remove the compose code directory, then delete the DB
/// rows — no orphan containers/volumes/networks remain. All of it on the
/// compose's own server (CMP-025).
///
/// `delete_volumes` is true only for a request that confirmed it
/// ([`requested_delete_volumes`]); the refusal comes before the teardown, so
/// an unconfirmed delete, or one that asks for the volumes of a Swarm stack
/// (CMP-032), removes no container, no code directory and no row.
///
/// The row goes only once the compose's server answered for the stack
/// (CMP-033): a server that cannot be reached, or whose daemon did not take
/// the stack down, is a failure naming that server, and the row stays with
/// everything the server holds so that the same request can be made again.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/compose/{id}",
    operation_id = "compose_delete_compose",
    tag = "compose",
    params(("id" = String, Path), DeleteComposeParams),
    responses((status = OK, body = OperationOkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<DeleteComposeParams>,
) -> Result<Json<OperationOkResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let delete_volumes = requested_delete_volumes(&params, &compose)?;
    let stopping = super::application::cancel_deploys(
        &state,
        oxploy_jobs::queue::JobFilter {
            compose_id: Some(compose.compose_id.as_str()),
            kinds: &[oxploy_infra::db::entities::enums::JobKind::ComposeDeploy],
            ..Default::default()
        },
    )
    .await?;
    remove_compose_artifacts(&state, &compose, delete_volumes).await?;

    oxploy_infra::db::services::core::delete_compose(&state.db, &id).await?;
    if stopping && let Err(error) = remove_compose_artifacts(&state, &compose, delete_volumes).await
    {
        tracing::warn!(
            compose_id = %id,
            error = %crate::routers::git_provider::detail_of(&error),
            "a deploy that was still running may have left the stack behind"
        );
    }
    Ok(Json(OperationOkResponse { ok: true }))
}

/// `docker args...` on the daemon `ctx` reaches, in no directory of its own.
///
/// On the Oxploy host the arguments reach the process through `Command::arg`.
/// On another server they are POSIX single-quoted words of one shell command
/// of its executor, as the `docker` commands of a deploy are.
async fn docker_on_server(
    ctx: &oxploy_infra::server::ServerContext,
    args: &[&str],
) -> Result<oxploy_infra::process::ProcessOutput, oxploy_infra::error::InfraError> {
    use oxploy_infra::process::ProcessExecutor as _;

    if ctx.is_local() {
        let output = ctx
            .docker()
            .cli_command()
            .args(args)
            .output()
            .await
            .map_err(oxploy_infra::error::InfraError::Io)?;
        return Ok(oxploy_infra::process::ProcessOutput {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    let quoted = args.iter().map(|arg| super::sh_quote(arg)).collect::<Vec<_>>();
    ctx.executor().exec(&format!("docker {}", quoted.join(" "))).await
}

/// `{data_dir}/compose/{app_name}`, if `app_name` names a directory inside
/// the data dir. It is user-controlled at creation, so the path goes through
/// `OxployPath` and nothing outside `{data_dir}/compose` can be removed.
fn compose_root(data_dir: &str, app_name: &str) -> Option<std::path::PathBuf> {
    match oxploy_domain::path::OxployPath::new(data_dir).and_then(|base| {
        base.resolve(&format!("{}/{}", oxploy_domain::constants::COMPOSE_PATH, app_name))
    }) {
        Ok(path) => Some(path),
        Err(e) => {
            tracing::warn!(app_name = %app_name, error = %e, "compose dir path rejected");
            None
        }
    }
}

/// Tear down a compose's docker artifacts and on-disk code directory
/// (best-effort per step; mirrors upstream `removeCompose`), on the server
/// the compose belongs to (CMP-025).
///
/// Taking the stack down is the one step that is not best-effort: the daemon
/// of the compose's server has to answer for it before anything is removed
/// (CMP-033). A server that cannot be reached, or whose daemon fails to take
/// the stack down, is a failure naming that server, and the code directories
/// stay with the row the caller keeps, so that the request can be made again.
/// A `docker` that exits 0 took the stack down or found nothing of it:
/// either way the server holds none of it, and that is no failure.
///
/// The failure repeats what `docker` printed when it ran and exited badly,
/// as a one-off run does (CMP-019). Why a server could not be reached or
/// its `docker` could not be run stays in the log, as every infrastructure
/// error does.
async fn remove_compose_artifacts(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
    delete_volumes: bool,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::enums::ComposeType;

    let app_name = &compose.app_name;
    let ctx = match state.resolve_server(compose.server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(e) => {
            tracing::error!(
                app_name = %app_name,
                server_id = ?compose.server_id,
                error = %e,
                "failed to reach the server of a compose during delete"
            );
            return Err(
                teardown_failed(state, compose, "the server cannot be reached".to_owned()).await
            );
        }
    };

    // Disconnect the compose network from the managed proxy container
    // (isolated deployments attach it on deploy).
    ctx.docker().disconnect_proxy_containers_from_network(app_name).await;

    let down = if compose.compose_type == ComposeType::Stack {
        docker_on_server(&ctx, &["stack", "rm", app_name]).await
    } else {
        let mut args = vec!["compose", "-p", app_name, "down"];
        if delete_volumes {
            args.push("--volumes");
        }
        docker_on_server(&ctx, &args).await
    };
    let not_down = match down {
        Ok(output) if output.success() => None,
        Ok(output) => {
            Some(format!("docker exited with {}: {}", output.exit_code, output.stderr.trim()))
        }
        Err(e) => {
            tracing::error!(
                app_name = %app_name,
                error = %e,
                "docker could not be run on the server of a compose during delete"
            );
            Some("docker could not be run on it".to_owned())
        }
    };
    if let Some(reason) = not_down {
        ctx.close().await;
        tracing::error!(
            app_name = %app_name,
            reason = %reason,
            "the stack of a compose stayed on its server during delete"
        );
        return Err(teardown_failed(state, compose, reason).await);
    }

    // A deploy prepares the code directory on the Oxploy host and copies it
    // to a remote server, so that server holds a copy to remove as well.
    if !ctx.is_local()
        && let Some(root) = compose_root(&state.config.data_dir, app_name)
        && let Err(e) = ctx.remove_dir_all_if_exists(&root).await
    {
        tracing::warn!(path = %root.display(), error = %e, "failed to remove compose dir on its server");
    }
    ctx.close().await;

    if let Some(root) = compose_root(&state.config.data_dir, app_name) {
        remove_compose_dir(&root).await;
    }
    Ok(())
}

/// The failure a delete answers when the stack of `compose` did not come down
/// on its server (CMP-033): it names the server and says why, and that the
/// compose is kept.
async fn teardown_failed(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
    reason: String,
) -> ApiError {
    ApiError::Upstream(format!(
        "the stack of compose {} was not torn down on {}: {reason}; the compose is kept so that \
         the delete can be made again",
        compose.app_name,
        compose_server_label(&state.db, compose.server_id.as_deref()).await
    ))
}

/// How the server a compose belongs to is named in an answer: by its name, or
/// by its id when it has no row, and `the local server` when it is the one
/// Oxploy itself runs on.
async fn compose_server_label(db: &sea_orm::DatabaseConnection, server_id: Option<&str>) -> String {
    if oxploy_infra::server::is_local_server_id(server_id) {
        return "the local server".to_owned();
    }
    let id = server_id.unwrap_or_default();
    oxploy_infra::db::services::core::find_server_by_id(db, id)
        .await
        .ok()
        .flatten()
        .map_or_else(|| id.to_owned(), |server| server.name)
}

/// Remove the compose directory `root` from the Oxploy host, if it is there.
async fn remove_compose_dir(root: &std::path::Path) {
    if let Err(e) = tokio::fs::remove_dir_all(root).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %root.display(), error = %e, "failed to remove compose dir");
    }
}

/// Request body for deploying a compose service (all fields optional so a
/// bare POST works, upstream parity).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeployComposeRequest {
    /// Tear down volumes before deploying (`freshVolumes`,
    /// compose-templates task 8).
    #[serde(default)]
    pub fresh_volumes: bool,
    /// Says that `fresh_volumes` is meant (CMP-011). The teardown deletes
    /// every named volume of the stack, so a deploy that asks for it without
    /// this is refused and touches nothing.
    #[serde(default)]
    pub confirm_fresh_volumes: bool,
}

/// The fresh-volumes decision of a deploy request (CMP-011).
///
/// `docker compose down --volumes` deletes every named volume of the stack, so
/// the flag counts only when the request confirms it, and only a standalone
/// compose can do it: `docker stack` has no such command, and the option is
/// refused rather than skipped (D-08).
fn requested_fresh_volumes(
    body: &Option<Json<DeployComposeRequest>>,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<bool, ApiError> {
    let Some(Json(request)) = body else {
        return Ok(false);
    };
    if !request.fresh_volumes {
        return Ok(false);
    }
    if !request.confirm_fresh_volumes {
        return Err(super::field_validation_error(
            "confirm_fresh_volumes",
            "fresh_volumes deletes every named volume of this stack (docker compose down \
             --volumes); send confirm_fresh_volumes: true to say you mean it"
                .to_owned(),
        ));
    }
    if matches!(compose.compose_type, oxploy_infra::db::entities::enums::ComposeType::Stack) {
        return Err(super::field_validation_error(
            "fresh_volumes",
            "fresh volumes is not supported on a Swarm stack: docker stack has no \
             down --volumes; switch the compose to the docker-compose type or leave the flag out"
                .to_owned(),
        ));
    }
    Ok(true)
}

/// Enqueue a durable compose deploy job for a created deployment record.
/// Shared by the deploy / redeploy / template / import paths.
///
/// `fresh_volumes` is what [`requested_fresh_volumes`] returned: true only
/// for a request that confirmed it. The job says so twice, and the worker
/// tears volumes down only when both are set.
///
/// The job goes into `tx`, the transaction that is to hold the deployment
/// record and whatever else must exist only with the job, so that a job the
/// queue refuses rolls all of it back (JOB-022). A compose on the local host
/// is refused here while this instance takes remote servers only (SRV-024),
/// which rolls the transaction back too.
pub(crate) async fn enqueue_compose_deploy(
    tx: &sea_orm::DatabaseTransaction,
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
    deployment: &oxploy_infra::db::entities::deployment::Model,
    fresh_volumes: bool,
    actor: oxploy_jobs::queue::Actor,
) -> Result<String, ApiError> {
    super::refuse_local_deploy(
        &state.db,
        compose.server_id.as_deref(),
        &format!("compose {}", compose.name),
    )
    .await?;
    let job = oxploy_jobs::job::ComposeDeployJob {
        deployment_id: deployment.deployment_id.clone(),
        compose_id: compose.compose_id.clone(),
        environment_id: compose.environment_id.clone(),
        app_name: compose.app_name.clone(),
        randomize: compose.randomize,
        suffix: compose.suffix.clone(),
        compose_type: format!("{:?}", compose.compose_type).to_lowercase(),
        isolated_deployment: compose.isolated_deployment,
        isolated_deployments_volume: compose.isolated_deployments_volume,
        server_id: compose.server_id.clone(),
        log_path: deployment.log_path.clone(),
        fresh_volumes,
        fresh_volumes_confirmed: fresh_volumes,
        data_dir: state.config.data_dir.clone(),
    };

    let cascade = oxploy_jobs::dependencies::dependents_of(
        &state.db,
        &oxploy_domain::service_dependency::ServiceRef::new(
            oxploy_domain::service_dependency::ServiceKind::Compose,
            compose.compose_id.clone(),
        ),
    )
    .await
    .map_err(|e| ApiError::Internal(format!("failed to resolve service dependencies: {e}")))?;

    let new_job = oxploy_jobs::queue::NewJob::new(
        oxploy_infra::db::entities::enums::JobKind::ComposeDeploy,
        &job,
        job.server_id.as_deref(),
        actor,
    )
    .map_err(ApiError::from)?
    .with_cascade(&cascade);
    let queued = oxploy_jobs::queue::enqueue_in(tx, new_job).await.map_err(ApiError::from)?;
    Ok(queued.id)
}

/// The IP address that answers for the server a compose deploys on. A remote
/// server has its own; the local host takes the one from the web server
/// settings, and `127.0.0.1` when none is set.
async fn magic_server_ip(state: &AppState, server_id: Option<&str>) -> Result<String, ApiError> {
    if !oxploy_infra::server::is_local_server_id(server_id)
        && let Some(server) = oxploy_infra::db::services::core::find_server_by_id(
            &state.db,
            server_id.unwrap_or_default(),
        )
        .await?
    {
        return Ok(server.ip_address);
    }
    let settings = oxploy_infra::db::entities::web_server_settings::Entity::find()
        .one(&state.db)
        .await?
        .and_then(|settings| settings.server_ip)
        .filter(|ip| !ip.trim().is_empty());
    Ok(settings.unwrap_or_else(|| "127.0.0.1".to_owned()))
}

/// The compose code directory of `compose` on the Oxploy host, where a deploy
/// of a compose that holds its file in Oxploy writes its file mounts. `None`
/// when the name of the compose resolves to no directory inside the data dir.
fn compose_code_dir(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Option<std::path::PathBuf> {
    compose_root(&state.config.data_dir, &compose.app_name).map(|root| root.join("code"))
}

/// The path of the compose file inside its code directory: `composePath`, or
/// `docker-compose.yml` when none is set.
fn compose_file_rel(compose: &oxploy_infra::db::entities::compose::Model) -> String {
    if compose.compose_path.is_empty() {
        "docker-compose.yml".to_owned()
    } else {
        compose.compose_path.clone()
    }
}

/// Whether two paths name the same file of the compose code directory.
fn same_compose_file(left: &str, right: &str) -> bool {
    fn parts(path: &str) -> Vec<std::path::Component<'_>> {
        std::path::Path::new(path.trim_start_matches('/'))
            .components()
            .filter(|part| !matches!(part, std::path::Component::CurDir))
            .collect()
    }
    parts(left) == parts(right)
}

/// What a deploy writes over the compose file `rel` before it reads it
/// (CMP-017): the content of the last file mount of the compose whose path
/// names that file. `None` when no file mount does.
fn file_mount_content(
    mounts: &[oxploy_infra::db::entities::mount::Model],
    rel: &str,
) -> Option<String> {
    use oxploy_infra::db::entities::enums::MountType;
    mounts
        .iter()
        .filter(|mount| matches!(mount.mount_type, MountType::File))
        .filter_map(|mount| {
            let path = mount.file_path.as_deref().filter(|path| !path.is_empty())?;
            let escapes = std::path::Path::new(path)
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir));
            (!escapes).then_some((path, mount.content.as_deref()))
        })
        .rfind(|(path, _)| same_compose_file(path, rel))
        .map(|(_, content)| content.unwrap_or_default().to_owned())
}

/// `main`, with the compose files listed after the compose file merged in the
/// way a deploy merges them (CMP-017): each is what a file mount of that path
/// holds, else the file `dir` holds, which is the clone of a Git-backed
/// compose or the code directory of one that holds its file in Oxploy. Raw
/// mode is given to Docker as written, every file with its own `-f`, so
/// nothing is merged into it.
async fn merged_compose_source(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
    main: String,
    dir: Option<&std::path::Path>,
) -> Result<String, ApiError> {
    let extra = compose.extra_compose_files();
    if extra.is_empty() || compose.raw_mode {
        return Ok(main);
    }
    let mounts = oxploy_infra::db::services::infra::find_mounts_by_service(
        &state.db,
        oxploy_infra::db::entities::enums::ServiceType::Compose,
        &compose.compose_id,
    )
    .await?;
    let mut files = vec![main];
    for rel in &extra {
        if oxploy_jobs::compose_builder::ensure_relative_path(rel).is_err() {
            return Err(ApiError::BadRequest(format!(
                "compose file {rel} rejected: it must be a relative path inside the compose code \
                 directory"
            )));
        }
        let content = match file_mount_content(&mounts, rel) {
            Some(content) => content,
            None => match dir {
                Some(dir) => oxploy_infra::git::contain::read_contained(dir, rel).await.map_err(|e| {
                    super::field_validation_error(
                        "compose_files",
                        format!(
                            "compose file {rel} cannot be read from the compose code directory: \
                             {e}. A repository must hold it, and a compose written in Oxploy needs \
                             it as a file mount"
                        ),
                    )
                })?,
                None => {
                    return Err(super::field_validation_error(
                        "compose_files",
                        format!(
                            "compose file {rel} cannot be read from the compose code directory. A \
                             repository must hold it, and a compose written in Oxploy needs it as \
                             a file mount"
                        ),
                    ));
                }
            },
        };
        files.push(content);
    }
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    oxploy_jobs::compose_builder::merge_compose_files(&files)
        .map_err(|e| super::field_validation_error("compose_files", e.to_string()))
}

/// Clone the repository of a Git-backed compose into a new temporary
/// directory, on its branch and with its enabled patches applied, as its
/// deploy clones it. The caller removes the directory.
async fn clone_compose_repository(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<std::path::PathBuf, ApiError> {
    use oxploy_infra::git::operations as git;

    let spec = super::patch::resolve_compose_clone_spec(
        &state.db,
        state.encryption_key.as_deref(),
        compose,
    )
    .await?;
    let dir = std::env::temp_dir().join(format!("oxploy-compose-read-{}", ulid::Ulid::new()));
    let clone_dir = dir.clone();
    let cloned = tokio::task::spawn_blocking(move || {
        git::clone_repository(&spec.repo_url, &clone_dir, &spec.auth, &spec.options)
    })
    .await;
    let clone: Result<std::path::PathBuf, ApiError> = match cloned {
        Err(e) => Err(ApiError::Internal(format!("the clone task failed: {e}"))),
        Ok(Err(e)) => {
            Err(ApiError::Upstream(format!("the repository of the compose cannot be cloned: {e}")))
        }
        Ok(Ok(_)) => {
            oxploy_infra::git::apply_patches_for_compose(&dir, &state.db, &compose.compose_id)
                .await
                .map_err(ApiError::from)
                .map(|_| dir.clone())
        }
    };
    if clone.is_err() {
        let _ = tokio::fs::remove_dir_all(&dir).await;
    }
    clone
}

/// The file a deploy of `compose` would deploy, as one string (CMP-027).
///
/// A compose that holds its file in Oxploy deploys that file. A Git-backed one
/// deploys a file of its repository: [`clone_compose_repository`] clones it,
/// and the file at `composePath` (`docker-compose.yml` when none is set) is
/// read from the clone. The compose files listed after the compose file are
/// then merged in as the deploy merges them ([`merged_compose_source`]).
///
/// What this reads is a snapshot: the worker of the deploy clones again. A
/// repository that cannot be cloned, or a file that is nowhere to be read, is
/// an error rather than a file guessed at.
pub(crate) async fn deployable_compose(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<String, ApiError> {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;

    if matches!(compose.source_type, SourceTypeCompose::Raw) {
        let dir = compose_code_dir(state, compose);
        return merged_compose_source(state, compose, compose.compose_file.clone(), dir.as_deref())
            .await;
    }
    let rel = compose_file_rel(compose);
    validate_compose_path(&rel)?;
    let clone = clone_compose_repository(state, compose).await?;
    let source = match oxploy_infra::git::contain::read_contained(&clone, &rel).await {
        Ok(source) => merged_compose_source(state, compose, source, Some(clone.as_path())).await,
        Err(e) => Err(super::field_validation_error(
            "compose_path",
            format!("the repository of the compose on its branch holds no compose file {rel}: {e}"),
        )),
    };
    let _ = tokio::fs::remove_dir_all(&clone).await;
    source
}

fn domain_rows(
    domains: &[oxploy_infra::db::entities::domain::Model],
) -> Vec<oxploy_templates::magic_domains::DomainRow<'_>> {
    domains
        .iter()
        .filter(|row| row.enabled)
        .filter_map(|row| {
            Some(oxploy_templates::magic_domains::DomainRow {
                service_name: row.service_name.as_deref()?,
                host: &row.host,
                https: row.https,
                port: row.port.and_then(|port| u16::try_from(port).ok()),
                path: row.path.as_deref(),
                is_primary: row.is_primary,
                key: row.unique_config_key.unwrap_or(i32::MAX),
            })
        })
        .collect()
}

fn without_variable(env: &str, key: &str) -> String {
    env.split_inclusive('\n')
        .filter(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix("export ").unwrap_or(line);
            line.split_once('=').is_none_or(|(name, _)| name.trim() != key)
        })
        .collect()
}

/// Give a compose its magic variables before its deploy is queued (TPL-005,
/// TPL-007).
///
/// A Coolify-style compose names what it needs: `- SERVICE_PASSWORD_DB`,
/// `- SERVICE_URL_APP_3000`, `${SERVICE_USER_POSTGRES}` inside a value. The
/// first deploy that starts gives each name its value, and no later one does:
/// a value that `env` already holds is reused, so a redeploy never rotates a
/// password. A new value goes into `env` as a `KEY=enc:...` line, plain
/// text when no data key is configured, as every encrypted column is. Each
/// host or URL name gets a domain row on the service that declares it.
///
/// The caller's transaction holds every write, and the compose row is locked
/// until it commits, so two deploys that start together cannot each make
/// their own password. Raw mode asks for the file as it was written and gets
/// nothing here.
///
/// `source` is the file a deploy of the compose would deploy
/// ([`deployable_compose`]), which the caller reads before the transaction
/// opens: cloning a repository is no work to do under a row lock.
///
/// A compose whose magic variables could not reach their containers is
/// refused rather than deployed without them: they resolve from the `.env`
/// file.
pub(crate) async fn materialize_magic_variables(
    tx: &sea_orm::DatabaseTransaction,
    state: &AppState,
    compose_id: &str,
    source: &str,
) -> Result<oxploy_infra::db::entities::compose::Model, ApiError> {
    use oxploy_infra::db::entities::{compose, domain, enums::DomainType};
    use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QuerySelect};
    use std::collections::HashMap;

    let Some(mut current) = compose::Entity::find_by_id(compose_id.to_owned())
        .lock(sea_orm::sea_query::LockType::Update)
        .one(tx)
        .await?
    else {
        return Err(ApiError::NotFound(format!("compose {compose_id} not found")));
    };
    if current.raw_mode {
        return Ok(current);
    }
    // A file that does not parse is left to the deploy pipeline, which says why.
    let Ok(scan) = oxploy_templates::magic::scan_compose(source) else {
        return Ok(current);
    };
    if scan.variables.is_empty() {
        return Ok(current);
    }
    if !current.create_env_file {
        return Err(super::field_validation_error(
            "create_env_file",
            format!(
                "this compose names {} magic variable(s), which reach their containers through \
                 the .env file; turn create_env_file on to deploy it",
                scan.variables.len()
            ),
        ));
    }

    let mut existing: HashMap<String, String> = HashMap::new();
    for (key, value) in
        oxploy_domain::env::parse_stored_env(current.env.as_deref().unwrap_or_default())
    {
        existing.insert(key, plain_env_value(state, &value)?);
    }
    let server_ip = magic_server_ip(state, current.server_id.as_deref()).await?;
    let domains = domain::Entity::find()
        .filter(domain::Column::ComposeId.eq(current.compose_id.clone()))
        .all(tx)
        .await?;
    let recorded: std::collections::BTreeMap<String, String> = current
        .magic_values
        .clone()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let mut written = recorded.clone();
    let moved = oxploy_templates::magic_domains::reconcile(
        &scan,
        &domain_rows(&domains),
        &current.app_name,
        &existing,
        &mut written,
    );
    existing.extend(moved.clone());
    let resolution = oxploy_templates::magic::resolve(
        &scan,
        &oxploy_templates::magic::MagicContext {
            app_name: &current.app_name,
            server_ip: &server_ip,
        },
        &existing,
    );
    oxploy_templates::magic_domains::record_generated(&resolution, &mut written);

    let mut env_text = current.env.clone().unwrap_or_default();
    let mut env_changed = false;
    let generated =
        resolution.env.iter().filter(|row| row.generated).map(|row| (&row.key, &row.value));
    for (key, value) in generated.chain(&moved) {
        // Every generated value is sealed (P15.S03), a credential or not: the
        // reads of the blob all open `enc:` lines, and a value with no data
        // key configured is stored as it is.
        let value = crate::crypto::encrypt_value(
            state.encryption_key.as_deref(),
            &oxploy_domain::env::sealable_env_value(value),
        )?;
        env_text = without_variable(&env_text, key);
        if !env_text.is_empty() && !env_text.ends_with('\n') {
            env_text.push('\n');
        }
        env_text.push_str(key);
        env_text.push('=');
        env_text.push_str(&value);
        env_text.push('\n');
        env_changed = true;
    }

    // A row without a key is numbered by its place at deploy time, so the
    // next key clears both the highest key and the number of rows.
    let mut next_key = domains
        .iter()
        .filter_map(|row| row.unique_config_key)
        .max()
        .unwrap_or(0)
        .max(i32::try_from(domains.len()).unwrap_or(i32::MAX))
        .saturating_add(1);
    for magic in &resolution.domains {
        if domains.iter().any(|row| row.host == magic.host && row.path == magic.path) {
            continue;
        }
        if let Some(organization) =
            oxploy_jobs::host_claim::organization_of_environment(tx, &current.environment_id)
                .await?
        {
            refuse_taken_host(tx, &magic.host, &organization).await?;
        }
        domain::ActiveModel {
            domain_id: Set(oxploy_infra::db::services::core::generate_id()),
            host: Set(magic.host.clone()),
            https: Set(false),
            port: Set(magic.port.map(i32::from)),
            service_name: Set(Some(magic.service_name.clone())),
            path: Set(magic.path.clone()),
            domain_type: Set(Some(DomainType::Compose)),
            unique_config_key: Set(Some(next_key)),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
            compose_id: Set(Some(current.compose_id.clone())),
            certificate_type: Set(oxploy_infra::db::entities::enums::CertificateType::None),
            strip_path: Set(false),
            enabled: Set(true),
            forward_auth_enabled: Set(false),
            ..Default::default()
        }
        .insert(tx)
        .await
        .map_err(|e| {
            ApiError::Internal(format!("failed to create a magic variable domain: {e}"))
        })?;
        next_key = next_key.saturating_add(1);
    }

    if env_changed || written != recorded {
        let mut active: compose::ActiveModel = current.clone().into();
        active.env = Set(env_changed.then_some(env_text).or_else(|| current.env.clone()));
        active.magic_values = Set(Some(serde_json::Value::Object(
            written.into_iter().map(|(key, value)| (key, value.into())).collect(),
        )));
        current = oxploy_infra::db::services::core::update_compose(tx, active).await?;
    }
    Ok(current)
}

/// A stored env blob with its sealed values in the clear.
///
/// Lines that hold no sealed value stay as they are.
///
/// A sealed value is the value itself. A blob written before P15.S08 holds the
/// `.env` text of it, and that is read as the value it encodes, so a value
/// never comes back with the quotes that were not written in it (P15.S08). A
/// value with a line break is the one a `KEY=VALUE` line cannot hold as it is,
/// and is written as `.env` text writes it.
pub(crate) fn reveal_env(state: &AppState, env: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(env) = env else {
        return Ok(None);
    };
    let mut revealed = Vec::new();
    for line in env.lines() {
        let Some((key, value)) =
            line.split_once('=').filter(|(_, value)| value.starts_with("enc:"))
        else {
            revealed.push(line.to_owned());
            continue;
        };
        let plain = plain_env_value(state, value)?;
        // Written as `.env` text writes a value, so a value a parser would
        // read differently — quoted, spaced, or over lines — comes back whole.
        revealed.push(oxploy_domain::env::format_env_line(key, &plain, false));
    }
    Ok(Some(revealed.join("\n")))
}

/// A sealed text of an environment blob in the clear (P15.S08).
///
/// It is the value itself, or the value that its quoted text encoded in a blob
/// written before P15.S08. A text that holds no sealed value is returned as it
/// is.
pub(crate) fn plain_env_value(state: &AppState, sealed: &str) -> Result<String, ApiError> {
    let plain = crate::crypto::decrypt_value(state.encryption_key.as_deref(), sealed)?;
    Ok(if sealed.starts_with("enc:") {
        oxploy_domain::env::sealed_env_value(&plain)
    } else {
        plain
    })
}

/// The `env` blob of a compose from its variables (P15.S08, P15.S03): every
/// value sealed, as the blob of an application now is.
///
/// The records hold values in the clear — one read from a sealed stored blob
/// was revealed by `env_var::variables` before it reached here — so sealing
/// them encrypts each value once, never a ciphertext again. What is sealed is
/// the value itself, not the line that encodes it: `reveal_env` and the `.env`
/// file of a deploy then read it back as it was written. With no data key the
/// blob is the `.env` text of the variables, as it was before.
pub(crate) fn sealed_env_text(
    state: &AppState,
    _stored: Option<&str>,
    records: &[oxploy_infra::db::services::env_var::EnvVarRecord],
) -> Result<String, ApiError> {
    let key = state.encryption_key.as_deref().map(Vec::as_slice);
    Ok(oxploy_infra::db::services::env_var::sealed_export_text(key, records)?)
}

/// Start a compose deployment the way the manual deploy route does (JOB-018).
///
/// It creates the deployment record, marks the compose running and enqueues
/// the job, and returns `(deployment_id, job_id)`. A saved task of this kind
/// runs this too.
///
/// `fresh_volumes` is true only for a request that confirmed it
/// ([`requested_fresh_volumes`]); every other caller passes false.
///
/// All three writes are one transaction: a job the queue refuses, as the 429
/// of `deployment_queue_limit` does, leaves no deployment row behind and the
/// compose keeps the status it had (JOB-022).
///
/// A file held in Oxploy that its project's policy refuses, or that no deploy
/// could start, is a `422` before the transaction opens (CMP-021). The file a
/// deploy would deploy is read there too, clone included (CMP-027): a
/// repository that cannot be cloned, or a listed compose file that is nowhere
/// to be read, fails the request and queues nothing.
#[instrument(skip_all, fields(compose_id = %compose.compose_id, app_name = %compose.app_name))]
pub async fn start_compose_deploy(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
    fresh_volumes: bool,
    actor: oxploy_jobs::queue::Actor,
) -> Result<(String, String), ApiError> {
    use sea_orm::TransactionTrait;

    super::refuse_local_deploy(
        &state.db,
        compose.server_id.as_deref(),
        &format!("compose {}", compose.name),
    )
    .await?;
    ensure_deployable(state, compose).await?;

    let source = deployable_compose(state, compose).await?;

    let id = compose.compose_id.clone();
    let tx = state.db.begin().await?;
    let compose = &materialize_magic_variables(&tx, state, &id, &source).await?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &tx,
        format!("compose-deploy-{}", compose.app_name),
        format!("{}/deployments/compose-{id}/log", state.config.data_dir.trim_end_matches('/')),
        None,
        Some(id),
    )
    .await?;

    // Update compose status to running
    use oxploy_infra::db::entities::enums::ApplicationStatus;
    let mut compose_active: oxploy_infra::db::entities::compose::ActiveModel =
        compose.clone().into();
    compose_active.compose_status = Set(ApplicationStatus::Running);
    oxploy_infra::db::services::core::update_compose(&tx, compose_active).await?;

    let job_id =
        enqueue_compose_deploy(&tx, state, compose, &deployment, fresh_volumes, actor).await?;
    tx.commit().await?;
    Ok((deployment.deployment_id, job_id))
}

/// Deploy a compose service (create a deployment record and enqueue the job).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/deploy",
    operation_id = "compose_deploy",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ComposeDeployResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<DeployComposeRequest>>,
) -> Result<(axum::http::StatusCode, Json<ComposeDeployResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let fresh_volumes = requested_fresh_volumes(&body, &compose)?;
    let (deployment_id, job_id) =
        start_compose_deploy(&state, &compose, fresh_volumes, crate::routers::actor_of(&auth))
            .await?;

    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(ComposeDeployResponse { job_id, deployment_id, status: "queued".to_owned() }),
    ))
}

/// `POST /compose-deploy/{refreshToken}` — public CI-triggered compose
/// deploy (compose-templates; mirrors the application deploy-by-token
/// pattern from apps-builds task 7).
///
/// No session: the opaque per-compose refresh token is the bearer
/// credential. Watch paths are honored when the request carries changed
/// files.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose-deploy/{refresh_token}",
    operation_id = "compose_deploy_by_token",
    tag = "compose",
    params(("refresh_token" = String, Path)),
    responses((status = OK, body = DeployByTokenResponse)),
)]
pub async fn deploy_by_token(
    State(state): State<AppState>,
    Path(refresh_token): Path<String>,
    body: Option<Json<serde_json::Value>>,
) -> Result<Json<DeployByTokenResponse>, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, TransactionTrait};

    if refresh_token.is_empty() {
        return Err(ApiError::NotFound("compose not found".to_owned()));
    }

    let compose = match oxploy_infra::db::entities::compose::Entity::find()
        .filter(
            oxploy_infra::db::entities::compose::Column::RefreshToken
                .eq(oxploy_auth::hash_session_token(&refresh_token)),
        )
        .one(&state.db)
        .await?
    {
        Some(compose) => compose,
        // Lazy migration: rows written before tokens were hashed at rest
        // still hold the plaintext token — constant-time compare, then
        // re-hash + persist on match so the row converges to hashed form.
        None => legacy_token_match(&state.db, &refresh_token)
            .await?
            .ok_or_else(|| ApiError::NotFound("compose not found".to_owned()))?,
    };
    // A file held in Oxploy that its project's policy refuses, or that no
    // deploy could start, is refused before a deployment row exists (CMP-021).
    ensure_deployable(&state, &compose).await?;

    // Watch-path filtering: a push that touches no watched path does not
    // deploy; without changed files, deploy.
    if let Some(Json(value)) = &body
        && let Some(files) = value.get("changed_files").and_then(|v| v.as_array())
    {
        let changed: Vec<String> =
            files.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect();
        let watch_json = compose.watch_paths.as_ref().map(|paths| serde_json::json!(paths));
        if !oxploy_domain::watch_paths::should_deploy_json(&watch_json, &changed) {
            tracing::info!(
                compose_id = %compose.compose_id,
                "compose deploy-by-token skipped: no changed file matches watch paths"
            );
            return Ok(Json(DeployByTokenResponse {
                deployed: false,
                reason: Some("no changed file matches the configured watch paths".to_owned()),
                deployment_id: None,
                status: None,
            }));
        }
    }

    let source = deployable_compose(&state, &compose).await?;

    // The deployment record and its job are one transaction: a job the queue
    // refuses leaves no record behind (JOB-022).
    let tx = state.db.begin().await?;
    let compose = &materialize_magic_variables(&tx, &state, &compose.compose_id, &source).await?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &tx,
        format!("compose-deploy-{}", compose.app_name),
        format!(
            "{}/deployments/compose-{}/log",
            state.config.data_dir.trim_end_matches('/'),
            compose.compose_id
        ),
        None,
        Some(compose.compose_id.clone()),
    )
    .await?;

    let deployment_id = deployment.deployment_id.clone();
    let _ = enqueue_compose_deploy(
        &tx,
        &state,
        compose,
        &deployment,
        false,
        oxploy_jobs::queue::Actor::DeployToken(compose.compose_id.clone()),
    )
    .await?;
    tx.commit().await?;

    Ok(Json(DeployByTokenResponse {
        deployed: true,
        reason: None,
        deployment_id: Some(deployment_id),
        status: Some("running".to_owned()),
    }))
}

/// Stop a compose service, on its own server (CMP-025).
///
/// A compose project has its containers stopped through Docker, which keeps
/// them (CMP-010); a Swarm stack has none to keep and is removed with
/// `docker stack rm` through the server's executor, the only stop primitive
/// Swarm offers. The answer says whether the server's daemon did it, and a
/// failure marks the compose `error` and is logged.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/stop",
    operation_id = "compose_stop",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ComposeStopResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn stop(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ComposeStopResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let stopped = stop_stack(&state, &existing).await;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.compose_status =
        Set(if stopped { ApplicationStatus::Idle } else { ApplicationStatus::Error });
    // A stopped stack is gone, so the next deploy starts everything again,
    // whatever a deploy before the stop recorded (CMP-018).
    active.service_hashes = Set(None);
    oxploy_infra::db::services::core::update_compose(&state.db, active).await?;

    Ok(Json(ComposeStopResponse { ok: true, stopped }))
}

/// [`stop`] on the server the compose belongs to: whether its daemon stopped
/// the stack.
///
/// The context is closed whatever becomes of the action. A server that
/// cannot be reached and a daemon that refuses count the same: the stack is
/// left as it is and the reason is logged.
async fn stop_stack(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> bool {
    use oxploy_infra::db::entities::enums::ComposeType;

    let ctx = match state.resolve_server(compose.server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(e) => {
            tracing::error!(
                app_name = %compose.app_name,
                server_id = ?compose.server_id,
                error = %e,
                "failed to reach the server of a compose to stop it"
            );
            return false;
        }
    };
    let result = match compose.compose_type {
        ComposeType::DockerCompose => Box::pin(stop_stack_containers(&ctx, compose)).await,
        ComposeType::Stack => {
            docker_on_server(&ctx, &["stack", "rm", &compose.app_name]).await.and_then(exited_well)
        }
    };
    ctx.close().await;
    match result {
        Ok(()) => true,
        Err(e) => {
            tracing::error!(app_name = %compose.app_name, error = %e, "failed to stop a compose stack on its server");
            false
        }
    }
}

/// `Ok` when the command behind `output` exited 0, else what it printed.
fn exited_well(
    output: oxploy_infra::process::ProcessOutput,
) -> Result<(), oxploy_infra::error::InfraError> {
    if output.success() {
        return Ok(());
    }
    Err(oxploy_infra::error::InfraError::OperationFailed(format!(
        "exited with {}: {}",
        output.exit_code,
        output.stderr.trim()
    )))
}

/// Start a previously stopped compose service, on its own server (CMP-025).
///
/// A compose project has its containers started through Docker: they are
/// revived, not re-created (CMP-010). Nothing else can be started that way.
/// A Swarm stack was removed by its stop, and a project Docker holds no
/// container of was never deployed or was taken down: both get a full deploy,
/// which materializes the compose directory on the server first.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/start",
    operation_id = "compose_start",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ComposeStartResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn start(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ComposeStartResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    use oxploy_infra::db::entities::enums::ComposeType;
    let outcome = if existing.compose_type == ComposeType::Stack {
        StackStart::Gone
    } else {
        start_stack(&state, &existing).await
    };
    if outcome == StackStart::Gone {
        tracing::info!(compose_id = %id, "nothing of the stack on its server to start, falling back to full deploy");
        return deploy(auth, State(state), Path(id), None).await.map(|(_status, Json(body))| {
            Json(ComposeStartResponse {
                ok: None,
                started: None,
                job_id: Some(body.job_id),
                deployment_id: Some(body.deployment_id),
                status: Some(body.status),
            })
        });
    }

    let start_success = outcome == StackStart::Started;
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.compose_status =
        Set(if start_success { ApplicationStatus::Done } else { ApplicationStatus::Error });
    oxploy_infra::db::services::core::update_compose(&state.db, active).await?;

    Ok(Json(ComposeStartResponse {
        ok: Some(true),
        started: Some(start_success),
        job_id: None,
        deployment_id: None,
        status: None,
    }))
}

/// What [`start`] found on the compose's server.
#[derive(Debug, PartialEq, Eq)]
enum StackStart {
    /// The stack's containers were started.
    Started,
    /// The server holds no container of the stack to start.
    Gone,
    /// The server or its daemon did not start them; the reason is logged.
    Failed,
}

/// [`start`] on the server a compose project belongs to, for a compose
/// project; the context is closed whatever becomes of the action.
async fn start_stack(
    state: &AppState,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> StackStart {
    let ctx = match state.resolve_server(compose.server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(e) => {
            tracing::error!(
                app_name = %compose.app_name,
                server_id = ?compose.server_id,
                error = %e,
                "failed to reach the server of a compose to start it"
            );
            return StackStart::Failed;
        }
    };
    let result = start_stack_containers(&ctx, compose).await;
    ctx.close().await;
    match result {
        Ok(true) => StackStart::Started,
        Ok(false) => StackStart::Gone,
        Err(e) => {
            tracing::error!(app_name = %compose.app_name, error = %e, "failed to start a compose stack on its server");
            StackStart::Failed
        }
    }
}

/// Every container of the compose project `compose` on the daemon `ctx`
/// reaches, stopped ones included, in the order Docker lists them. A compose
/// one-off (`docker compose run`) is not part of the stack and is left out.
async fn stack_containers(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<Vec<String>, oxploy_infra::error::InfraError> {
    let project = format!("com.docker.compose.project={}", compose.app_name);
    Ok(ctx
        .docker()
        .list_containers_by_label(&project)
        .await?
        .iter()
        .filter(|container| {
            container
                .labels
                .as_ref()
                .is_none_or(|labels| labels.get(COMPOSE_ONEOFF_LABEL).is_none_or(|v| v != "True"))
        })
        .filter_map(|container| container.id.clone())
        .collect())
}

/// Stop every container of the compose project `compose` through Docker.
///
/// They are stopped in the order Docker lists them, newest first. Compose
/// creates a service's dependencies before it, so that takes a dependent
/// down before what it depends on, as `docker compose stop` does. A stack
/// Docker holds no container of is stopped already.
async fn stop_stack_containers(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<(), oxploy_infra::error::InfraError> {
    for cid in stack_containers(ctx, compose).await? {
        ctx.docker().stop_container(&cid, Some(SERVICE_STOP_TIMEOUT_SECS)).await.map_err(|e| {
            oxploy_infra::error::InfraError::OperationFailed(format!(
                "failed to stop container {cid} of compose {}: {e}",
                compose.app_name
            ))
        })?;
    }
    Ok(())
}

/// Start every container of the compose project `compose` through Docker.
///
/// They are started oldest first, the reverse of the order Docker lists them
/// in, so a dependency comes up before what depends on it, as `docker
/// compose start` does. `Ok(false)` when the stack has no container there.
async fn start_stack_containers(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<bool, oxploy_infra::error::InfraError> {
    let containers = stack_containers(ctx, compose).await?;
    if containers.is_empty() {
        return Ok(false);
    }
    for cid in containers.into_iter().rev() {
        ctx.docker().start_container_by_name(&cid).await.map_err(|e| {
            oxploy_infra::error::InfraError::OperationFailed(format!(
                "failed to start container {cid} of compose {}: {e}",
                compose.app_name
            ))
        })?;
    }
    Ok(true)
}

/// A pause or an unpause of a compose stack: the same request in two
/// directions (RUN-036).
#[derive(Debug, Clone, Copy)]
enum PauseAction {
    /// Freeze the containers where they are.
    Pause,
    /// Let the paused containers go on.
    Unpause,
}

impl PauseAction {
    /// The status the stack is left with, and the word for the containers the
    /// request acts on.
    const fn parts(self) -> (ApplicationStatus, &'static str) {
        match self {
            Self::Pause => (ApplicationStatus::Paused, "pause"),
            Self::Unpause => (ApplicationStatus::Done, "unpause"),
        }
    }
}

/// Pause a compose stack: freeze its containers where they are (RUN-036).
///
/// Only the standalone runtime can. A Swarm server answers `422`, and so does
/// a Swarm stack on any server, because a Swarm service has no paused state.
/// Nothing running and nothing paused is a `404`; a stack paused already is
/// left as it is.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/pause",
    operation_id = "compose_pause",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = OperationOkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn pause(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OperationOkResponse>, ApiError> {
    set_paused(auth, State(state), Path(id), PauseAction::Pause).await
}

/// Unpause a compose stack: let its paused containers go on (RUN-036).
///
/// A Swarm server and a Swarm stack answer `422`, as they do to a pause.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/unpause",
    operation_id = "compose_unpause",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = OperationOkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unpause(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OperationOkResponse>, ApiError> {
    set_paused(auth, State(state), Path(id), PauseAction::Unpause).await
}

/// What [`pause`] and [`unpause`] do: `action` on the stack's containers on
/// its server, then the status that goes with it.
async fn set_paused(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    action: PauseAction,
) -> Result<Json<OperationOkResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    let is_stack =
        matches!(existing.compose_type, oxploy_infra::db::entities::enums::ComposeType::Stack);

    let ctx =
        oxploy_infra::server::ServerContext::resolve(&state.db, existing.server_id.as_deref())
            .await?;
    let result = match (ctx.runtime_target(), is_stack) {
        (oxploy_domain::RuntimeTarget::Standalone, false) => {
            switch_containers(&ctx, action, &existing.app_name).await
        }
        _ => Err(super::pause_not_on_swarm(action.parts().1)),
    };
    ctx.close().await;
    result?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.compose_status = Set(action.parts().0);
    oxploy_infra::db::services::core::update_compose(&state.db, active).await?;

    Ok(Json(OperationOkResponse { ok: true }))
}

/// `action` on the containers of the compose project `app_name` on the
/// standalone server `ctx` reaches. A one-off container (`docker compose
/// run`) is not part of the stack and is left alone.
async fn switch_containers(
    ctx: &oxploy_infra::server::ServerContext,
    action: PauseAction,
    app_name: &str,
) -> Result<(), ApiError> {
    let containers = ctx
        .docker()
        .list_containers_by_label(&format!("com.docker.compose.project={app_name}"))
        .await?;
    let ids = containers
        .into_iter()
        .filter(|c| {
            !c.labels.as_ref().is_some_and(|labels| {
                labels.get("com.docker.compose.oneoff").is_some_and(|v| v == "True")
            })
        })
        .filter_map(|c| c.id)
        .collect::<Vec<_>>();
    let (running, paused) = ctx.docker().running_and_paused(&ids).await?;
    if running.is_empty() && paused.is_empty() {
        return Err(ApiError::NotFound(format!(
            "no container of compose {app_name} is running — deploy or start it first"
        )));
    }
    let verb = action.parts().1;
    let ids = match action {
        PauseAction::Pause => running,
        PauseAction::Unpause => paused,
    };
    for cid in &ids {
        let result = match action {
            PauseAction::Pause => ctx.docker().pause_container(cid).await,
            PauseAction::Unpause => ctx.docker().unpause_container(cid).await,
        };
        result.map_err(|e| ApiError::Upstream(format!("failed to {verb} container {cid}: {e}")))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// One service of a stack (CMP-014, CMP-015)
// ---------------------------------------------------------------------------

/// Label that marks a container `docker compose run` started. Such a
/// container is not part of the stack, and is left alone.
const COMPOSE_ONEOFF_LABEL: &str = "com.docker.compose.oneoff";

/// Label on a Swarm service that was scaled to zero to stop it, holding the
/// replica count `start` brings it back with.
const REPLICAS_BEFORE_STOP_LABEL: &str = "com.oxploy.replicas-before-stop";

/// Seconds Docker gives a container to exit before it is killed, as the
/// application lifecycle gives it.
const SERVICE_STOP_TIMEOUT_SECS: i64 = 10;

/// What the per-service routes do to one service of a stack (CMP-014).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceAction {
    /// Start the service's containers, or scale its Swarm service back.
    Start,
    /// Stop the service's containers, or scale its Swarm service to zero.
    Stop,
    /// Restart the service's containers, or roll its Swarm service.
    Restart,
}

impl ServiceAction {
    /// The word for the route, for the answer and for a failure.
    const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }
}

/// What a per-service action on a compose answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposeServiceActionResponse {
    pub ok: bool,
    pub service: String,
    pub action: String,
}

/// A compose service name as Docker knows it: the key of a service in the
/// deployed compose file. Answer 422 for anything else.
pub(crate) fn validate_service_name(service: &str) -> Result<(), ApiError> {
    let valid = !service.is_empty()
        && service.len() <= 128
        && !service.starts_with('-')
        && service.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(super::field_validation_error(
            "service",
            format!(
                "service {service:?} is not a compose service name: use letters, digits, '-', '_' \
                 and '.', and do not start with '-'"
            ),
        ))
    }
}

/// Whether `container` is one of the service `service` of the compose
/// project `compose`: it carries both of their labels, and a compose one-off
/// (`docker compose run`) does not count.
fn is_service_container(
    container: &bollard::models::ContainerSummary,
    compose: &oxploy_infra::db::entities::compose::Model,
    service: &str,
) -> bool {
    let Some(labels) = container.labels.as_ref() else {
        return false;
    };
    let carries = |key: &str, value: &str| labels.get(key).is_some_and(|found| found == value);
    !carries(COMPOSE_ONEOFF_LABEL, "True")
        && carries("com.docker.compose.project", &compose.app_name)
        && carries("com.docker.compose.service", service)
}

/// The Swarm service of the stack `compose` that runs its service `service`:
/// a stack names them `<stack>_<service>`.
fn stack_service_name(
    compose: &oxploy_infra::db::entities::compose::Model,
    service: &str,
) -> String {
    format!("{}_{}", compose.app_name, service)
}

/// Every container of the service `service` of a compose project on the
/// daemon `ctx` reaches, stopped ones included.
async fn service_containers(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
    service: &str,
) -> Result<Vec<String>, ApiError> {
    let project = format!("com.docker.compose.project={}", compose.app_name);
    Ok(ctx
        .docker()
        .list_containers_by_label(&project)
        .await?
        .iter()
        .filter(|container| is_service_container(container, compose, service))
        .filter_map(|container| container.id.clone())
        .collect())
}

/// The service names of `compose` as Docker holds them on the daemon `ctx`
/// reaches: one per container label for a compose project, one per Swarm
/// service of a stack.
async fn known_services(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<Vec<String>, ApiError> {
    use oxploy_infra::db::entities::enums::ComposeType;
    let mut names: Vec<String> = match compose.compose_type {
        ComposeType::DockerCompose => ctx
            .docker()
            .list_containers_by_label(&format!("com.docker.compose.project={}", compose.app_name))
            .await?
            .iter()
            .filter(|container| {
                container.labels.as_ref().is_none_or(|labels| {
                    labels.get(COMPOSE_ONEOFF_LABEL).is_none_or(|v| v != "True")
                })
            })
            .filter_map(|container| {
                container.labels.as_ref()?.get("com.docker.compose.service").cloned()
            })
            .collect(),
        ComposeType::Stack => {
            let mut filters = std::collections::HashMap::new();
            filters.insert(
                "label".to_owned(),
                vec![format!("com.docker.stack.namespace={}", compose.app_name)],
            );
            let prefix = format!("{}_", compose.app_name);
            ctx.docker()
                .list_services(Some(filters))
                .await?
                .iter()
                .filter_map(|service| service.spec.as_ref()?.name.as_deref())
                .filter_map(|name| name.strip_prefix(prefix.as_str()))
                .map(str::to_owned)
                .collect()
        }
    };
    names.sort();
    names.dedup();
    Ok(names)
}

/// The `404` for a service that Docker holds nothing of on the compose's
/// daemon: it names the services the compose does have, as Docker names them,
/// so a service name that a randomization suffixed is seen as such.
async fn unknown_service(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
    service: &str,
) -> ApiError {
    let known = match known_services(ctx, compose).await {
        Ok(known) => known,
        Err(e) => {
            tracing::warn!(error = ?e, "failed to list the services of a compose");
            Vec::new()
        }
    };
    let hint = if known.is_empty() {
        "Docker holds no service of it yet, so deploy it first".to_owned()
    } else {
        format!("its services are {}", known.join(", "))
    };
    ApiError::NotFound(format!(
        "service {service} is not part of compose {}: {hint}",
        compose.app_name
    ))
}

/// [`ServiceAction`] on a compose project: on the containers of the service
/// and on nothing else, so its dependencies are left as they are.
async fn compose_service_action(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
    service: &str,
    action: ServiceAction,
) -> Result<(), ApiError> {
    let ids = service_containers(ctx, compose, service).await?;
    if ids.is_empty() {
        return Err(unknown_service(ctx, compose, service).await);
    }
    for cid in &ids {
        let docker = ctx.docker();
        let result = match action {
            ServiceAction::Start => docker.start_container_by_name(cid).await,
            ServiceAction::Stop => {
                docker.stop_container(cid, Some(SERVICE_STOP_TIMEOUT_SECS)).await
            }
            ServiceAction::Restart => {
                docker.restart_container(cid, Some(SERVICE_STOP_TIMEOUT_SECS)).await
            }
        };
        result.map_err(|e| {
            ApiError::Upstream(format!(
                "failed to {} container {cid} of service {service}: {e}",
                action.name()
            ))
        })?;
    }
    Ok(())
}

/// How many tasks the spec of a Swarm service asks for, when it asks by
/// count. A service in Swarm's global or job mode has none, and can be
/// neither stopped nor started by scaling it.
fn service_replicas(spec: &bollard::models::ServiceSpec) -> Option<i64> {
    spec.mode.as_ref()?.replicated.as_ref()?.replicas.or(Some(1))
}

/// Set the replica count of a Swarm service spec.
fn set_service_replicas(spec: &mut bollard::models::ServiceSpec, replicas: i64) {
    spec.mode = Some(bollard::service::ServiceSpecMode {
        replicated: Some(bollard::service::ServiceSpecModeReplicated { replicas: Some(replicas) }),
        ..Default::default()
    });
}

/// [`ServiceAction`] on one service of a Swarm stack.
///
/// A Swarm service has no container to stop or start, only a replica count:
/// `stop` scales it to zero and keeps the count it had in a label, and
/// `start` scales it back to that count. `restart` is a forced update, which
/// rolls only this service's tasks; a service scaled to zero is started
/// instead, as a restart of a stopped container starts it.
///
/// The tasks a `start` and a `restart` start pull the image with the
/// registry credentials `pull` gives for the service (DCK-022); a `stop`
/// scales to zero and carries none.
async fn stack_service_action(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
    service: &str,
    action: ServiceAction,
    pull: &PullCredentials,
) -> Result<(), ApiError> {
    use bollard::models::TaskSpec;
    use oxploy_infra::error::InfraError;

    let service_name = stack_service_name(compose, service);
    let docker = ctx.docker();
    let current = match docker.inspect_service(&service_name).await {
        Ok(current) => current,
        Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })) => return Err(unknown_service(ctx, compose, service).await),
        Err(e) => return Err(e.into()),
    };
    let Some(spec) = current.spec.as_ref() else {
        return Err(ApiError::Upstream(format!("service {service_name} has no spec")));
    };
    let replicas = service_replicas(spec);
    let auth = pull.of_service(&current);

    if action == ServiceAction::Restart && replicas != Some(0) {
        return docker
            .update_service_from(&service_name, &current, auth, |spec| {
                let task = spec.task_template.get_or_insert_with(TaskSpec::default);
                task.force_update = Some(task.force_update.unwrap_or(0).saturating_add(1));
            })
            .await
            .map_err(ApiError::from);
    }

    let Some(replicas) = replicas else {
        return Err(super::field_validation_error(
            "service",
            format!(
                "service {service} of stack {} runs in Swarm's global or job mode, which has no \
                 replica count to scale: it cannot be stopped or started on its own",
                compose.app_name
            ),
        ));
    };

    match action {
        ServiceAction::Stop if replicas == 0 => Ok(()),
        ServiceAction::Stop => docker
            .update_service_from(&service_name, &current, None, move |spec| {
                let labels = spec.labels.get_or_insert_with(std::collections::HashMap::new);
                labels.insert(REPLICAS_BEFORE_STOP_LABEL.to_owned(), replicas.to_string());
                set_service_replicas(spec, 0);
            })
            .await
            .map_err(ApiError::from),
        ServiceAction::Start | ServiceAction::Restart => {
            if replicas > 0 {
                return Ok(());
            }
            let restore = spec
                .labels
                .as_ref()
                .and_then(|labels| labels.get(REPLICAS_BEFORE_STOP_LABEL))
                .and_then(|count| count.parse::<i64>().ok())
                .unwrap_or(1)
                .max(1);
            docker
                .update_service_from(&service_name, &current, auth, move |spec| {
                    if let Some(labels) = spec.labels.as_mut() {
                        labels.remove(REPLICAS_BEFORE_STOP_LABEL);
                    }
                    set_service_replicas(spec, restore);
                })
                .await
                .map_err(ApiError::from)
        }
    }
}

/// [`ServiceAction`] on one service of a compose stack (CMP-014).
///
/// `service` names the service as Docker knows it: the key in the deployed
/// compose file, which a randomized compose deploys with its suffix. A
/// compose project acts on that service's containers alone; a Swarm stack on
/// its Swarm service alone. The stack's own status is left as it is, since
/// its other services are not asked. A service Docker holds nothing of is a
/// `404` that names the services the stack does have.
async fn service_action(
    state: &AppState,
    id: &str,
    service: &str,
    action: ServiceAction,
) -> Result<ComposeServiceActionResponse, ApiError> {
    use oxploy_infra::db::entities::enums::ComposeType;
    validate_service_name(service)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let ctx = state.resolve_server(compose.server_id.as_deref()).await?;
    // The two mode-specific actions are boxed, as the application lifecycle
    // boxes its per-server actions: inlined, each route's future is 17 KB,
    // over the size `clippy::large_futures` allows. A stack service that
    // starts or restarts pulls its image with the registries attached to the
    // server (DCK-022); a stop scales to zero.
    let result = match compose.compose_type {
        ComposeType::DockerCompose => {
            Box::pin(compose_service_action(&ctx, &compose, service, action)).await
        }
        ComposeType::Stack => {
            let pull = if matches!(action, ServiceAction::Start | ServiceAction::Restart) {
                PullCredentials::of_server(state, ctx.server_id()).await
            } else {
                Ok(PullCredentials::default())
            };
            match pull {
                Ok(pull) => {
                    Box::pin(stack_service_action(&ctx, &compose, service, action, &pull)).await
                }
                Err(e) => Err(e),
            }
        }
    };
    ctx.close().await;
    result?;
    Ok(ComposeServiceActionResponse {
        ok: true,
        service: service.to_owned(),
        action: action.name().to_owned(),
    })
}

/// Start one service of a compose stack (CMP-014).
#[instrument(skip_all, fields(compose_id = %id, service = %service))]
#[utoipa::path(
    post,
    path = "/compose/{id}/services/{service}/start",
    operation_id = "compose_start_service",
    tag = "compose",
    params(("id" = String, Path), ("service" = String, Path)),
    responses((status = OK, body = ComposeServiceActionResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn start_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, service)): Path<(String, String)>,
) -> Result<Json<ComposeServiceActionResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    Ok(Json(service_action(&state, &id, &service, ServiceAction::Start).await?))
}

/// Stop one service of a compose stack (CMP-014).
#[instrument(skip_all, fields(compose_id = %id, service = %service))]
#[utoipa::path(
    post,
    path = "/compose/{id}/services/{service}/stop",
    operation_id = "compose_stop_service",
    tag = "compose",
    params(("id" = String, Path), ("service" = String, Path)),
    responses((status = OK, body = ComposeServiceActionResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn stop_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, service)): Path<(String, String)>,
) -> Result<Json<ComposeServiceActionResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    Ok(Json(service_action(&state, &id, &service, ServiceAction::Stop).await?))
}

/// Restart one service of a compose stack (CMP-014).
#[instrument(skip_all, fields(compose_id = %id, service = %service))]
#[utoipa::path(
    post,
    path = "/compose/{id}/services/{service}/restart",
    operation_id = "compose_restart_service",
    tag = "compose",
    params(("id" = String, Path), ("service" = String, Path)),
    responses((status = OK, body = ComposeServiceActionResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn restart_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, service)): Path<(String, String)>,
) -> Result<Json<ComposeServiceActionResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    Ok(Json(service_action(&state, &id, &service, ServiceAction::Restart).await?))
}

// ---------------------------------------------------------------------------
// One-off run of one service (CMP-019)
// ---------------------------------------------------------------------------

/// The most words a one-off command has.
const MAX_RUN_COMMAND_WORDS: usize = 64;

/// The longest word a one-off command has.
const MAX_RUN_COMMAND_WORD: usize = 4096;

/// The most characters of a one-off command's output that an error repeats.
const RUN_ERROR_OUTPUT_LIMIT: usize = 2000;

/// What a one-off run of a service printed.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RunServiceResponse {
    pub ok: bool,
    pub service: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// What a one-off run of a service is asked to run (CMP-019).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RunServiceRequest {
    /// The command, as the separate words Docker passes to the service's
    /// entrypoint. To let a shell parse a line, name the shell:
    /// `["sh", "-c", "..."]`.
    pub command: Vec<String>,
}

/// A one-off command as Docker takes it: at least one word, and none empty,
/// oversized or holding a NUL byte.
fn validate_run_command(command: &[String]) -> Result<(), ApiError> {
    let invalid = |reason: String| super::field_validation_error("command", reason);
    if command.is_empty() {
        return Err(invalid(
            "a one-off run needs a command: the words Docker passes to the service's entrypoint"
                .to_owned(),
        ));
    }
    if command.len() > MAX_RUN_COMMAND_WORDS {
        return Err(invalid(format!(
            "a one-off command has at most {MAX_RUN_COMMAND_WORDS} words, not {}",
            command.len()
        )));
    }
    if let Some(word) = command
        .iter()
        .find(|word| word.is_empty() || word.len() > MAX_RUN_COMMAND_WORD || word.contains('\0'))
    {
        return Err(invalid(format!(
            "the word {word:?} of the command is empty, holds a NUL byte, or is longer than \
             {MAX_RUN_COMMAND_WORD} characters"
        )));
    }
    Ok(())
}

/// The one compose file a deploy of `compose` wrote, relative to its code
/// directory (CMP-035).
///
/// A `raw` compose's deploy stores its file as `docker-compose.yml`, whatever
/// `composePath` says. A Git-backed one is cloned into the code directory, and
/// its file is at `composePath`, `docker-compose.yml` when none is set.
fn deployed_compose_file(compose: &oxploy_infra::db::entities::compose::Model) -> String {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;
    if matches!(compose.source_type, SourceTypeCompose::Raw) || compose.compose_path.is_empty() {
        "docker-compose.yml".to_owned()
    } else {
        compose.compose_path.clone()
    }
}

/// The compose files a stack was deployed from, and the `.env` file they are
/// read with (CMP-017).
///
/// The paths are relative to the compose code directory: the one file a deploy
/// wrote ([`deployed_compose_file`]), or in raw mode every listed file, each as
/// it was given.
fn deployed_compose_files(
    compose: &oxploy_infra::db::entities::compose::Model,
) -> Result<(Vec<String>, Option<String>), ApiError> {
    let mut files = vec![deployed_compose_file(compose)];
    if compose.raw_mode {
        files.extend(compose.extra_compose_files());
    }
    for file in &files {
        if oxploy_jobs::compose_builder::ensure_relative_path(file).is_err() {
            return Err(ApiError::BadRequest(format!(
                "compose file {file} rejected: it must be a relative path inside the compose code \
                 directory"
            )));
        }
    }
    let env_file = compose.create_env_file.then(|| ".env".to_owned());
    Ok((files, env_file))
}

/// The end of what a one-off command printed, cut to a character boundary.
fn command_tail(output: &oxploy_infra::process::ProcessOutput) -> String {
    let text = format!("{}{}", output.stdout, output.stderr);
    if text.len() <= RUN_ERROR_OUTPUT_LIMIT {
        return text;
    }
    let mut start = text.len() - RUN_ERROR_OUTPUT_LIMIT;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_owned()
}

/// [`run_service`] on the daemon `ctx` reaches: the files must be on that
/// server, and the command's words go to Docker as they are.
async fn run_in_service(
    ctx: &oxploy_infra::server::ServerContext,
    compose: &oxploy_infra::db::entities::compose::Model,
    compose_dir: &std::path::Path,
    files: &[String],
    env_file: Option<&str>,
    service: &str,
    command: &[String],
) -> Result<RunServiceResponse, ApiError> {
    use oxploy_infra::server::context::FileApi;

    for file in files {
        if !ctx.files().exists(&compose_dir.join(file)).await? {
            return Err(ApiError::NotFound(format!(
                "compose {} has no file {file} on its server: deploy it first",
                compose.app_name
            )));
        }
    }
    let args = oxploy_jobs::compose_builder::oneoff_run_args(
        &compose.app_name,
        files,
        env_file,
        service,
        command,
    );
    let output = oxploy_jobs::deploy::run_docker_capture(ctx, &args, compose_dir)
        .await
        .map_err(|e| ApiError::Upstream(format!("docker compose run could not run: {e}")))?;
    if output.success() {
        return Ok(RunServiceResponse {
            ok: true,
            service: service.to_owned(),
            exit_code: 0,
            stdout: output.stdout,
            stderr: output.stderr,
        });
    }
    Err(ApiError::Upstream(format!(
        "the command exited with {} in service {service} of compose {}: {}",
        output.exit_code,
        compose.app_name,
        command_tail(&output)
    )))
}

/// Run a command once in a service of a compose stack (CMP-019).
///
/// `docker compose run --rm` of the service, in the compose's code directory
/// on its own server and with the files the stack was deployed from: a new
/// container with the service's image, environment, volumes and networks,
/// removed when the command ends. The service need not be running. The
/// command's words reach Docker as arguments, and Oxploy puts no shell of its
/// own in between. A command that exits non-zero is a failure, and the answer
/// repeats what it printed.
///
/// Only a compose project can: a Swarm stack has no one-off container and
/// answers `422`. A stack that was never deployed has no files to run from,
/// and is a `404`.
#[instrument(skip_all, fields(compose_id = %id, service = %service))]
#[utoipa::path(
    post,
    path = "/compose/{id}/services/{service}/run",
    operation_id = "compose_run_service",
    tag = "compose",
    params(("id" = String, Path), ("service" = String, Path)),
    request_body = RunServiceRequest,
    responses((status = OK, body = RunServiceResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, service)): Path<(String, String)>,
    Json(body): Json<RunServiceRequest>,
) -> Result<Json<RunServiceResponse>, ApiError> {
    use oxploy_infra::db::entities::enums::ComposeType;
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    validate_service_name(&service)?;
    validate_run_command(&body.command)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    if compose.compose_type == ComposeType::Stack {
        return Err(super::field_validation_error(
            "compose_type",
            "a one-off run is docker compose run, which a Swarm stack has nothing of; its \
             services have no container to run beside"
                .to_owned(),
        ));
    }
    let (files, env_file) = deployed_compose_files(&compose)?;
    let compose_dir = std::path::PathBuf::from(&state.config.data_dir)
        .join(oxploy_domain::constants::COMPOSE_PATH)
        .join(&compose.app_name)
        .join("code");

    let ctx = state.resolve_server(compose.server_id.as_deref()).await?;
    let outcome = run_in_service(
        &ctx,
        &compose,
        &compose_dir,
        &files,
        env_file.as_deref(),
        &service,
        &body.command,
    )
    .await;
    ctx.close().await;
    outcome.map(Json)
}

// ---------------------------------------------------------------------------
// An edit of a Git-backed compose, committed (CMP-020)
// ---------------------------------------------------------------------------

/// An edit of one file of a Git-backed compose, to be committed (CMP-020).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CommitComposeRequest {
    /// The file in the repository, relative to its root. The compose file
    /// itself when left out.
    pub path: Option<String>,
    /// The file's whole content after the edit.
    pub content: String,
    /// The commit message. One that names the file is written when left out.
    pub message: Option<String>,
}

/// What a committed edit came to.
struct CommittedEdit {
    /// The full SHA of the new commit.
    commit: String,
    /// The branch it was pushed to.
    branch: String,
}

/// Clone the repository, write the file, commit it and push, all inside
/// `work_dir`, which the caller removes.
fn commit_edit_and_push(
    spec: super::patch::PatchCloneSpec,
    path: &str,
    content: &str,
    message: &str,
    work_dir: &std::path::Path,
) -> Result<CommittedEdit, ApiError> {
    use oxploy_infra::git::operations as git;

    git::clone_repository(&spec.repo_url, work_dir, &spec.auth, &spec.options).map_err(|e| {
        ApiError::Upstream(format!("the repository of the compose cannot be cloned: {e}"))
    })?;
    let file = oxploy_infra::git::contain::contain_in_clone(work_dir, work_dir, path)
        .map_err(|_| ApiError::BadRequest(format!("{path} leads out of the repository")))?;
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&file, content));
    if let Err(e) = written {
        return Err(ApiError::Internal(format!("the edited file cannot be written: {e}")));
    }
    let repo = git::open_repo(work_dir)?;
    let commit = git::commit(&repo, message)
        .map_err(|e| ApiError::Upstream(format!("the edit cannot be committed: {e}")))?;
    let branch = git::current_branch_name(&repo)?;
    git::push(&repo, &spec.auth).map_err(|e| {
        ApiError::Upstream(format!(
            "the commit could not be pushed to branch {branch}; the account needs write access \
             to the repository: {e}"
        ))
    })?;
    Ok(CommittedEdit { commit, branch })
}

/// Save an edit of a file of a Git-backed compose as a commit (CMP-020).
///
/// The repository is cloned on the compose's branch, the file is written, and
/// the commit is pushed to the same branch with the compose's credentials: the
/// token of its GitLab, Gitea or Bitbucket provider, the installation token of
/// its GitHub App, or the SSH key of a plain Git URL. A repository that
/// refuses the push is a failure, and nothing is committed. The next deploy
/// clones the commit.
///
/// A compose that holds its file in Oxploy (`raw` source) has no repository
/// to commit to, and answers `422`.
#[instrument(skip_all, fields(compose_id = %id))]
#[utoipa::path(
    post,
    path = "/compose/{id}/commit",
    operation_id = "compose_commit",
    tag = "compose",
    params(("id" = String, Path)),
    request_body = CommitComposeRequest,
    responses((status = OK, body = ComposeCommitResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn commit(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CommitComposeRequest>,
) -> Result<Json<ComposeCommitResponse>, ApiError> {
    use oxploy_infra::db::entities::enums::SourceTypeCompose;

    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    if matches!(compose.source_type, SourceTypeCompose::Raw) {
        return Err(super::field_validation_error(
            "compose_source_type",
            format!(
                "compose {} holds its file in Oxploy, so there is no repository to commit to; \
                 save it with compose_content instead",
                compose.app_name
            ),
        ));
    }
    let path = body.path.unwrap_or_else(|| {
        if compose.compose_path.is_empty() {
            "docker-compose.yml".to_owned()
        } else {
            compose.compose_path.clone()
        }
    });
    validate_compose_path(&path)?;
    let message = body
        .message
        .map(|message| message.trim().to_owned())
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| format!("oxploy: update {path}"));

    let mut spec = super::patch::resolve_compose_clone_spec(
        &state.db,
        state.encryption_key.as_deref(),
        &compose,
    )
    .await?;
    // The whole history, so that the push carries every parent the new
    // commit names.
    spec.options.shallow = false;

    let work_dir =
        std::env::temp_dir().join(format!("oxploy-compose-commit-{}", ulid::Ulid::new()));
    let (task_path, task_message, task_work_dir) =
        (path.clone(), message.clone(), work_dir.clone());
    let task = tokio::task::spawn_blocking(move || {
        commit_edit_and_push(spec, &task_path, &body.content, &task_message, &task_work_dir)
    });
    let result = match task.await {
        Ok(result) => result,
        Err(e) => Err(ApiError::Internal(format!("the commit task failed: {e}"))),
    };
    let _ = tokio::fs::remove_dir_all(&work_dir).await;
    let committed = result?;

    tracing::info!(
        compose_id = %compose.compose_id,
        commit = %committed.commit,
        branch = %committed.branch,
        path = %path,
        "an edit of a compose file was committed and pushed"
    );
    Ok(Json(ComposeCommitResponse {
        commit: committed.commit,
        branch: committed.branch,
        path,
        message,
    }))
}

// ---------------------------------------------------------------------------
// Deploy Lifecycle
// ---------------------------------------------------------------------------

/// Redeploy a compose service (same as deploy — creates new deployment).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/redeploy",
    operation_id = "compose_redeploy",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ComposeDeployResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn redeploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<DeployComposeRequest>>,
) -> Result<(axum::http::StatusCode, Json<ComposeDeployResponse>), ApiError> {
    deploy(auth, State(state), Path(id), body).await
}

/// Cancel the deployments of a compose service that are still in the queue
/// (JOB-006).
///
/// A queued deployment is cancelled. A running one is asked to stop, which
/// its worker honours until the moment `docker compose up` or
/// `docker stack deploy` begins: from there it finishes, so the service is
/// never left half deployed. The running service is not taken down.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/cancel-deployment",
    operation_id = "compose_cancel_deployment",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = CancelDeploymentResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn cancel_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CancelDeploymentResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let scope = super::deployment::deployment_queue(oxploy_jobs::queue::JobFilter {
        compose_id: Some(&id),
        ..Default::default()
    });
    let outcome = oxploy_jobs::queue::request_cancel(&state.db, scope).await?;
    Ok(Json(CancelDeploymentResponse {
        ok: true,
        cancelled: outcome.cancelled.len(),
        stopping: outcome.stopping.len(),
    }))
}

/// Cancel every deployment of a compose service that is still queued. One a
/// worker is running is left alone.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/clean-queues",
    operation_id = "compose_clean_queues",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = CleanQueuesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_queues(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CleanQueuesResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let queue = super::deployment::deployment_queue(oxploy_jobs::queue::JobFilter {
        compose_id: Some(&id),
        ..Default::default()
    });
    let cleaned = oxploy_jobs::queue::cancel_queued(&state.db, queue).await?.len();
    Ok(Json(CleanQueuesResponse { ok: true, cleaned }))
}

/// Clear old deployments for a compose service, keeping only the most recent.
/// A queued deployment among them has its job cancelled first; one a worker
/// is running is kept.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/clear-deployments",
    operation_id = "compose_clear_deployments",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ClearDeploymentsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clear_deployments(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ClearDeploymentsResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    let all = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ComposeId.eq(id.clone()))
        .order_by_desc(oxploy_infra::db::entities::deployment::Column::CreatedAt)
        .all(&state.db)
        .await?;
    let cleared = super::deployment::clear_all_but_latest(&state.db, all).await?;
    Ok(Json(ClearDeploymentsResponse {
        ok: true,
        cancelled: cleared.cancelled,
        deleted: cleared.deleted,
    }))
}

/// Ask a running deployment of a compose service to stop (JOB-007). Its
/// worker honours it until the compose invocation begins, and then lets the
/// deployment finish. A queued deployment is left alone.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/kill-build",
    operation_id = "compose_kill_build",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = KillBuildResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn kill_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<KillBuildResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;
    oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let scope = super::deployment::deployment_queue(oxploy_jobs::queue::JobFilter {
        compose_id: Some(&id),
        statuses: &super::application::RUNNING,
        ..Default::default()
    });
    let outcome = oxploy_jobs::queue::request_cancel(&state.db, scope).await?;
    Ok(Json(KillBuildResponse { ok: true, stopping: outcome.stopping.len() }))
}

// ---------------------------------------------------------------------------
// Config & Utility
// ---------------------------------------------------------------------------

/// Legacy-plaintext deploy-token fallback (lazy hash migration).
///
/// Scans rows with a non-null `refresh_token`, constant-time compares each
/// stored value against the presented token, and on match re-hashes and
/// persists the token before returning the compose. Hashed rows never
/// compare equal against the raw token, so only legacy rows migrate.
async fn legacy_token_match(
    db: &sea_orm::DatabaseConnection,
    raw_token: &str,
) -> Result<Option<oxploy_infra::db::entities::compose::Model>, sea_orm::DbErr> {
    use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

    let candidates = oxploy_infra::db::entities::compose::Entity::find()
        .filter(oxploy_infra::db::entities::compose::Column::RefreshToken.is_not_null())
        .all(db)
        .await?;

    for candidate in candidates {
        let Some(stored) = candidate.refresh_token.as_ref() else { continue };
        if super::constant_time_eq(stored.as_bytes(), raw_token.as_bytes()) {
            let mut active: oxploy_infra::db::entities::compose::ActiveModel =
                candidate.clone().into();
            active.refresh_token = Set(Some(oxploy_auth::hash_session_token(raw_token)));
            let _ = active.update(db).await?;
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// Refresh the compose service's deploy token (regenerates webhook deploy token).
///
/// The raw token is returned exactly once in the response; only its SHA-256
/// hash is stored (same at-rest treatment as session tokens).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/refresh-token",
    operation_id = "compose_refresh_token",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = RefreshTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RefreshTokenResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let raw_token = ulid::Ulid::new().to_string();
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.compose_status = Set(ApplicationStatus::Idle);
    active.refresh_token = Set(Some(oxploy_auth::hash_session_token(&raw_token)));

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(RefreshTokenResponse { id: updated.compose_id, refresh_token: raw_token }))
}

/// Disconnect git provider from a compose service.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/disconnect-git-provider",
    operation_id = "compose_disconnect_git_provider",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ComposeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn disconnect_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.repository = Set(None);
    active.owner = Set(None);
    active.branch = Set(None);
    active.compose_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::read(&state.db, updated).await?))
}

/// Query parameters for compose search.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SearchComposesParams {
    pub q: Option<String>,
    pub project_id: Option<String>,
    pub environment_id: Option<String>,
    #[serde(default = "default_page")]
    pub page: usize,
    #[serde(default = "default_per_page")]
    pub per_page: usize,
}

fn default_page() -> usize {
    1
}
fn default_per_page() -> usize {
    20
}

/// Search compose services by query string and filters.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/search",
    operation_id = "compose_search",
    tag = "compose",
    params(SearchComposesParams),
    responses((status = OK, body = PaginatedResponse<ComposeResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn search(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<SearchComposesParams>,
) -> Result<Json<PaginatedResponse<ComposeResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let per_page = params.per_page.clamp(1, 100);
    let allowed_envs = auth.allowed_environment_ids(&state.db).await?;
    let found = oxploy_infra::db::entities::compose::Entity::find().all(&state.db).await?;
    let visible: Vec<_> = found
        .into_iter()
        .filter(|c| {
            allowed_envs.as_ref().is_none_or(|set| set.contains(&c.environment_id))
                && auth.can_access_service(&c.compose_id)
        })
        .collect();
    let mut items = compose_responses(&state.db, visible).await?;

    // Server-side filtering by query string
    if let Some(ref q) = params.q {
        let q_lower = q.to_lowercase();
        items.retain(|c| {
            c.name.to_lowercase().contains(&q_lower)
                || c.app_name.to_lowercase().contains(&q_lower)
                || c.description.as_deref().is_some_and(|d| d.to_lowercase().contains(&q_lower))
        });
    }

    // Filter by project_id: a compose belongs to a project through its
    // environment, so resolve the project's environments and keep only the
    // composes parented to one of them. A compose whose environment no
    // longer resolves is excluded.
    if let Some(ref project_id) = params.project_id {
        let envs =
            oxploy_infra::db::services::core::find_environments_by_project(&state.db, project_id)
                .await?;
        let env_ids: Vec<String> = envs.into_iter().map(|e| e.environment_id).collect();
        items.retain(|c| env_ids.contains(&c.environment_id));
    }

    // Filter by environment_id
    if let Some(ref env_id) = params.environment_id {
        items.retain(|c| c.environment_id == *env_id);
    }

    let pagination = PaginationParams { page: params.page, per_page };
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &pagination, total)))
}

/// Where the logs of the service `service` of the compose `id` come from
/// (CMP-015), with the context of the server they are on, which the caller
/// closes: a compose project's first container of that service, or a Swarm
/// stack's service, whose logs the manager gathers from every node. A service
/// Docker holds nothing of is a `404`.
pub(crate) async fn service_log_source(
    state: &AppState,
    id: &str,
    service: &str,
) -> Result<(oxploy_infra::server::ServerContext, crate::ws::LogSource), ApiError> {
    use crate::ws::LogSource;
    use oxploy_infra::db::entities::enums::ComposeType;
    use oxploy_infra::error::InfraError;
    validate_service_name(service)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    let ctx = state.resolve_server(compose.server_id.as_deref()).await?;
    let found = match compose.compose_type {
        ComposeType::DockerCompose => match service_containers(&ctx, &compose, service).await {
            Ok(found) => found.into_iter().next().map(LogSource::Container),
            Err(e) => {
                ctx.close().await;
                return Err(e);
            }
        },
        ComposeType::Stack => {
            let service_name = stack_service_name(&compose, service);
            match ctx.docker().inspect_service(&service_name).await {
                Ok(found) => found.id.map(LogSource::Service),
                Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
                    status_code: 404,
                    ..
                })) => None,
                Err(e) => {
                    ctx.close().await;
                    return Err(e.into());
                }
            }
        }
    };
    let Some(source) = found else {
        let err = unknown_service(&ctx, &compose, service).await;
        ctx.close().await;
        return Err(err);
    };
    Ok((ctx, source))
}

/// Query parameters for compose logs.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ComposeLogsQuery {
    /// Service name as Docker knows it (the key in the deployed compose
    /// file): only that service's logs are read (CMP-015).
    pub service: Option<String>,
    /// How many lines at most, the newest of the range; 100 when not given.
    pub tail: Option<u64>,
    /// Only lines at or after this time: RFC 3339, Unix time or a duration ago such as `2h`.
    pub since: Option<String>,
    /// Only lines at or before this time, in the same forms as `since`.
    pub until: Option<String>,
}

/// Read logs for a compose service.
///
/// `service` narrows the read to one service of the stack (CMP-015); without
/// it, one container of the stack is read, a running one first.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/{id}/logs",
    operation_id = "compose_read_logs",
    tag = "compose",
    params(("id" = String, Path), ComposeLogsQuery),
    responses((status = OK, body = ComposeLogsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ComposeLogsQuery>,
) -> Result<Json<ComposeLogsResponse>, ApiError> {
    use crate::ws::LogSource;
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    auth.require_capability(CapabilityResource::Compose, Capability::Logs)?;
    let range =
        LogRange::parse(query.tail.unwrap_or(100), query.since.as_deref(), query.until.as_deref())?;
    let service = query.service.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let (ctx, source) = if let Some(service) = service {
        let (ctx, source) = service_log_source(&state, &id, service).await?;
        (ctx, Some(source))
    } else {
        let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
        let ctx = state
            .resolve_server(compose.server_id.as_deref())
            .await
            .map_err(|e| ApiError::Internal(format!("failed to list containers: {e}")))?;
        let found = labelled_container(ctx.docker(), |labels| {
            let project = ["com.docker.compose.project", "com.docker.stack.namespace"]
                .iter()
                .any(|key| labels.get(*key).is_some_and(|name| name == &compose.app_name));
            project && labels.get(COMPOSE_ONEOFF_LABEL).is_none_or(|oneoff| oneoff != "True")
        })
        .await;
        match found {
            Ok(found) => (ctx, found.map(LogSource::Container)),
            Err(e) => {
                ctx.close().await;
                return Err(ApiError::Internal(format!("failed to list containers: {e}")));
            }
        }
    };

    let (window, container_id) = match source {
        Some(LogSource::Container(container_id)) => {
            let stream = ctx.docker().container_logs_window(
                &container_id,
                range.docker_tail(),
                range.since_secs(),
                range.until_secs(),
            );
            (read_window(stream, range).await.0, Some(container_id))
        }
        Some(LogSource::Service(service_id)) => {
            let stream = ctx.docker().service_logs_window(
                &service_id,
                range.docker_tail(),
                range.since_secs(),
            );
            let (window, failure) = read_window(stream, range).await;
            if let Some(failure) = failure
                && window.lines.is_empty()
            {
                ctx.close().await;
                return Err(oxploy_infra::error::InfraError::Docker(failure).into());
            }
            (window, None)
        }
        None => (LogWindow::default(), None),
    };
    ctx.close().await;

    Ok(Json(ComposeLogsResponse {
        logs: window.lines.join(""),
        container_id,
        service: service.map(str::to_owned),
        truncated: window.truncated,
        first_timestamp: window.first_timestamp,
        last_timestamp: window.last_timestamp,
    }))
}

/// Request body for moving a compose service to a different environment.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct MoveComposeRequest {
    pub target_environment_id: String,
}

/// Move a compose service to a different environment.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/move",
    operation_id = "compose_move_compose",
    tag = "compose",
    params(("id" = String, Path)),
    request_body = MoveComposeRequest,
    responses((status = OK, body = ComposeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveComposeRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    crate::tenancy::require_target_environment(
        &auth,
        &state.db,
        &body.target_environment_id,
        Action::Create,
    )
    .await?;
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    active.environment_id = Set(body.target_environment_id);

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::read(&state.db, updated).await?))
}

/// Load services defined in the compose file.
///
/// The file is the one a deploy would deploy (CMP-027): the file a compose
/// that holds it in Oxploy stores, or the file of its repository's clone for a
/// Git-backed compose, with the compose files listed after it merged in.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/{id}/load-services",
    operation_id = "compose_load_services",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = serde_json::Value)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn load_services(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let compose_content = deployable_compose(&state, &compose).await?;
    let parsed: Result<serde_yaml::Value, _> = serde_yaml::from_str(&compose_content);
    let services = parsed
        .ok()
        .and_then(|v| v.get("services").cloned())
        .unwrap_or_else(|| serde_yaml::Value::Null);

    Ok(Json(serde_json::to_value(&services).unwrap_or_else(|_| serde_json::json!({}))))
}

/// Load mounts by service from the compose file.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/{id}/load-mounts",
    operation_id = "compose_load_mounts_by_service",
    tag = "compose",
    params(("id" = String, Path), LoadMountsParams),
    responses((status = OK, body = serde_json::Value)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn load_mounts_by_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<LoadMountsParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let compose_content = &compose.compose_file;
    let parsed: Result<serde_yaml::Value, _> = serde_yaml::from_str(compose_content);
    let mounts = parsed
        .ok()
        .and_then(|v| v.get("services")?.get(&params.service)?.get("volumes").cloned())
        .unwrap_or_else(|| serde_yaml::Value::Null);

    Ok(Json(serde_json::to_value(&mounts).unwrap_or(serde_json::json!([]))))
}

/// Query parameters for load mounts.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct LoadMountsParams {
    pub service: String,
}

/// Fetch the source type of a compose file.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/{id}/fetch-source-type",
    operation_id = "compose_fetch_source_type",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ComposeSourceTypeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn fetch_source_type(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ComposeSourceTypeResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    Ok(Json(ComposeSourceTypeResponse {
        source_type: format!("{:?}", compose.source_type).to_lowercase(),
    }))
}

/// Get the converted (randomized + domain-merged) compose content
/// (compose-templates task 2: `getConvertedCompose` returns the merged file).
///
/// The deployed file is read from where a deploy wrote it
/// ([`deployed_compose_file`]): `docker-compose.yml` for a `raw` compose, its
/// `composePath` for a Git-backed one. A deploy writes that file converted, so
/// it is handed back as it was written; the stored suffix goes to the file a
/// deploy would deploy alone, which stands in while the stack was never
/// deployed (CMP-040).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/{id}/converted-compose",
    operation_id = "compose_get_converted_compose",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = ConvertedComposeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_converted_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ConvertedComposeResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    // Prefer the deployed file in the code directory (carries domain labels).
    // A stack that was never deployed has none to read: the file a deploy
    // would deploy stands in, its compose files merged (CMP-027).
    let compose_dir = std::path::PathBuf::from(&state.config.data_dir)
        .join(oxploy_domain::constants::COMPOSE_PATH)
        .join(&compose.app_name)
        .join("code");
    let rel = deployed_compose_file(&compose);
    let deployed = match oxploy_jobs::compose_builder::ensure_relative_path(&rel)
        .ok()
        .and_then(|()| {
            oxploy_infra::git::contain::contain_in_clone(&compose_dir, &compose_dir, &rel).ok()
        })
        .filter(|path| path.exists())
    {
        Some(path) => match tokio::fs::read_to_string(&path).await {
            Ok(content) => Some(content),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "failed to read deployed compose file");
                None
            }
        },
        None => None,
    };
    // A deploy writes its file converted, the suffix included, so the deployed
    // file is handed back as it was written: suffixing it again would name
    // every service with the suffix twice (CMP-040).
    let content = if let Some(deployed) = deployed {
        deployed
    } else {
        let source = deployable_compose(&state, &compose).await?;

        // Raw mode converts nothing (CMP-013): what would be deployed is what
        // was given, so the parse-and-reserialize round trip is skipped, as it
        // would hand back a file that is not the one on disk.
        if compose.raw_mode {
            source
        } else {
            match oxploy_domain::compose::parse_compose(&source) {
                Ok(mut spec) => {
                    if compose.randomize && !compose.suffix.is_empty() {
                        oxploy_domain::compose::apply_suffix(&mut spec, &compose.suffix);
                    }
                    match oxploy_domain::compose::serialize_compose(&spec) {
                        Ok(merged) => merged,
                        Err(_) => source,
                    }
                }
                Err(_) => source,
            }
        }
    };

    Ok(Json(ConvertedComposeResponse { compose_file: content }))
}

/// Update randomization settings for a compose service.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateRandomizeRequest {
    pub randomize: Option<bool>,
    pub suffix: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/randomize",
    operation_id = "compose_randomize_compose",
    tag = "compose",
    params(("id" = String, Path)),
    request_body = UpdateRandomizeRequest,
    responses((status = OK, body = ComposeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn randomize_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateRandomizeRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    // Randomizing a raw-mode compose would change the file it deploys as it
    // was given, so that pair is refused here too (CMP-013).
    reject_raw_mode_conflicts(
        existing.raw_mode,
        body.randomize.unwrap_or(existing.randomize),
        existing.isolated_deployment,
        existing.network_id.as_deref(),
        existing.only_if_changed,
    )?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    if let Some(v) = body.randomize {
        active.randomize = Set(v);
    }
    if let Some(v) = body.suffix {
        active.suffix = Set(v);
    }

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::read(&state.db, updated).await?))
}

/// Update isolated deployment settings for a compose service.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateIsolatedRequest {
    pub isolated_deployment: Option<bool>,
    pub isolated_deployments_volume: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/isolated-deployment",
    operation_id = "compose_isolated_deployment",
    tag = "compose",
    params(("id" = String, Path)),
    request_body = UpdateIsolatedRequest,
    responses((status = OK, body = ComposeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn isolated_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateIsolatedRequest>,
) -> Result<Json<ComposeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    // An isolated deployment needs its own network and proxy connection,
    // which raw mode creates for nothing: the pair is refused (CMP-013).
    reject_raw_mode_conflicts(
        existing.raw_mode,
        existing.randomize,
        body.isolated_deployment.unwrap_or(existing.isolated_deployment),
        existing.network_id.as_deref(),
        existing.only_if_changed,
    )?;

    let mut active: oxploy_infra::db::entities::compose::ActiveModel = existing.into();
    if let Some(v) = body.isolated_deployment {
        active.isolated_deployment = Set(v);
    }
    if let Some(v) = body.isolated_deployments_volume {
        let _ = v; // Volume name not stored separately; field is bool
    }

    let updated = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    Ok(Json(ComposeResponse::read(&state.db, updated).await?))
}

/// Get the default command for a compose service.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/{id}/default-command",
    operation_id = "compose_get_default_command",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = DefaultCommandResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_default_command(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DefaultCommandResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    Ok(Json(DefaultCommandResponse {
        command: format!("docker compose -p {} up -d", compose.app_name),
    }))
}

/// Save environment variables for a compose service.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct SaveEnvironmentRequest {
    pub env_vars: serde_json::Value,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/{id}/save-environment",
    operation_id = "compose_save_environment",
    tag = "compose",
    params(("id" = String, Path)),
    request_body = SaveEnvironmentRequest,
    responses((status = OK, body = OperationOkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<OperationOkResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;

    // The pasted text becomes the per-variable records, and the blob is
    // written back from them, with the values it held sealed sealed again
    // (P15.S02). A compose that does not exist is a 404 from there.
    let text = super::normalized_env(&body.env_vars)?;
    super::env_vars::import_lines(&state, super::env_vars::Resource::Compose, &id, &text).await?;

    Ok(Json(OperationOkResponse { ok: true }))
}

/// Read a compose service's stored environment variables, as `KEY=VALUE` lines.
///
/// Requires the owning user to have update permission on compose services. API
/// tokens with `read:sensitive` or `root` receive decrypted plaintext values;
/// `read` / `write` tokens without `read:sensitive` receive masked values;
/// `deploy` tokens are refused with `403` (IAM-012).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/{id}/environment",
    operation_id = "compose_get_environment",
    tag = "compose",
    params(("id" = String, Path)),
    responses((status = OK, body = EnvTextResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<EnvTextResponse>, ApiError> {
    let unmasked = auth.require_env_read_access(ResourceType::Compose)?;
    let existing = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    let env_action = if unmasked { Action::Update } else { Action::Read };
    auth.require_env_and_service_access(
        &state.db,
        &existing.environment_id,
        &existing.compose_id,
        env_action,
        &format!("compose {id}"),
    )
    .await?;
    if unmasked {
        let env = reveal_env(&state, existing.env.as_deref())?;
        Ok(Json(EnvTextResponse { env: env.unwrap_or_default(), masked: None }))
    } else {
        // Masked variable by variable (P15.S02): a value with line breaks is
        // one variable, where masking the text line by line would show every
        // line of it but the first.
        let masked = super::env_vars::masked_text(
            &state,
            super::env_vars::Resource::Compose,
            &id,
            existing.env.as_deref(),
        )
        .await?;
        Ok(Json(EnvTextResponse { env: masked, masked: Some(true) }))
    }
}

// ---------------------------------------------------------------------------
// Template Subsystem (compose-templates task 9 — absorbs B2/B3; one catalog
// since P06.S04)
// ---------------------------------------------------------------------------

use oxploy_templates::catalog::{CatalogEntry, TemplateFormat};
use oxploy_templates::registry::RemoteTemplateList;

/// How the remote part of the catalog was got, for a listing to say.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RemoteSource {
    /// The registry the remote part comes from.
    pub url: String,
    /// `fetched` from the registry now, `cached` from the disk cache, or
    /// `unavailable` when neither had a list.
    pub status: RemoteStatus,
    /// When the list was last fetched from the registry, in RFC 3339.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
    /// Why the registry could not be reached, when it could not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Where the remote part of a listing came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemoteStatus {
    /// Fetched from the registry on this request.
    Fetched,
    /// Served from the disk cache, because the registry could not be
    /// reached or the cache was still young.
    Cached,
    /// No list: the registry could not be reached and there is no cache of it.
    Unavailable,
}

/// The one template catalog as the listing answers it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CatalogListing {
    /// The templates the listing holds.
    pub templates: Vec<CatalogEntry>,
    /// How the remote part of the catalog was got.
    pub remote: RemoteSource,
}

/// The one catalog: the remote list (fresh, else cached on disk), then the
/// local `{data_dir}/templates/*.json` catalog, then the templates bundled
/// with the binary. When two sources carry the same id in the same format,
/// the earlier one wins.
///
/// A failed fetch is not an error here: the bundled list is still served,
/// and the [`RemoteSource`] says what became of the rest. Whether the
/// listing decides that a failed fetch is an upstream error instead (it
/// is, when there is no local catalog to fall back to — TPL-012) is the
/// caller's call, which is why the third element reports whether a local
/// catalog was present.
async fn catalog_listing(state: &AppState, force: bool) -> (Vec<CatalogEntry>, RemoteSource, bool) {
    let url = state.config.templates_registry_url.clone();
    let cache_dir = std::path::PathBuf::from(&state.config.data_dir).join("templates");
    let remote = oxploy_templates::registry::remote_templates_list(&cache_dir, &url, force).await;

    let (remote_entries, status, fetched_at, error) = match remote {
        RemoteTemplateList::Fetched(list, at) => (list, RemoteStatus::Fetched, Some(at), None),
        RemoteTemplateList::Cached(list, at) => (list, RemoteStatus::Cached, Some(at), None),
        RemoteTemplateList::Unavailable(error) => {
            (Vec::new(), RemoteStatus::Unavailable, None, Some(error))
        }
    };

    let local = match local_catalog(state) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(error = ?e, "the local template catalog could not be read");
            Vec::new()
        }
    };

    let has_local = !local.is_empty();
    let entries = remote_entries
        .iter()
        .map(oxploy_templates::catalog::blueprint_entry)
        .chain(local)
        .chain(oxploy_templates::catalog::bundled().iter().map(|t| t.entry.clone()))
        .collect();
    let source = RemoteSource { url, status, fetched_at: fetched_at.map(|at| rfc3339(at)), error };
    (oxploy_templates::catalog::dedupe(entries), source, has_local)
}

/// A time in seconds since the Unix epoch as RFC 3339, or nothing before the
/// epoch or out of range.
fn rfc3339(seconds: u64) -> String {
    i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map_or_else(String::new, |at| at.to_rfc3339())
}

/// The upstream error for a registry that could not be reached, naming the
/// registry and the override.
fn registry_unreachable(remote: &RemoteSource) -> ApiError {
    let error = remote.error.as_deref().unwrap_or("unknown error");
    ApiError::Upstream(format!(
        "template registry {} is unreachable ({error}); point \
         OXPLOY_TEMPLATES_REGISTRY at a reachable registry",
        remote.url
    ))
}

/// List the one catalog, every entry tagged with its format.
///
/// The catalog is the remote blueprint registry (fresh, else cached on
/// disk), then the local `{data_dir}/templates/*.json` catalog, then the
/// templates bundled with the binary. `search`, `category`, `tag` and
/// `format` narrow the list. A registry that cannot be reached is an
/// upstream error only when the merged listing holds nothing to serve —
/// an empty success would pretend the marketplace is merely empty while
/// every fetch fails (TPL-012); the bundled catalog is always something
/// to serve, so with it present the list answers and `remote` says what
/// became of the rest (TPL-011).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/templates",
    operation_id = "compose_templates",
    tag = "compose",
    params(
        ("search" = Option<String>, Query, description = "Free text, matched against the id, the name, the description and the tags. Every word of it must match."),
        ("category" = Option<String>, Query, description = "Only templates of this category."),
        ("tag" = Option<String>, Query, description = "Only templates carrying this tag."),
        ("format" = Option<String>, Query, description = "Only templates of this format: `blueprint` or `magic-compose`.")
    ),
    responses((status = OK, body = CatalogListing)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn templates(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<oxploy_templates::catalog::CatalogQuery>,
) -> Result<Json<CatalogListing>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;

    let (entries, remote, _has_local) = catalog_listing(&state, false).await;
    if remote.status == RemoteStatus::Unavailable && entries.is_empty() {
        return Err(registry_unreachable(&remote));
    }
    let templates: Vec<_> =
        oxploy_templates::catalog::filter(&entries, &query).into_iter().cloned().collect();

    Ok(Json(CatalogListing { templates, remote }))
}

/// `POST /compose/templates/refresh` — fetch the remote list now.
///
/// The cached list is replaced with what comes back. The bundled templates
/// and the local catalog are not touched: a refresh updates the remote part
/// only. A registry that cannot be reached is an upstream error, and the
/// cached list as it was is left alone.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/templates/refresh",
    operation_id = "compose_refresh_templates",
    tag = "compose",
    responses((status = OK, body = CatalogListing)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn refresh_templates(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<CatalogListing>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Compose)?;

    let (entries, remote, _has_local) = catalog_listing(&state, true).await;
    if remote.status == RemoteStatus::Unavailable {
        return Err(registry_unreachable(&remote));
    }

    Ok(Json(CatalogListing { templates: entries, remote }))
}

/// Read the local template catalog from `{data_dir}/templates/*.json`: the
/// registry's metadata shape, one file per template.
fn local_catalog(state: &AppState) -> Result<Vec<CatalogEntry>, ApiError> {
    let templates_dir = std::path::PathBuf::from(&state.config.data_dir).join("templates");
    let mut entries = Vec::new();

    if templates_dir.exists() {
        let reader = std::fs::read_dir(&templates_dir)
            .map_err(|e| ApiError::Internal(format!("failed to read templates dir: {e}")))?;
        for entry in reader.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let content = match std::fs::read_to_string(&path) {
                Ok(content) => content,
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "skipping unreadable local template");
                    continue;
                }
            };
            match serde_json::from_str::<oxploy_templates::registry::TemplateMetadata>(&content) {
                Ok(metadata) => entries.push(oxploy_templates::catalog::blueprint_entry(&metadata)),
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "skipping malformed local template");
                }
            }
        }
    }

    Ok(entries)
}

/// Get a template's tags out of the one catalog.
///
/// A template absent from a listing that has the remote part has no tags;
/// when the registry could not be reached and no cached list exists, an id
/// outside the bundled catalog is an upstream error, never a silent empty
/// list (TPL-012).
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct GetTagsParams {
    pub template_id: Option<String>,
    /// Which format, when both carry the id: `blueprint` or `magic-compose`.
    #[param(value_type = Option<String>)]
    pub format: Option<TemplateFormat>,
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/templates/tags",
    operation_id = "compose_get_tags",
    tag = "compose",
    params(GetTagsParams),
    responses((status = OK, body = TemplateTagsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_tags(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<GetTagsParams>,
) -> Result<Json<TemplateTagsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;

    let Some(template_id) = params.template_id.as_deref() else {
        return Ok(Json(TemplateTagsResponse { tags: Vec::new(), template_id: None }));
    };

    let (entries, remote, _has_local) = catalog_listing(&state, false).await;
    let tags = match oxploy_templates::catalog::pick(&entries, template_id, params.format) {
        Some(entry) => entry.tags.clone(),
        None if remote.status == RemoteStatus::Unavailable => {
            return Err(registry_unreachable(&remote));
        }
        None => Vec::new(),
    };

    Ok(Json(TemplateTagsResponse { tags, template_id: Some(template_id.to_owned()) }))
}

/// Process a template — resolve variables and return the full processed
/// shape (envs / domains / mounts).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ProcessTemplateRequest {
    pub metadata: serde_json::Value,
    pub variables: std::collections::HashMap<String, String>,
    pub server_ip: Option<String>,
    pub project_name: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/templates/process",
    operation_id = "compose_process_template",
    tag = "compose",
    request_body = ProcessTemplateRequest,
    responses((status = OK, body = ProcessTemplateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn process_template(
    auth: AuthUser,
    Json(body): Json<ProcessTemplateRequest>,
) -> Result<Json<ProcessTemplateResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;

    let schema = oxploy_templates::helpers::Schema {
        server_ip: body.server_ip.unwrap_or_else(|| "localhost".into()),
        project_name: body.project_name.unwrap_or_else(|| "default".into()),
    };

    let env = oxploy_templates::processors::TemplateEnv::Object(
        body.variables.into_iter().map(|(k, v)| (k, serde_json::Value::String(v))).collect(),
    );

    let template = oxploy_templates::processors::CompleteTemplate {
        metadata: body.metadata,
        variables: std::collections::HashMap::new(),
        config: oxploy_templates::processors::TemplateConfig {
            isolated: None,
            domains: vec![],
            env,
            mounts: None,
        },
    };

    let processed = oxploy_templates::processors::process_template(&template, &schema);
    let domains = processed
        .domains
        .into_iter()
        .map(|domain| TemplateProcessedDomain {
            service_name: domain.service_name,
            port: domain.port,
            path: domain.path,
            host: domain.host,
        })
        .collect::<Vec<_>>();
    let mounts = processed
        .mounts
        .into_iter()
        .map(|mount| TemplateProcessedMount { file_path: mount.file_path, content: mount.content })
        .collect::<Vec<_>>();

    Ok(Json(ProcessTemplateResponse { envs: processed.envs, domains, mounts }))
}

/// Preview a template — process and return the full compose content with all
/// variables resolved. Supports a raw compose body or a `template_id` from
/// the one catalog.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewTemplateRequest {
    pub compose_content: Option<String>,
    pub template_id: Option<String>,
    /// Which format to take when both carry the id. Without it the registry's
    /// template is taken, and the bundled one when the registry has none.
    pub format: Option<TemplateFormat>,
    pub variables: std::collections::HashMap<String, String>,
    pub server_ip: Option<String>,
    pub project_name: Option<String>,
}

/// The compose a template preview resolved.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PreviewTemplateResponse {
    pub resolved_compose: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/templates/preview",
    operation_id = "compose_preview_template",
    tag = "compose",
    request_body = PreviewTemplateRequest,
    responses((status = OK, body = PreviewTemplateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn preview_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<PreviewTemplateRequest>,
) -> Result<Json<PreviewTemplateResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;

    let schema = oxploy_templates::helpers::Schema {
        server_ip: body.server_ip.unwrap_or_else(|| "localhost".into()),
        project_name: body.project_name.unwrap_or_else(|| "default".into()),
    };

    // Resolve the compose content: a template of the catalog, or a raw body.
    let base_content = match body.template_id.as_deref() {
        Some(template_id) => bundled_or_registry_compose(&state, template_id, body.format).await?,
        None => body.compose_content.unwrap_or_default(),
    };

    // Process variables in the compose content
    let mut resolved = base_content;
    for (key, value) in &body.variables {
        resolved = resolved.replace(&format!("${{{key}}}"), value);
    }
    // Also process built-in helpers
    resolved = oxploy_templates::helpers::process_value(&resolved, &body.variables, &schema);

    Ok(Json(PreviewTemplateResponse { resolved_compose: resolved }))
}

/// The compose of a template by id: the registry's, read through its cache,
/// unless the bundled format is asked for or the registry has no such
/// template and the bundled catalog has.
async fn bundled_or_registry_compose(
    state: &AppState,
    template_id: &str,
    format: Option<TemplateFormat>,
) -> Result<String, ApiError> {
    if format != Some(TemplateFormat::MagicCompose) {
        let cache_dir = std::path::PathBuf::from(&state.config.data_dir).join("templates");
        match oxploy_templates::registry::read_template_compose_file(
            template_id,
            &cache_dir,
            &state.config.templates_registry_url,
        )
        .await
        {
            Ok(compose) => return Ok(compose),
            Err(e) => {
                if format == Some(TemplateFormat::Blueprint) {
                    return Err(ApiError::NotFound(format!("template {template_id}: {e}")));
                }
                // With no format named, the bundled catalog is looked at next.
                return match oxploy_templates::catalog::find_bundled(template_id) {
                    Some(template) => Ok(template.compose.clone()),
                    None => Err(ApiError::NotFound(format!("template {template_id}: {e}"))),
                };
            }
        }
    }

    oxploy_templates::catalog::find_bundled(template_id).map_or_else(
        || {
            Err(ApiError::NotFound(format!(
                "template {template_id} not found in the bundled catalog"
            )))
        },
        |template| Ok(template.compose.clone()),
    )
}

/// Fill a user's variables and the built-in helpers into a compose body.
fn apply_variables(
    mut compose: String,
    variables: Option<&std::collections::HashMap<String, String>>,
    schema: &oxploy_templates::helpers::Schema,
) -> String {
    if let Some(variables) = variables {
        for (key, value) in variables {
            compose = compose.replace(&format!("${{{key}}}"), value);
        }
        compose = oxploy_templates::helpers::process_value(&compose, variables, schema);
    }
    compose
}

/// A domain a template deploy would generate.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TemplateDomain {
    pub host: String,
    pub port: Option<u16>,
    pub service_name: String,
}

/// The values a template deploy would generate.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TemplateGeneratedValuesResponse {
    pub values: std::collections::BTreeMap<String, String>,
    pub generated: Vec<String>,
    pub domains: Vec<TemplateDomain>,
}

/// The values a template deploy would generate (P17.S17, UI-033), so the
/// catalog form can show them, and the values it holds, before the deploy.
///
/// A value the request already holds is kept as it is, as the deploy keeps
/// a stored one; sending the shown values back as the deploy's variables
/// makes the edited ones the ones the containers get.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TemplateGeneratedValuesRequest {
    pub template_id: Option<String>,
    pub format: Option<TemplateFormat>,
    pub compose_content: Option<String>,
    pub name: Option<String>,
    #[serde(default)]
    pub variables: std::collections::HashMap<String, String>,
    pub server_ip: Option<String>,
    pub server_id: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/templates/generated-values",
    operation_id = "compose_template_generated_values",
    tag = "compose",
    request_body = TemplateGeneratedValuesRequest,
    responses((status = OK, body = TemplateGeneratedValuesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn template_generated_values(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<TemplateGeneratedValuesRequest>,
) -> Result<Json<TemplateGeneratedValuesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    if let Some(name) = body.name.as_deref() {
        super::validate_name_arg(name)?;
    }
    let base = match body.template_id.as_deref() {
        Some(template_id) => bundled_or_registry_compose(&state, template_id, body.format).await?,
        None => body.compose_content.unwrap_or_default(),
    };
    let scan = oxploy_templates::magic::scan_compose(&base)
        .map_err(|e| ApiError::BadRequest(format!("the template compose: {e}")))?;
    let app_name = body.name.clone().unwrap_or_else(|| "app".to_owned());
    let server_ip = match body.server_ip.clone() {
        Some(ip) if !ip.trim().is_empty() => ip,
        _ => magic_server_ip(&state, body.server_id.as_deref()).await?,
    };
    let resolution = oxploy_templates::magic::resolve(
        &scan,
        &oxploy_templates::magic::MagicContext { app_name: &app_name, server_ip: &server_ip },
        &body.variables,
    );
    let values = resolution
        .env
        .iter()
        .map(|row| (row.key.clone(), row.value.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let generated = resolution
        .env
        .iter()
        .filter(|row| row.generated)
        .map(|row| row.key.clone())
        .collect::<Vec<_>>();
    let domains = resolution
        .domains
        .iter()
        .map(|domain| TemplateDomain {
            host: domain.host.clone(),
            port: domain.port,
            service_name: domain.service_name.clone(),
        })
        .collect::<Vec<_>>();
    Ok(Json(TemplateGeneratedValuesResponse { values, generated, domains }))
}

/// What deploying a template answers: the compose it made and the
/// deployment it queued.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemplateDeployment {
    pub compose_id: String,
    pub deployment_id: String,
    pub status: String,
}

/// Deploy a template — create compose from a template of the one catalog
/// (or raw compose content), persist the processed domains / mounts / env /
/// icon, then deploy (compose-templates task 9).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeployTemplateRequest {
    pub name: String,
    pub project_id: String,
    /// Template id (when deploying from the catalog).
    pub template_id: Option<String>,
    /// Which format to deploy when both carry the id. Without it the
    /// registry's template is deployed, and the bundled one when the registry
    /// is unreachable or has no such template.
    pub format: Option<TemplateFormat>,
    /// Raw compose content (when not using the catalog).
    pub compose_content: Option<String>,
    #[serde(default)]
    pub variables: Option<std::collections::HashMap<String, String>>,
    pub server_ip: Option<String>,
    /// The environment the compose goes to (P17.S17); without it, the
    /// project's default environment.
    pub environment_id: Option<String>,
    /// The server the compose runs on (P17.S17).
    pub server_id: Option<String>,
    /// Override the isolated opt-out from the template config.
    pub isolated: Option<bool>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/templates/deploy",
    operation_id = "compose_deploy_template",
    tag = "compose",
    request_body = DeployTemplateRequest,
    responses((status = OK, body = TemplateDeployment)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DeployTemplateRequest>,
) -> Result<Json<TemplateDeployment>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Compose)?;
    crate::tenancy::require_named_server(&auth, &state.db, body.server_id.as_deref()).await?;
    // P17.S17 (UI-034): the name doubles as the docker compose project, so
    // refuse what create_compose refuses, before anything is made.
    super::validate_name_arg(&body.name)?;
    super::require_attach_to_server(&auth, body.server_id.as_deref(), None)?;
    let (resolved_server_id, _) = super::network::resolve_and_validate_target_network(
        &state.db,
        body.server_id.as_deref(),
        None,
        None,
    )
    .await?;

    let schema = oxploy_templates::helpers::Schema {
        server_ip: body.server_ip.clone().unwrap_or_else(|| "localhost".into()),
        project_name: body.name.clone(),
    };

    // Resolve the compose content + optional processed template config.
    let (resolved, processed, icon) = if let Some(template_id) = body.template_id.as_deref() {
        if body.format == Some(TemplateFormat::MagicCompose) {
            let bundled =
                oxploy_templates::catalog::find_bundled(template_id).ok_or_else(|| {
                    ApiError::NotFound(format!(
                        "template {template_id} not found in the bundled catalog"
                    ))
                })?;
            // A bundled compose needs no template config: its `SERVICE_*`
            // variables are filled in by the deploy below.
            (apply_variables(bundled.compose.clone(), body.variables.as_ref(), &schema), None, None)
        } else {
            match oxploy_templates::registry::fetch_template_files(
                template_id,
                &state.config.templates_registry_url,
            )
            .await
            {
                Ok(files) => {
                    let variables = body.variables.clone().unwrap_or_default();
                    let processed =
                        oxploy_templates::processors::process_template(&files.config, &schema);
                    let mut resolved = files.docker_compose;
                    for (key, value) in &variables {
                        resolved = resolved.replace(&format!("${{{key}}}"), value);
                    }
                    resolved =
                        oxploy_templates::helpers::process_value(&resolved, &variables, &schema);

                    let icon = oxploy_templates::registry::fetch_template_logo(
                        template_id,
                        &state.config.templates_registry_url,
                    )
                    .await;
                    (resolved, Some(processed), icon)
                }
                Err(e) => {
                    // With no format named, a template the registry does not
                    // give is looked for in the bundled catalog.
                    let bundled = body
                        .format
                        .is_none()
                        .then(|| oxploy_templates::catalog::find_bundled(template_id))
                        .flatten();
                    match bundled {
                        Some(bundled) => (
                            apply_variables(
                                bundled.compose.clone(),
                                body.variables.as_ref(),
                                &schema,
                            ),
                            None,
                            None,
                        ),
                        None => {
                            return Err(ApiError::NotFound(format!("template {template_id}: {e}")));
                        }
                    }
                }
            }
        }
    } else {
        (
            apply_variables(
                body.compose_content.clone().unwrap_or_default(),
                body.variables.as_ref(),
                &schema,
            ),
            None,
            None,
        )
    };

    // The environment the deploy chooses (P17.S17), or the project's
    // default one when it names none.
    let environment_id = if let Some(eid) = body.environment_id.as_deref() {
        oxploy_infra::db::services::core::find_environment_by_id(&state.db, eid)
            .await?
            .ok_or_else(|| ApiError::BadRequest(format!("environment {eid} not found")))?;
        eid.to_owned()
    } else {
        let envs = oxploy_infra::db::services::core::find_environments_by_project(
            &state.db,
            &body.project_id,
        )
        .await?;
        envs.iter()
            .find(|e| e.is_default)
            .or_else(|| envs.first())
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| {
                ApiError::BadRequest(format!(
                    "no environment found for project {}",
                    body.project_id
                ))
            })?
    };
    crate::tenancy::require_target_environment(&auth, &state.db, &environment_id, Action::Create)
        .await?;

    // The policy of the project and the validation hold before the compose
    // exists, so a refused file leaves no row behind (CMP-021).
    refuse_undeployable(
        super::compose_policy::of_project(&state.db, &body.project_id).await?,
        &resolved,
        true,
    )?;

    if let Some(organization) =
        oxploy_jobs::host_claim::organization_of_environment(&state.db, &environment_id).await?
    {
        let hosts = processed.iter().flat_map(|p| &p.domains).filter_map(|d| d.host.as_deref());
        for host in hosts {
            refuse_taken_host(&state.db, host, &organization).await?;
        }
    }

    // The compose holds the file this request resolved, so it is `raw` and
    // its deploy deploys that file: nothing is cloned (CMP-030).
    let mut compose = oxploy_infra::db::services::core::create_compose(
        &state.db,
        body.name.clone(),
        body.name,
        environment_id,
        resolved,
        oxploy_infra::db::entities::enums::SourceTypeCompose::Raw,
    )
    .await?;

    // Persist template-derived fields: env, icon, isolation opt-out.
    {
        use sea_orm::Set;
        let mut active: oxploy_infra::db::entities::compose::ActiveModel = compose.clone().into();
        // The values the form holds win (P17.S17): a SERVICE_* value the
        // deploy generated and the user changed arrives in `variables`, and
        // seeding the env with it is what the deploy materializes from, so
        // the changed value is the one the container gets. The template's
        // own envs come first; the request's variables override them.
        {
            let mut env_map: std::collections::BTreeMap<String, String> =
                std::collections::BTreeMap::new();
            if let Some(ref processed) = processed {
                for line in &processed.envs {
                    if let Some((k, v)) = line.split_once('=') {
                        env_map.insert(k.trim().to_owned(), v.trim().to_owned());
                    }
                }
            }
            if let Some(vars) = body.variables.as_ref() {
                for (k, v) in vars {
                    env_map.insert(k.clone(), v.clone());
                }
            }
            if !env_map.is_empty() {
                // Every value is sealed before it is stored (P15.S03).
                let text =
                    env_map.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n");
                let key = state.encryption_key.as_deref().map(Vec::as_slice);
                active.env =
                    Set(Some(oxploy_infra::db::services::env_var::seal_env_text(key, &text)?));
            }
        }
        if processed.is_some() {
            // Template `isolated` opt-out (defaults to isolated upstream).
            if let Some(isolated) = body.isolated {
                active.isolated_deployment = Set(isolated);
            }
        }
        if let Some(icon) = icon {
            active.icon = Set(Some(icon));
        }
        if resolved_server_id.is_some() {
            active.server_id = Set(resolved_server_id.clone());
        }
        compose = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    }

    // Persist domain and mount records for the processed template.
    if let Some(ref processed) = processed {
        persist_template_records(&state.db, &compose.compose_id, processed).await?;
    }

    // Create deployment record and spawn the compose deploy job. The record,
    // the running status and the job are one transaction: a job the queue
    // refuses leaves no record behind and the status as it was (JOB-022).
    {
        use sea_orm::TransactionTrait;

        let tx = state.db.begin().await?;
        // The compose was created by this request from this file, which is
        // the file its deploy deploys.
        let compose =
            &materialize_magic_variables(&tx, &state, &compose.compose_id, &compose.compose_file)
                .await?;
        let deployment = oxploy_infra::db::services::core::create_deployment(
            &tx,
            format!("template-deploy-{}", compose.app_name),
            format!(
                "{}/deployments/compose-{}/log",
                state.config.data_dir.trim_end_matches('/'),
                compose.compose_id
            ),
            None,
            Some(compose.compose_id.clone()),
        )
        .await?;

        // Update compose status to running
        use oxploy_infra::db::entities::enums::ApplicationStatus;
        let mut compose_active: oxploy_infra::db::entities::compose::ActiveModel =
            compose.clone().into();
        compose_active.compose_status = Set(ApplicationStatus::Running);
        let compose = oxploy_infra::db::services::core::update_compose(&tx, compose_active).await?;
        let _ = enqueue_compose_deploy(
            &tx,
            &state,
            &compose,
            &deployment,
            false,
            crate::routers::actor_of(&auth),
        )
        .await?;
        tx.commit().await?;

        Ok(Json(TemplateDeployment {
            compose_id: compose.compose_id.clone(),
            deployment_id: deployment.deployment_id.clone(),
            status: "running".to_owned(),
        }))
    }
}

async fn refuse_taken_host<C: sea_orm::ConnectionTrait>(
    db: &C,
    host: &str,
    organization_id: &str,
) -> Result<(), ApiError> {
    match oxploy_jobs::host_claim::host_taken(db, host, organization_id).await? {
        Some(taken) => Err(ApiError::Conflict(format!("{host}: {taken}"))),
        None => Ok(()),
    }
}

/// Persist the processed template's domains and file mounts as domain/mount
/// rows attached to the new compose.
async fn persist_template_records(
    db: &sea_orm::DatabaseConnection,
    compose_id: &str,
    processed: &oxploy_templates::processors::ProcessedTemplate,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::enums::{CertificateType, DomainType, MountType, ServiceType};
    use sea_orm::{ActiveModelTrait, Set};

    for (i, domain) in processed.domains.iter().enumerate() {
        let active = oxploy_infra::db::entities::domain::ActiveModel {
            domain_id: Set(format!("dom_{compose_id}_{i}")),
            host: Set(domain.host.clone().unwrap_or_default()),
            https: Set(true),
            port: Set(Some(i32::from(domain.port))),
            service_name: Set(Some(domain.service_name.clone())),
            path: Set(domain.path.clone()),
            domain_type: Set(Some(DomainType::Compose)),
            unique_config_key: Set(Some(i32::try_from(i + 1).unwrap_or(1))),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
            compose_id: Set(Some(compose_id.to_owned())),
            certificate_type: Set(CertificateType::None),
            strip_path: Set(false),
            enabled: Set(true),
            forward_auth_enabled: Set(false),
            ..Default::default()
        };
        active
            .insert(db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to create template domain: {e}")))?;
    }

    for (i, mount) in processed.mounts.iter().enumerate() {
        let active = oxploy_infra::db::entities::mount::ActiveModel {
            mount_id: Set(format!("mnt_{compose_id}_{i}")),
            mount_type: Set(MountType::File),
            file_path: Set(Some(mount.file_path.clone())),
            content: Set(Some(mount.content.clone())),
            service_type: Set(ServiceType::Compose),
            share_with_previews: sea_orm::Set(false),
            mount_path: Set(mount.file_path.clone()),
            compose_id: Set(Some(compose_id.to_owned())),
            ..Default::default()
        };
        active
            .insert(db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to create template mount: {e}")))?;
    }

    Ok(())
}

/// Import a compose service from external source.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ImportComposeRequest {
    pub name: String,
    pub project_id: String,
    pub compose_content: String,
    pub source_url: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/import",
    operation_id = "compose_import_compose",
    tag = "compose",
    request_body = ImportComposeRequest,
    responses((status = OK, body = TemplateDeployment)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ImportComposeRequest>,
) -> Result<Json<TemplateDeployment>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Compose)?;

    let envs =
        oxploy_infra::db::services::core::find_environments_by_project(&state.db, &body.project_id)
            .await?;
    let environment_id = envs
        .iter()
        .find(|e| e.is_default)
        .or_else(|| envs.first())
        .map(|e| e.environment_id.clone())
        .ok_or_else(|| {
            ApiError::Internal(format!("no environment found for project {}", body.project_id))
        })?;
    crate::tenancy::require_target_environment(&auth, &state.db, &environment_id, Action::Create)
        .await?;

    // The policy of the project and the validation hold before the compose
    // exists, so a refused file leaves no row behind (CMP-021).
    refuse_undeployable(
        super::compose_policy::of_project(&state.db, &body.project_id).await?,
        &body.compose_content,
        true,
    )?;

    // The compose holds the imported file, so it is `raw` and its deploy
    // deploys that file: nothing is cloned (CMP-030).
    let mut compose = oxploy_infra::db::services::core::create_compose(
        &state.db,
        body.name.clone(),
        body.name,
        environment_id,
        body.compose_content,
        oxploy_infra::db::entities::enums::SourceTypeCompose::Raw,
    )
    .await?;

    // Set source URL if provided
    if let Some(ref url) = body.source_url {
        let mut active: oxploy_infra::db::entities::compose::ActiveModel = compose.clone().into();
        active.repository = Set(Some(url.clone()));
        compose = oxploy_infra::db::services::core::update_compose(&state.db, active).await?;
    }

    // Create deployment record and spawn the compose deploy job. The record,
    // the running status and the job are one transaction: a job the queue
    // refuses leaves no record behind and the status as it was (JOB-022).
    {
        use sea_orm::TransactionTrait;

        let tx = state.db.begin().await?;
        // The compose was created by this request from this file, which is
        // the file its deploy deploys.
        let compose =
            &materialize_magic_variables(&tx, &state, &compose.compose_id, &compose.compose_file)
                .await?;
        let deployment = oxploy_infra::db::services::core::create_deployment(
            &tx,
            format!("import-deploy-{}", compose.app_name),
            format!(
                "{}/deployments/compose-{}/log",
                state.config.data_dir.trim_end_matches('/'),
                compose.compose_id
            ),
            None,
            Some(compose.compose_id.clone()),
        )
        .await?;

        use oxploy_infra::db::entities::enums::ApplicationStatus;
        let mut compose_active: oxploy_infra::db::entities::compose::ActiveModel =
            compose.clone().into();
        compose_active.compose_status = Set(ApplicationStatus::Running);
        let compose = oxploy_infra::db::services::core::update_compose(&tx, compose_active).await?;

        let _ = enqueue_compose_deploy(
            &tx,
            &state,
            &compose,
            &deployment,
            false,
            crate::routers::actor_of(&auth),
        )
        .await?;
        tx.commit().await?;

        Ok(Json(TemplateDeployment {
            compose_id: compose.compose_id.clone(),
            deployment_id: deployment.deployment_id.clone(),
            status: "running".to_owned(),
        }))
    }
}

// ---------------------------------------------------------------------------
// AI compose (compose-templates task 10)
// ---------------------------------------------------------------------------

/// `POST /compose/ai/suggest` — suggest deployment variants for a prompt.
///
/// Matches the prompt against the one catalog that `GET /compose/templates`
/// lists: the templates bundled with the binary, the local catalog and the
/// remote registry's list, fresh or cached. A prompt therefore names a
/// bundled template with no network. Each suggestion carries its `format`,
/// which `/compose/ai/deploy` takes back, so the template that was suggested
/// is the one deployed. A registry that cannot be reached is not an error
/// here: the bundled templates are still matched, and `remote` says what
/// became of the rest. (Upstream routes this
/// through a configured AI provider; the catalog matcher is the deterministic
/// fallback when no provider is configured — declared deviation.)
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AiSuggestRequest {
    pub prompt: String,
}

/// How many suggestions one prompt returns at most.
const AI_SUGGESTION_LIMIT: usize = 5;

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/ai/suggest",
    operation_id = "compose_ai_suggest",
    tag = "compose",
    request_body = AiSuggestRequest,
    responses((status = OK, body = AiSuggestResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn ai_suggest(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AiSuggestRequest>,
) -> Result<Json<AiSuggestResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;

    let (entries, remote, _has_local) = catalog_listing(&state, false).await;
    let suggestions =
        oxploy_templates::catalog::suggest(&entries, &body.prompt, AI_SUGGESTION_LIMIT);
    let suggestions = suggestions
        .into_iter()
        .map(|suggestion| AiSuggestion {
            template_id: suggestion.entry.id.clone(),
            name: suggestion.entry.name.clone(),
            description: suggestion.entry.description.clone(),
            tags: suggestion.entry.tags.clone(),
            format: suggestion.entry.format,
            score: suggestion.score,
        })
        .collect::<Vec<_>>();

    Ok(Json(AiSuggestResponse { suggestions, remote }))
}

/// `POST /compose/ai/deploy` — deploy a suggested variant.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AiDeployRequest {
    pub template_id: String,
    /// The `format` of the suggestion, as `/compose/ai/suggest` returned it,
    /// so the template that was suggested is the one deployed. Without it the
    /// registry's template is deployed, and the bundled one when the registry
    /// is unreachable or has no such template.
    pub format: Option<TemplateFormat>,
    pub name: String,
    pub project_id: String,
    #[serde(default)]
    pub variables: Option<std::collections::HashMap<String, String>>,
    pub server_ip: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/compose/ai/deploy",
    operation_id = "compose_ai_deploy",
    tag = "compose",
    request_body = AiDeployRequest,
    responses((status = OK, body = TemplateDeployment)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn ai_deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AiDeployRequest>,
) -> Result<Json<TemplateDeployment>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Compose)?;

    let inner = DeployTemplateRequest {
        name: body.name,
        project_id: body.project_id,
        template_id: Some(body.template_id),
        format: body.format,
        compose_content: None,
        variables: body.variables,
        server_ip: body.server_ip,
        environment_id: None,
        server_id: None,
        isolated: None,
    };
    deploy_template(auth, State(state), Json(inner)).await
}
#[cfg(test)]
mod tests {
    use super::*;

    fn make_compose_model() -> oxploy_infra::db::entities::compose::Model {
        use oxploy_infra::db::entities::enums::{
            ApplicationStatus, ComposeType, SourceTypeCompose,
        };
        oxploy_infra::db::entities::compose::Model {
            magic_values: None,
            compose_id: "c_1".to_string(),
            name: "My Compose".to_string(),
            app_name: "my-compose".to_string(),
            description: Some("A test compose".to_string()),
            env: None,
            compose_file: "services:\n  web:\n    image: nginx".to_string(),
            refresh_token: None,
            source_type: SourceTypeCompose::Github,
            compose_type: ComposeType::DockerCompose,
            repository: Some("repo".to_string()),
            owner: Some("org".to_string()),
            branch: Some("main".to_string()),
            auto_deploy: None,
            gitlab_project_id: None,
            gitlab_repository: None,
            gitlab_owner: None,
            gitlab_branch: None,
            gitlab_path_namespace: None,
            bitbucket_repository: None,
            bitbucket_repository_slug: None,
            bitbucket_owner: None,
            azure_project: None,
            azure_repository: None,
            azure_branch: None,
            bitbucket_branch: None,
            gitea_repository: None,
            gitea_owner: None,
            gitea_branch: None,
            custom_git_url: None,
            custom_git_branch: None,
            custom_git_ssh_key_id: None,
            command: String::new(),
            enable_submodules: false,
            compose_path: String::new(),
            suffix: String::new(),
            randomize: false,
            isolated_deployment: false,
            isolated_deployments_volume: false,
            trigger_type: None,
            compose_status: ApplicationStatus::Idle,
            environment_id: "env_1".to_string(),
            created_at: "2025-01-01".to_string(),
            updated_at: "2025-01-01".to_string(),
            watch_paths: None,
            github_id: None,
            gitlab_id: None,
            bitbucket_id: None,
            azure_devops_id: None,
            gitea_id: None,
            server_id: None,
            network_id: None,
            service_networks: None,
            icon: None,
            create_env_file: true,
            build_command: String::new(),
            raw_mode: false,
            compose_files: None,
            only_if_changed: false,
            service_hashes: None,
        }
    }

    #[test]
    fn compose_response_from_model() {
        let model = make_compose_model();
        let resp = ComposeResponse::from(model);
        assert_eq!(resp.id, "c_1");
        assert_eq!(resp.name, "My Compose");
        assert_eq!(resp.app_name, "my-compose");
        assert_eq!(resp.environment_id, "env_1");
        assert!(resp.repo_url.is_some());
        assert_eq!(resp.branch.as_deref(), Some("main"));
    }

    #[test]
    fn compose_response_no_repo_url_without_owner_and_repo() {
        let mut model = make_compose_model();
        model.owner = None;
        model.repository = None;
        let resp = ComposeResponse::from(model);
        assert!(resp.repo_url.is_none());
    }

    /// J-24 (run 6): the FE editor (`ComposeDetail.svelte`) initializes from
    /// `compose.compose_content`, which the response never carried. The raw
    /// stored `compose_file` (user-authored YAML — no resolved env/secret
    /// material) must now serialize under `compose_content`.
    #[test]
    fn compose_response_carries_compose_content_for_fe_editor() {
        let resp = ComposeResponse::from(make_compose_model());
        assert_eq!(resp.compose_content.as_deref(), Some("services:\n  web:\n    image: nginx"));
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["compose_content"], "services:\n  web:\n    image: nginx");
    }

    #[test]
    fn deploy_template_request_deserialization() {
        let json = r#"{
            "name": "wordpress",
            "project_id": "proj_1",
            "compose_content": "services:\n  wp:\n    image: wordpress",
            "variables": {"DB_PASS": "secret123"},
            "server_ip": "192.168.1.1"
        }"#;
        let req: DeployTemplateRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "wordpress");
        assert_eq!(req.project_id, "proj_1");
        assert!(req.variables.is_some());
        assert!(req.server_ip.is_some());
    }

    #[test]
    fn deploy_template_request_minimal() {
        let json = r#"{
            "name": "test",
            "project_id": "proj_1",
            "compose_content": "services: {}"
        }"#;
        let req: DeployTemplateRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "test");
        assert!(req.variables.is_none());
        assert!(req.server_ip.is_none());
    }

    #[test]
    fn import_compose_request_deserialization() {
        let json = r#"{
            "name": "imported-app",
            "project_id": "proj_1",
            "compose_content": "services:\n  web:\n    image: nginx",
            "source_url": "https://github.com/org/compose"
        }"#;
        let req: ImportComposeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "imported-app");
        assert_eq!(req.source_url.as_deref(), Some("https://github.com/org/compose"));
    }

    #[test]
    fn update_compose_request_deserialization() {
        let json = r#"{"name": "updated-name"}"#;
        let req: UpdateComposeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name.as_deref(), Some("updated-name"));
    }

    #[test]
    fn update_isolated_request_deserialization() {
        let json = r#"{"isolated_deployment": true, "isolated_deployments_volume": "my-vol"}"#;
        let req: UpdateIsolatedRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.isolated_deployment, Some(true));
        assert_eq!(req.isolated_deployments_volume.as_deref(), Some("my-vol"));
    }

    #[test]
    fn search_composes_params_has_correct_fields() {
        let json = r#"{"q": "test", "environment_id": "env1", "page": 2, "per_page": 50}"#;
        let params: SearchComposesParams = serde_json::from_str(json).unwrap();
        assert_eq!(params.q.as_deref(), Some("test"));
        assert_eq!(params.environment_id.as_deref(), Some("env1"));
        assert_eq!(params.page, 2);
        assert_eq!(params.per_page, 50);
    }

    #[test]
    fn move_compose_request_deserialization() {
        let json = r#"{"target_environment_id": "env_2"}"#;
        let req: MoveComposeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.target_environment_id, "env_2");
    }
}
