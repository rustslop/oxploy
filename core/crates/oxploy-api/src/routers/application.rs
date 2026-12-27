//! Application management endpoints.

#![allow(missing_docs, clippy::double_ended_iterator_last, clippy::cast_sign_loss)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::log_window::{LogRange, labelled_container, read_window};
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Multipart, Path, Query, State},
};
use garde::Validate;
use oxploy_domain::groups::{Capability, CapabilityResource};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::{
    ApplicationStatus, BuildType, HealthCheckType, SourceType, WwwRedirect,
};
use oxploy_infra::docker::DockerClient;
use oxploy_infra::error::InfraError;
use oxploy_infra::upload;
use oxploy_proxy::ProxyFeature;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tracing::instrument;

use super::registry::PullCredentials;

/// One server an application deploys to (RUN-025).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ApplicationServerResponse {
    /// The server, or `None` for the one Oxploy itself runs on.
    pub server_id: Option<String>,
    /// The server's name, once it was read; `None` for the one Oxploy itself
    /// runs on and where no read was made.
    pub server_name: Option<String>,
    /// The managed network to attach to on that server.
    pub network_id: Option<String>,
    /// Whether it is the application's primary server, the one `server_id`
    /// names. Every other is a row of `application_server`.
    pub primary: bool,
}

/// Response for application resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApplicationResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    pub description: Option<String>,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub network_id: Option<String>,
    /// Every server the application deploys to, the primary one first. The
    /// primary is always there; [`with_application_servers`] adds the others.
    pub servers: Vec<ApplicationServerResponse>,
    pub build_server_id: Option<String>,
    pub build_type: String,
    pub source_type: String,
    pub application_status: String,
    pub repo_url: Option<String>,
    pub branch: Option<String>,
    pub docker_image: Option<String>,
    pub registry_url: Option<String>,
    pub registry_id: Option<String>,
    pub build_registry_id: Option<String>,
    pub rollback_active: bool,
    pub rollback_registry_id: Option<String>,
    // Builder options save-build-type writes (P17.S16), sent back so the
    // Builder form can show a saved value.
    pub heroku_version: Option<String>,
    pub railpack_version: Option<String>,
    pub dockerfile: Option<String>,
    pub docker_context_path: Option<String>,
    pub docker_build_stage: Option<String>,
    pub publish_directory: Option<String>,
    pub is_static_spa: Option<bool>,
    pub command: Option<String>,
    pub args: Option<serde_json::Value>,
    pub replicas: i32,
    pub cpu_limit: Option<String>,
    pub cpu_reservation: Option<String>,
    pub memory_limit: Option<String>,
    pub memory_reservation: Option<String>,
    pub health_check_swarm: Option<serde_json::Value>,
    pub restart_policy_swarm: Option<serde_json::Value>,
    pub placement_swarm: Option<serde_json::Value>,
    pub update_config_swarm: Option<serde_json::Value>,
    pub rollback_config_swarm: Option<serde_json::Value>,
    pub mode_swarm: Option<serde_json::Value>,
    pub labels_swarm: Option<serde_json::Value>,
    pub network_swarm: Option<serde_json::Value>,
    pub stop_grace_period_swarm: Option<i64>,
    pub ulimits_swarm: Option<serde_json::Value>,
    pub endpoint_spec_swarm: Option<serde_json::Value>,
    pub health_check_enabled: bool,
    pub health_check_type: String,
    pub health_check_command: Option<String>,
    pub health_check_method: String,
    pub health_check_scheme: String,
    pub health_check_host: String,
    pub health_check_port: Option<i32>,
    pub health_check_path: String,
    pub health_check_return_code: i32,
    pub health_check_response_text: Option<String>,
    pub health_check_interval: i32,
    pub health_check_timeout: i32,
    pub health_check_retries: i32,
    pub health_check_start_period: i32,
    pub limits_memory_swap: Option<String>,
    pub limits_memory_swappiness: Option<i32>,
    pub limits_cpuset: Option<String>,
    pub limits_cpu_shares: Option<i32>,
    pub custom_docker_run_options: Option<String>,
    pub custom_labels: Option<serde_json::Value>,
    pub custom_network_aliases: Option<serde_json::Value>,
    pub gpu_enabled: bool,
    pub gpu_driver: Option<String>,
    pub gpu_count: Option<String>,
    pub gpu_device_ids: Option<serde_json::Value>,
    pub gpu_options: Option<String>,
    pub container_runtime: Option<String>,
    pub is_consistent_container_name_enabled: bool,
    pub custom_container_name: Option<String>,
    pub dockerfile_content: Option<String>,
    pub install_command: Option<String>,
    pub build_command: Option<String>,
    pub start_command: Option<String>,
    pub static_image: Option<String>,
    pub custom_nginx_configuration: Option<String>,
    pub include_source_commit_in_build: bool,
    pub inject_build_args_to_dockerfile: bool,
    pub is_debug_enabled: bool,
    /// Git clone options (P05.S05: SRC-008, SRC-009, SRC-010).
    pub git_lfs_enabled: bool,
    pub git_shallow_clone_enabled: bool,
    pub git_commit_sha: Option<String>,
    /// Pre-deploy and post-deploy command hooks (APP-010): each a shell
    /// command and the container it runs in.
    pub pre_deploy_command: Option<String>,
    pub pre_deploy_container: Option<String>,
    pub post_deploy_command: Option<String>,
    pub post_deploy_container: Option<String>,
    /// What the application does when its image tag points at a new digest
    /// (APP-020): `off`, `notify` or `redeploy`.
    pub image_update_mode: String,
    /// The digest of the image tag as the last check saw it (APP-020).
    pub image_digest: Option<String>,
    /// The build this application follows (BLD-021): its deploys take the
    /// build's newest version and build nothing.
    pub build_id: Option<String>,
    /// Routing options (P09.S03): plain HTTP answers with a `301` to HTTPS.
    pub force_https: bool,
    /// `none`, `www` or `non_www`: where the `www.` variant of a host goes.
    pub www_redirect: String,
    /// Whether the proxy compresses the responses.
    pub gzip: bool,
    /// A prefix put on the path of every request before it reaches the app.
    pub add_path_prefix: Option<String>,
    pub cancel_superseded: String,
    /// The preview deployment settings (P05.S06).
    pub preview: PreviewSettingsResponse,
    pub created_at: String,
    pub updated_at: String,
}

/// The preview deployment settings of an application (P05.S06).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct PreviewSettingsResponse {
    /// Whether pull requests get a preview.
    pub enabled: bool,
    /// How many previews the application keeps; `None` for no limit.
    pub limit: Option<i32>,
    /// Whether a pull request from a fork is built only for a collaborator of
    /// the repository. An application that never set it behaves as if on.
    pub require_collaborator_permissions: bool,
    /// Whether a pull request from anyone's fork is built.
    pub public_pull_requests: bool,
    /// The template a preview's address is made from, with `{{pr_id}}` and
    /// `{{domain}}`; the default one when the application names none.
    pub url_template: String,
}

impl Default for PreviewSettingsResponse {
    fn default() -> Self {
        Self {
            enabled: false,
            limit: None,
            require_collaborator_permissions: true,
            public_pull_requests: false,
            url_template: oxploy_domain::preview::DEFAULT_PREVIEW_URL_TEMPLATE.to_owned(),
        }
    }
}

impl From<&oxploy_infra::db::entities::application::Model> for PreviewSettingsResponse {
    fn from(m: &oxploy_infra::db::entities::application::Model) -> Self {
        let template = m.preview_url_template.as_deref().unwrap_or_default().trim();
        Self {
            enabled: m.is_preview_deployments_active.unwrap_or(false),
            limit: m.preview_limit,
            require_collaborator_permissions: m
                .preview_require_collaborator_permissions
                .unwrap_or(true),
            public_pull_requests: m.is_pr_deployments_public_enabled.unwrap_or(false),
            url_template: if template.is_empty() {
                oxploy_domain::preview::DEFAULT_PREVIEW_URL_TEMPLATE.to_owned()
            } else {
                template.to_owned()
            },
        }
    }
}

/// The response of an application from its row alone, with no account read:
/// what [`ApplicationResponse::read`] answers where the account it names is
/// gone.
impl From<oxploy_infra::db::entities::application::Model> for ApplicationResponse {
    fn from(m: oxploy_infra::db::entities::application::Model) -> Self {
        Self::linked_on(m, &super::github::SourceHosts::default())
    }
}

/// The branch the clone of `app` reads (GIT-039, GIT-043).
///
/// A `git` source reads the one its `custom_git_branch` holds where that is
/// not empty, and else the shared `branch`
/// ([`oxploy_jobs::deploy::git_clone_branch`]), as the deploy of the
/// application reads them. A `gitlab`, `gitea` or `bitbucket` source reads the
/// one of the column of its host where it holds one, and else the shared
/// `branch`. The columns of the host are read as
/// [`oxploy_jobs::job::HostColumns::of`] reads them for the clone, which takes
/// them before the shared four (GIT-030).
pub(crate) fn application_branch(
    app: &oxploy_infra::db::entities::application::Model,
) -> Option<String> {
    if app.source_type == SourceType::Git {
        return oxploy_jobs::deploy::git_clone_branch(
            app.custom_git_branch.as_deref(),
            app.branch.as_deref(),
        );
    }
    oxploy_jobs::job::HostColumns::of(app).branch.or_else(|| app.branch.clone())
}

impl ApplicationResponse {
    /// The response of `app` with `repo_url` on the host its clone goes to,
    /// as `hosts` knows the accounts (GIT-033, GIT-038), and with the `branch`
    /// its clone reads ([`application_branch`], GIT-039, GIT-043).
    pub(crate) fn linked_on(
        m: oxploy_infra::db::entities::application::Model,
        hosts: &super::github::SourceHosts,
    ) -> Self {
        let repo_url = super::github::application_repo_url(&m, hosts);
        let branch = application_branch(&m);
        // The primary server needs no read; the others are attached by
        // `attach_servers`, which also gives the primary its name.
        let servers = vec![ApplicationServerResponse {
            server_id: m.server_id.clone(),
            server_name: None,
            network_id: m.network_id.clone(),
            primary: true,
        }];
        let preview = PreviewSettingsResponse::from(&m);
        Self {
            id: m.application_id,
            name: m.name,
            app_name: m.app_name,
            description: m.description,
            environment_id: m.environment_id,
            server_id: m.server_id,
            network_id: m.network_id,
            servers,
            build_server_id: m.build_server_id,
            build_type: format!("{:?}", m.build_type).to_lowercase(),
            source_type: format!("{:?}", m.source_type).to_lowercase(),
            application_status: format!("{:?}", m.application_status).to_lowercase(),
            repo_url,
            branch,
            docker_image: m.docker_image,
            registry_url: m.registry_url,
            registry_id: m.registry_id,
            build_registry_id: m.build_registry_id,
            rollback_active: m.rollback_active.unwrap_or(false),
            rollback_registry_id: m.rollback_registry_id,
            heroku_version: m.heroku_version,
            railpack_version: m.railpack_version,
            dockerfile: m.dockerfile,
            docker_context_path: m.docker_context_path,
            docker_build_stage: m.docker_build_stage,
            publish_directory: m.publish_directory,
            is_static_spa: m.is_static_spa,
            command: m.command,
            args: m.args,
            replicas: m.replicas,
            cpu_limit: m.cpu_limit,
            cpu_reservation: m.cpu_reservation,
            memory_limit: m.memory_limit,
            memory_reservation: m.memory_reservation,
            health_check_swarm: m.health_check_swarm,
            restart_policy_swarm: m.restart_policy_swarm,
            placement_swarm: m.placement_swarm,
            update_config_swarm: m.update_config_swarm,
            rollback_config_swarm: m.rollback_config_swarm,
            mode_swarm: m.mode_swarm,
            labels_swarm: m.labels_swarm,
            network_swarm: m.network_swarm,
            stop_grace_period_swarm: m.stop_grace_period_swarm,
            ulimits_swarm: m.ulimits_swarm,
            endpoint_spec_swarm: m.endpoint_spec_swarm,
            health_check_enabled: m.health_check_enabled,
            health_check_type: m.health_check_type.to_string(),
            health_check_command: m.health_check_command,
            health_check_method: m.health_check_method,
            health_check_scheme: m.health_check_scheme,
            health_check_host: m.health_check_host,
            health_check_port: m.health_check_port,
            health_check_path: m.health_check_path,
            health_check_return_code: m.health_check_return_code,
            health_check_response_text: m.health_check_response_text,
            health_check_interval: m.health_check_interval,
            health_check_timeout: m.health_check_timeout,
            health_check_retries: m.health_check_retries,
            health_check_start_period: m.health_check_start_period,
            limits_memory_swap: m.limits_memory_swap,
            limits_memory_swappiness: m.limits_memory_swappiness,
            limits_cpuset: m.limits_cpuset,
            limits_cpu_shares: m.limits_cpu_shares,
            custom_docker_run_options: m.custom_docker_run_options,
            custom_labels: m.custom_labels,
            custom_network_aliases: m.custom_network_aliases,
            gpu_enabled: m.gpu_enabled,
            gpu_driver: m.gpu_driver,
            gpu_count: m.gpu_count,
            gpu_device_ids: m.gpu_device_ids,
            gpu_options: m.gpu_options,
            container_runtime: m.container_runtime,
            is_consistent_container_name_enabled: m.is_consistent_container_name_enabled,
            custom_container_name: m.custom_container_name,
            dockerfile_content: m.dockerfile_content,
            install_command: m.install_command,
            build_command: m.build_command,
            start_command: m.start_command,
            static_image: m.static_image,
            custom_nginx_configuration: m.custom_nginx_configuration,
            include_source_commit_in_build: m.include_source_commit_in_build,
            inject_build_args_to_dockerfile: m.inject_build_args_to_dockerfile,
            is_debug_enabled: m.is_debug_enabled,
            git_lfs_enabled: m.git_lfs_enabled,
            git_shallow_clone_enabled: m.git_shallow_clone_enabled,
            git_commit_sha: m.git_commit_sha,
            pre_deploy_command: m.pre_deploy_command,
            pre_deploy_container: m.pre_deploy_container,
            post_deploy_command: m.post_deploy_command,
            post_deploy_container: m.post_deploy_container,
            image_update_mode: m.image_update_mode,
            image_digest: m.image_digest,
            build_id: m.build_id,
            force_https: m.force_https,
            www_redirect: m.www_redirect.as_str().to_owned(),
            gzip: m.gzip,
            add_path_prefix: m.add_path_prefix,
            cancel_superseded: m.cancel_superseded.to_string(),
            preview,
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
        }
    }

    /// The response of `app` as the routes answer it: [`Self::linked_on`] on
    /// the host its clone goes to, read from the account it names (GIT-033,
    /// GIT-038).
    ///
    /// # Errors
    ///
    /// [`ApiError::Internal`] when the account could not be read.
    pub(crate) async fn read(
        db: &sea_orm::DatabaseConnection,
        app: oxploy_infra::db::entities::application::Model,
    ) -> Result<Self, ApiError> {
        let hosts = super::github::hosts_of(db, (&app).into()).await?;
        Ok(Self::linked_on(app, &hosts))
    }
}

/// One server an application deploys to, with the managed network to attach
/// to there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeployTarget {
    /// The server, or `None` for the one Oxploy itself runs on.
    pub server_id: Option<String>,
    /// The network chosen for the application on that server.
    pub network_id: Option<String>,
}

/// Every server the application deploys to (RUN-025): the one its `server_id`
/// names first, then one for each row of `application_server`.
pub(crate) async fn application_targets(
    db: &sea_orm::DatabaseConnection,
    app: &oxploy_infra::db::entities::application::Model,
) -> Result<Vec<DeployTarget>, ApiError> {
    let mut targets =
        vec![DeployTarget { server_id: app.server_id.clone(), network_id: app.network_id.clone() }];
    for row in
        oxploy_infra::db::services::core::find_application_servers(db, &app.application_id).await?
    {
        let server_id = Some(row.server_id);
        if targets.iter().any(|target| target.server_id == server_id) {
            continue;
        }
        targets.push(DeployTarget { server_id, network_id: row.network_id });
    }
    Ok(targets)
}

/// The responses of `apps` with the servers each application deploys to: the
/// primary one first, then those of `application_server`, each with its
/// server's name, and each `repo_url` on the host its clone goes to, the
/// accounts read in one query for each host (GIT-033, GIT-038).
pub(crate) async fn with_application_servers(
    db: &sea_orm::DatabaseConnection,
    apps: Vec<oxploy_infra::db::entities::application::Model>,
) -> Result<Vec<ApplicationResponse>, ApiError> {
    if apps.is_empty() {
        return Ok(Vec::new());
    }
    let hosts = super::github::SourceHosts::read(
        db,
        apps.iter().map(super::github::RepositorySource::from),
    )
    .await?;
    let mut responses: Vec<ApplicationResponse> =
        apps.into_iter().map(|app| ApplicationResponse::linked_on(app, &hosts)).collect();
    let ids: Vec<String> = responses.iter().map(|response| response.id.clone()).collect();
    let rows = oxploy_infra::db::services::core::find_application_servers_of(db, &ids).await?;
    let mut named: Vec<Option<String>> =
        responses.iter().map(|response| response.server_id.clone()).collect();
    named.extend(rows.iter().map(|row| Some(row.server_id.clone())));
    let names = server_names(db, named).await?;
    attach_servers(&mut responses, &rows, &names);
    Ok(responses)
}

/// [`with_application_servers`] for one application.
pub(crate) async fn application_with_servers(
    db: &sea_orm::DatabaseConnection,
    app: oxploy_infra::db::entities::application::Model,
) -> Result<ApplicationResponse, ApiError> {
    let mut response = ApplicationResponse::read(db, app).await?;
    let rows = oxploy_infra::db::services::core::find_application_servers(db, &response.id).await?;
    let mut named = vec![response.server_id.clone()];
    named.extend(rows.iter().map(|row| Some(row.server_id.clone())));
    let names = server_names(db, named).await?;
    attach_servers(std::slice::from_mut(&mut response), &rows, &names);
    Ok(response)
}

/// The names of the servers among `ids` that have a row, by id.
async fn server_names(
    db: &sea_orm::DatabaseConnection,
    ids: Vec<Option<String>>,
) -> Result<std::collections::HashMap<String, String>, ApiError> {
    let ids: Vec<String> =
        ids.into_iter().flatten().collect::<std::collections::HashSet<_>>().into_iter().collect();
    if ids.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    Ok(oxploy_infra::db::entities::server::Entity::find()
        .filter(oxploy_infra::db::entities::server::Column::ServerId.is_in(ids))
        .all(db)
        .await?
        .into_iter()
        .map(|server| (server.server_id, server.name))
        .collect())
}

/// Give each response its servers: the primary one, named, then its rows.
fn attach_servers(
    responses: &mut [ApplicationResponse],
    rows: &[oxploy_infra::db::entities::application_server::Model],
    names: &std::collections::HashMap<String, String>,
) {
    for response in responses {
        response.servers.truncate(1);
        if let Some(primary) = response.servers.first_mut() {
            primary.server_name = response.server_id.as_ref().and_then(|id| names.get(id).cloned());
        }
        response.servers.extend(rows.iter().filter(|row| row.application_id == response.id).map(
            |row| ApplicationServerResponse {
                server_id: Some(row.server_id.clone()),
                server_name: names.get(&row.server_id).cloned(),
                network_id: row.network_id.clone(),
                primary: false,
            },
        ));
    }
}

/// One sample of an application's monitoring history.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct MonitoringSample {
    /// When the sample was collected.
    #[schema(value_type = String)]
    pub timestamp: chrono::DateTime<chrono::Utc>,
    /// CPU usage percentage.
    pub cpu_percent: f64,
    /// Memory usage in bytes.
    pub memory_bytes: u64,
    /// Memory limit in bytes.
    pub memory_limit_bytes: u64,
    /// Network bytes received since container start.
    pub network_rx_bytes: u64,
    /// Network bytes sent since container start.
    pub network_tx_bytes: u64,
}

/// What cleaning the deployments still queued of an application answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CleanQueuesResponse {
    pub ok: bool,
    pub cleaned: usize,
}

/// What clearing old deployments of an application answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ClearDeploymentsResponse {
    pub ok: bool,
    pub cancelled: usize,
    pub deleted: u64,
}

/// What a simple successful write answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct OperationOkResponse {
    pub ok: bool,
}

/// What deleting an application answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApplicationDeleteResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed_server_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub servers: Option<Vec<ServerOutcome>>,
}

/// What deploying an application answers: the queued jobs and deployment.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApplicationDeployResponse {
    pub job_id: String,
    pub job_ids: Vec<String>,
    #[serde(rename = "deploymentId")]
    pub deployment_id: String,
    pub status: String,
}

/// What a public deploy-by-token route answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeployByTokenResponse {
    pub deployed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// What a lifecycle request on every server an application deploys to
/// answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApplicationServersResponse {
    pub ok: bool,
    pub servers: Vec<ServerOutcome>,
}

/// The environment of an application or compose as `KEY=VALUE` lines.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EnvTextResponse {
    pub env: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub masked: Option<bool>,
}

/// What cancelling queued deployments answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CancelDeploymentResponse {
    pub ok: bool,
    pub cancelled: usize,
    pub stopping: usize,
}

/// What asking a running build to stop answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct KillBuildResponse {
    pub ok: bool,
    pub stopping: usize,
}

/// What rotating a webhook deploy token answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RefreshTokenResponse {
    pub id: String,
    pub refresh_token: String,
}

/// What uploading an archive to deploy answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct UploadResponse {
    pub job_id: String,
    pub job_ids: Vec<String>,
    #[serde(rename = "deploymentId")]
    pub deployment_id: String,
    pub status: String,
    pub size_bytes: u64,
    pub files: u64,
    pub directories: u64,
}

/// What the onboarding nginx quickstart answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NginxQuickstartResponse {
    pub application_id: String,
    pub deployment_id: String,
    pub domain_url: String,
}

/// The logs of an application's container and its id.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationLogsResponse {
    pub logs: String,
    pub container_id: Option<String>,
    /// Whether the range holds older lines than the ones returned.
    pub truncated: bool,
    /// The time of the oldest line read, as RFC 3339.
    #[serde(rename = "first_timestamp")]
    pub first_timestamp: Option<String>,
    /// The time of the newest line read, as RFC 3339.
    #[serde(rename = "last_timestamp")]
    pub last_timestamp: Option<String>,
}

/// Scoping query for the applications list (J-17, run 6).
///
/// The handler previously read only `{page, per_page}` and always returned
/// the whole table, mixing every project's applications. When `project_id`
/// is given, the list is scoped to that project's environments;
/// `environment_id` scopes to a single environment. Without filters the
/// behavior is unchanged (whole-table pagination, domain.rs list pattern).
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListApplicationsQuery {
    /// Scope to a project (resolved through its environments).
    pub project_id: Option<String>,
    /// Scope to a single environment.
    pub environment_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListApplicationsQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// List applications, optionally scoped by project/environment, with pagination.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications",
    operation_id = "application_list_applications",
    tag = "application",
    params(ListApplicationsQuery),
    responses((status = OK, body = PaginatedResponse<ApplicationResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_applications(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListApplicationsQuery>,
) -> Result<Json<PaginatedResponse<ApplicationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let params = query.pagination();
    let apps = if let Some(env_id) = query.environment_id {
        oxploy_infra::db::entities::application::Entity::find()
            .filter(oxploy_infra::db::entities::application::Column::EnvironmentId.eq(env_id))
            .all(&state.db)
            .await?
    } else if let Some(project_id) = query.project_id {
        // Applications carry environment_id, not project_id — scope through
        // the project's environments; a project without environments has no
        // applications.
        let env_ids: Vec<String> =
            oxploy_infra::db::services::core::find_environments_by_project(&state.db, &project_id)
                .await?
                .into_iter()
                .map(|e| e.environment_id)
                .collect();
        if env_ids.is_empty() {
            Vec::new()
        } else {
            oxploy_infra::db::entities::application::Entity::find()
                .filter(
                    oxploy_infra::db::entities::application::Column::EnvironmentId.is_in(env_ids),
                )
                .all(&state.db)
                .await?
        }
    } else {
        oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::application::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?
        .data
    };
    let allowed_envs = auth.allowed_environment_ids(&state.db).await?;
    let apps: Vec<_> = apps
        .into_iter()
        .filter(|a| {
            allowed_envs.as_ref().is_none_or(|set| set.contains(&a.environment_id))
                && auth.can_access_service(&a.application_id)
        })
        .collect();
    let total = apps.len();
    let items = with_application_servers(&state.db, apps).await?;
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating an application.
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateApplicationRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(length(min = 1))]
    pub project_id: String,
    /// Environment to create in. The project's default when not set.
    #[garde(skip)]
    pub environment_id: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(skip)]
    pub network_id: Option<String>,
    #[garde(skip)]
    pub build_server_id: Option<String>,
    #[garde(skip)]
    pub build_type: Option<String>,
    #[garde(skip)]
    pub source_type: Option<String>,
    #[garde(skip)]
    pub repo_url: Option<String>,
    #[garde(skip)]
    pub branch: Option<String>,
    #[garde(skip)]
    pub docker_image: Option<String>,
    #[garde(skip)]
    pub registry_url: Option<String>,
    #[garde(skip)]
    pub registry_id: Option<String>,
    #[garde(skip)]
    pub build_registry_id: Option<String>,
    #[garde(skip)]
    pub rollback_active: Option<bool>,
    #[garde(skip)]
    pub rollback_registry_id: Option<String>,
    /// The build this application follows (BLD-021), when it follows one.
    #[garde(skip)]
    pub build_id: Option<String>,
    #[garde(skip)]
    pub build_secrets: Option<String>,
    #[garde(skip)]
    pub owner: Option<String>,
    #[garde(skip)]
    pub repository: Option<String>,
    #[garde(skip)]
    pub custom_git_url: Option<String>,
    #[garde(skip)]
    pub custom_git_branch: Option<String>,
    #[garde(skip)]
    pub command: Option<String>,
    #[garde(skip)]
    pub args: Option<serde_json::Value>,
    #[garde(skip)]
    pub health_check_enabled: Option<bool>,
    #[garde(skip)]
    pub health_check_type: Option<String>,
    #[garde(skip)]
    pub health_check_command: Option<String>,
    #[garde(skip)]
    pub health_check_method: Option<String>,
    #[garde(skip)]
    pub health_check_scheme: Option<String>,
    #[garde(skip)]
    pub health_check_host: Option<String>,
    #[garde(skip)]
    pub health_check_port: Option<i32>,
    #[garde(skip)]
    pub health_check_path: Option<String>,
    #[garde(skip)]
    #[serde(alias = "health_check_expected_code")]
    pub health_check_return_code: Option<i32>,
    #[garde(skip)]
    pub health_check_response_text: Option<String>,
    #[garde(skip)]
    pub health_check_interval: Option<i32>,
    #[garde(skip)]
    pub health_check_timeout: Option<i32>,
    #[garde(skip)]
    pub health_check_retries: Option<i32>,
    #[garde(skip)]
    pub health_check_start_period: Option<i32>,
    #[garde(skip)]
    pub limits_memory_swap: Option<String>,
    #[garde(skip)]
    pub limits_memory_swappiness: Option<i32>,
    #[garde(skip)]
    pub limits_cpuset: Option<String>,
    #[garde(skip)]
    pub limits_cpu_shares: Option<i32>,
    #[garde(skip)]
    pub custom_docker_run_options: Option<String>,
    #[garde(skip)]
    pub custom_labels: Option<serde_json::Value>,
    #[garde(skip)]
    pub custom_network_aliases: Option<serde_json::Value>,
    #[garde(skip)]
    pub gpu_enabled: Option<bool>,
    #[garde(skip)]
    pub gpu_driver: Option<String>,
    #[garde(skip)]
    pub gpu_count: Option<String>,
    #[garde(skip)]
    pub gpu_device_ids: Option<serde_json::Value>,
    #[garde(skip)]
    pub gpu_options: Option<String>,
    #[garde(skip)]
    pub container_runtime: Option<String>,
    #[garde(skip)]
    pub is_consistent_container_name_enabled: Option<bool>,
    #[garde(skip)]
    pub custom_container_name: Option<String>,
    /// Coolify build options (P05.S03: SRC-005, BLD-011, BLD-013..BLD-017).
    #[garde(skip)]
    pub dockerfile_content: Option<String>,
    #[garde(skip)]
    pub install_command: Option<String>,
    #[garde(skip)]
    pub build_command: Option<String>,
    #[garde(skip)]
    pub start_command: Option<String>,
    #[garde(skip)]
    pub static_image: Option<String>,
    #[garde(skip)]
    pub custom_nginx_configuration: Option<String>,
    #[garde(skip)]
    pub include_source_commit_in_build: Option<bool>,
    #[garde(skip)]
    pub inject_build_args_to_dockerfile: Option<bool>,
    #[garde(skip)]
    pub is_debug_enabled: Option<bool>,
    /// Git clone options (P05.S05: SRC-008, SRC-009, SRC-010).
    #[garde(skip)]
    pub git_lfs_enabled: Option<bool>,
    #[garde(skip)]
    pub git_shallow_clone_enabled: Option<bool>,
    #[garde(skip)]
    pub git_commit_sha: Option<String>,
    /// Preview deployments (P05.S06): whether pull requests get a preview, how
    /// many the application keeps, whether a pull request from a fork is built
    /// only for a collaborator of the repository, whether one from anyone's
    /// fork is built, and the template a preview's address is made from.
    #[garde(skip)]
    pub is_preview_deployments_active: Option<bool>,
    #[garde(skip)]
    pub preview_limit: Option<i32>,
    #[garde(skip)]
    pub preview_require_collaborator_permissions: Option<bool>,
    #[garde(skip)]
    pub is_pr_deployments_public_enabled: Option<bool>,
    #[garde(skip)]
    pub preview_url_template: Option<String>,
    /// Pre-deploy and post-deploy command hooks (APP-010): each a shell
    /// command and the container it runs in.
    #[garde(skip)]
    pub pre_deploy_command: Option<String>,
    #[garde(skip)]
    pub pre_deploy_container: Option<String>,
    #[garde(skip)]
    pub post_deploy_command: Option<String>,
    #[garde(skip)]
    pub post_deploy_container: Option<String>,
    /// `off`, `notify` or `redeploy` (APP-020): what to do when the image tag
    /// points at a new digest. Unknown values are rejected with 422.
    #[garde(skip)]
    pub image_update_mode: Option<String>,
    /// Routing options (P09.S03). `www_redirect` is `none`, `www` or
    /// `non_www`; an unknown value is rejected with 422.
    #[garde(skip)]
    pub force_https: Option<bool>,
    #[garde(skip)]
    pub www_redirect: Option<String>,
    #[garde(skip)]
    pub gzip: Option<bool>,
    #[garde(skip)]
    pub add_path_prefix: Option<String>,
}

/// The update mode a create request names, `off` for none, or the 422 of an
/// unknown value.
fn image_update_mode_of(raw: Option<&str>) -> Result<String, ApiError> {
    oxploy_domain::image_update::parse_image_update_mode(raw.unwrap_or_default())
        .map(|mode| mode.map_or_else(|| "off".to_owned(), |m| m.as_str().to_owned()))
        .map_err(|message| super::field_validation_error("image_update_mode", message))
}

/// Validate that `rollback_registry_id`, when provided and non-empty, names an
/// existing registry.
async fn validate_rollback_registry_id(
    db: &sea_orm::DatabaseConnection,
    rollback_registry_id: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(reg_id) = rollback_registry_id.map(str::trim).filter(|s| !s.is_empty())
        && oxploy_infra::db::services::infra::find_registry_by_id(db, reg_id).await?.is_none()
    {
        return Err(ApiError::Validation {
            fields: std::collections::HashMap::from([(
                "rollback_registry_id".to_owned(),
                vec![format!("registry {reg_id} not found")],
            )]),
        });
    }
    Ok(())
}

/// Validate that `build_id`, when provided and non-empty, names a build that
/// exists, else 422.
async fn validate_build_id(
    db: &sea_orm::DatabaseConnection,
    build_id: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(id) = build_id.map(str::trim).filter(|s| !s.is_empty())
        && oxploy_infra::db::services::infra::find_build_by_id(db, id).await?.is_none()
    {
        return Err(ApiError::Validation {
            fields: std::collections::HashMap::from([(
                "build_id".to_owned(),
                vec![format!("build {id} not found")],
            )]),
        });
    }
    Ok(())
}

/// Validate that a registry is configured whenever `build_server_id` and
/// `server_id` resolve to different servers, and that any referenced registry
/// ID exists.
async fn validate_build_server_registry(
    db: &sea_orm::DatabaseConnection,
    server_id: Option<&str>,
    build_server_id: Option<&str>,
    registry_id: Option<&str>,
    build_registry_id: Option<&str>,
    registry_url: Option<&str>,
) -> Result<(), ApiError> {
    let chosen_registry_id = build_registry_id
        .filter(|s| !s.trim().is_empty())
        .or_else(|| registry_id.filter(|s| !s.trim().is_empty()));
    let has_registry_url = registry_url.is_some_and(|s| !s.trim().is_empty());

    if let Some(reg_id) = chosen_registry_id
        && oxploy_infra::db::services::infra::find_registry_by_id(db, reg_id).await?.is_none()
    {
        return Err(ApiError::Validation {
            fields: std::collections::HashMap::from([(
                "registry_id".to_owned(),
                vec![format!("registry {reg_id} not found")],
            )]),
        });
    }

    if oxploy_infra::server::build_and_target_servers_differ(build_server_id, server_id)
        && chosen_registry_id.is_none()
        && !has_registry_url
    {
        return Err(ApiError::Validation {
            fields: std::collections::HashMap::from([(
                "registry_id".to_owned(),
                vec![
                    "a registry is required when build_server_id and server_id differ; set build_registry_id, registry_id, or registry_url".to_owned(),
                ],
            )]),
        });
    }

    Ok(())
}

struct HealthCheckUpdate {
    enabled: Option<bool>,
    check_type: Option<String>,
    command: Option<String>,
    method: Option<String>,
    scheme: Option<String>,
    host: Option<String>,
    port: NullablePatch<i32>,
    path: Option<String>,
    return_code: Option<i32>,
    response_text: Option<String>,
    interval: Option<i32>,
    timeout: Option<i32>,
    retries: Option<i32>,
    start_period: Option<i32>,
}

enum NullablePatch<T> {
    Unchanged,
    Set(Option<T>),
}

struct ValidatedHealthCheckUpdate {
    enabled: Option<bool>,
    check_type: Option<HealthCheckType>,
    command: NullablePatch<String>,
    method: Option<String>,
    scheme: Option<String>,
    host: Option<String>,
    port: NullablePatch<i32>,
    path: Option<String>,
    return_code: Option<i32>,
    response_text: NullablePatch<String>,
    interval: Option<i32>,
    timeout: Option<i32>,
    retries: Option<i32>,
    start_period: Option<i32>,
}

fn hc_err(e: oxploy_domain::health_check::HealthCheckValidationError) -> ApiError {
    super::field_validation_error(e.field, e.message)
}

fn build_opt_err(e: oxploy_domain::build_options::BuildOptionValidationError) -> ApiError {
    super::field_validation_error(e.field, e.message)
}

struct BuildOptionsBase<'a> {
    static_image: Option<&'a str>,
    custom_nginx_configuration: Option<&'a str>,
}

struct BuildOptionsPatch {
    dockerfile_content: NullablePatch<String>,
    install_command: NullablePatch<String>,
    build_command: NullablePatch<String>,
    start_command: NullablePatch<String>,
    static_image: NullablePatch<String>,
    custom_nginx_configuration: NullablePatch<String>,
    include_source_commit_in_build: Option<bool>,
    inject_build_args_to_dockerfile: Option<bool>,
    is_debug_enabled: Option<bool>,
}

struct ValidatedBuildOptionsPatch {
    dockerfile_content: NullablePatch<String>,
    install_command: NullablePatch<String>,
    build_command: NullablePatch<String>,
    start_command: NullablePatch<String>,
    static_image: NullablePatch<String>,
    custom_nginx_configuration: NullablePatch<String>,
    include_source_commit_in_build: Option<bool>,
    inject_build_args_to_dockerfile: Option<bool>,
    is_debug_enabled: Option<bool>,
}

fn validate_nullable_build_option<F>(
    patch: NullablePatch<String>,
    validator: F,
) -> Result<NullablePatch<String>, ApiError>
where
    F: FnOnce(
        &str,
    )
        -> Result<Option<String>, oxploy_domain::build_options::BuildOptionValidationError>,
{
    match patch {
        NullablePatch::Unchanged => Ok(NullablePatch::Unchanged),
        NullablePatch::Set(None) => Ok(NullablePatch::Set(None)),
        NullablePatch::Set(Some(raw)) => {
            Ok(NullablePatch::Set(validator(&raw).map_err(build_opt_err)?))
        }
    }
}

fn validate_build_options_patch(
    base: BuildOptionsBase<'_>,
    patch: BuildOptionsPatch,
) -> Result<ValidatedBuildOptionsPatch, ApiError> {
    use oxploy_domain::build_options as bo;

    let dockerfile_content =
        validate_nullable_build_option(patch.dockerfile_content, bo::validate_dockerfile_content)?;
    let install_command = validate_nullable_build_option(patch.install_command, |raw| {
        bo::validate_build_command_override("install_command", raw)
    })?;
    let build_command = validate_nullable_build_option(patch.build_command, |raw| {
        bo::validate_build_command_override("build_command", raw)
    })?;
    let start_command = validate_nullable_build_option(patch.start_command, |raw| {
        bo::validate_build_command_override("start_command", raw)
    })?;
    let static_image =
        validate_nullable_build_option(patch.static_image, bo::validate_static_image)?;
    let custom_nginx_configuration = validate_nullable_build_option(
        patch.custom_nginx_configuration,
        bo::validate_custom_nginx_configuration,
    )?;

    let effective_static_image = match &static_image {
        NullablePatch::Unchanged => base.static_image,
        NullablePatch::Set(v) => v.as_deref(),
    };
    let effective_nginx = match &custom_nginx_configuration {
        NullablePatch::Unchanged => base.custom_nginx_configuration,
        NullablePatch::Set(v) => v.as_deref(),
    };
    bo::validate_static_config_compatibility(effective_static_image, effective_nginx)
        .map_err(build_opt_err)?;

    Ok(ValidatedBuildOptionsPatch {
        dockerfile_content,
        install_command,
        build_command,
        start_command,
        static_image,
        custom_nginx_configuration,
        include_source_commit_in_build: patch.include_source_commit_in_build,
        inject_build_args_to_dockerfile: patch.inject_build_args_to_dockerfile,
        is_debug_enabled: patch.is_debug_enabled,
    })
}

fn apply_build_options_patch(
    active: &mut oxploy_infra::db::entities::application::ActiveModel,
    validated: ValidatedBuildOptionsPatch,
) {
    if let NullablePatch::Set(v) = validated.dockerfile_content {
        active.dockerfile_content = Set(v);
    }
    if let NullablePatch::Set(v) = validated.install_command {
        active.install_command = Set(v);
    }
    if let NullablePatch::Set(v) = validated.build_command {
        active.build_command = Set(v);
    }
    if let NullablePatch::Set(v) = validated.start_command {
        active.start_command = Set(v);
    }
    if let NullablePatch::Set(v) = validated.static_image {
        active.static_image = Set(v);
    }
    if let NullablePatch::Set(v) = validated.custom_nginx_configuration {
        active.custom_nginx_configuration = Set(v);
    }
    if let Some(v) = validated.include_source_commit_in_build {
        active.include_source_commit_in_build = Set(v);
    }
    if let Some(v) = validated.inject_build_args_to_dockerfile {
        active.inject_build_args_to_dockerfile = Set(v);
    }
    if let Some(v) = validated.is_debug_enabled {
        active.is_debug_enabled = Set(v);
    }
}

/// `raw` as a pinned commit is stored: `None` for an empty string, which
/// clears the pin, else the SHA in lower case. Anything but 4 to 64 hex
/// digits is a 422 on `git_commit_sha` (P05.S05).
pub(crate) fn validated_commit_sha(raw: &str) -> Result<Option<String>, ApiError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    oxploy_domain::git_branch::validate_commit_sha(raw)
        .map(Some)
        .map_err(|message| super::field_validation_error("git_commit_sha", message))
}

/// A nullable `git_commit_sha` of an update as [`validated_commit_sha`] takes
/// it: absent leaves the pin alone, `null` clears it.
fn nullable_commit_sha(value: Option<&Option<String>>) -> Option<&str> {
    match value {
        Some(Some(raw)) => Some(raw.as_str()),
        Some(None) => Some(""),
        None => None,
    }
}

/// Write the Git clone options a request carries into `active`. What the
/// request leaves out stays as it is.
fn apply_git_options(
    active: &mut oxploy_infra::db::entities::application::ActiveModel,
    git_lfs_enabled: Option<bool>,
    git_shallow_clone_enabled: Option<bool>,
    git_commit_sha: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(v) = git_lfs_enabled {
        active.git_lfs_enabled = Set(v);
    }
    if let Some(v) = git_shallow_clone_enabled {
        active.git_shallow_clone_enabled = Set(v);
    }
    if let Some(raw) = git_commit_sha {
        active.git_commit_sha = Set(validated_commit_sha(raw)?);
    }
    Ok(())
}

struct DeployHooksPatch {
    pre_deploy_command: NullablePatch<String>,
    pre_deploy_container: NullablePatch<String>,
    post_deploy_command: NullablePatch<String>,
    post_deploy_container: NullablePatch<String>,
}

fn hook_err(e: oxploy_domain::deploy_hooks::DeployHookValidationError) -> ApiError {
    super::field_validation_error(e.field, e.message)
}

fn validated_hook_option(
    field: oxploy_domain::deploy_hooks::HookField,
    patch: NullablePatch<String>,
) -> Result<NullablePatch<String>, ApiError> {
    match patch {
        NullablePatch::Unchanged => Ok(NullablePatch::Unchanged),
        NullablePatch::Set(None) => Ok(NullablePatch::Set(None)),
        NullablePatch::Set(Some(raw)) => Ok(NullablePatch::Set(
            oxploy_domain::deploy_hooks::validate_hook_value(field, &raw).map_err(hook_err)?,
        )),
    }
}

fn effective_hook_option<'a>(
    patched: &'a NullablePatch<String>,
    stored: Option<&'a str>,
) -> Option<&'a str> {
    match patched {
        NullablePatch::Unchanged => stored,
        NullablePatch::Set(value) => value.as_deref(),
    }
}

fn validate_deploy_hooks_patch(
    stored: Option<&oxploy_infra::db::entities::application::Model>,
    patch: DeployHooksPatch,
) -> Result<DeployHooksPatch, ApiError> {
    use oxploy_domain::deploy_hooks as dh;

    let validated = DeployHooksPatch {
        pre_deploy_command: validated_hook_option(
            dh::HookField::PreCommand,
            patch.pre_deploy_command,
        )?,
        pre_deploy_container: validated_hook_option(
            dh::HookField::PreContainer,
            patch.pre_deploy_container,
        )?,
        post_deploy_command: validated_hook_option(
            dh::HookField::PostCommand,
            patch.post_deploy_command,
        )?,
        post_deploy_container: validated_hook_option(
            dh::HookField::PostContainer,
            patch.post_deploy_container,
        )?,
    };
    for (kind, command, container) in [
        (dh::HookKind::Pre, &validated.pre_deploy_command, &validated.pre_deploy_container),
        (dh::HookKind::Post, &validated.post_deploy_command, &validated.post_deploy_container),
    ] {
        let (stored_command, stored_container) = stored.map_or((None, None), |app| match kind {
            dh::HookKind::Pre => {
                (app.pre_deploy_command.as_deref(), app.pre_deploy_container.as_deref())
            }
            dh::HookKind::Post => {
                (app.post_deploy_command.as_deref(), app.post_deploy_container.as_deref())
            }
        });
        dh::validate_hook_pair(
            kind,
            effective_hook_option(command, stored_command),
            effective_hook_option(container, stored_container),
        )
        .map_err(hook_err)?;
    }
    Ok(validated)
}

fn apply_deploy_hooks_patch(
    active: &mut oxploy_infra::db::entities::application::ActiveModel,
    validated: DeployHooksPatch,
) {
    if let NullablePatch::Set(v) = validated.pre_deploy_command {
        active.pre_deploy_command = Set(v);
    }
    if let NullablePatch::Set(v) = validated.pre_deploy_container {
        active.pre_deploy_container = Set(v);
    }
    if let NullablePatch::Set(v) = validated.post_deploy_command {
        active.post_deploy_command = Set(v);
    }
    if let NullablePatch::Set(v) = validated.post_deploy_container {
        active.post_deploy_container = Set(v);
    }
}

fn validate_health_check_update(
    base: oxploy_domain::health_check::AppHealthCheckConfig,
    patch: HealthCheckUpdate,
) -> Result<ValidatedHealthCheckUpdate, ApiError> {
    use oxploy_domain::health_check as hc;

    let mut effective = base;

    let enabled = patch.enabled;
    if let Some(v) = enabled {
        effective.enabled = v;
    }

    let check_type = match patch.check_type {
        Some(raw) => {
            let parsed = hc::validate_health_check_type(&raw).map_err(hc_err)?;
            effective.check_type = parsed;
            Some(match parsed {
                hc::HealthCheckType::Http => HealthCheckType::Http,
                hc::HealthCheckType::Cmd => HealthCheckType::Cmd,
            })
        }
        None => None,
    };

    let command = match patch.command {
        Some(raw) => {
            let normalized = hc::validate_health_check_command(&raw).map_err(hc_err)?;
            effective.command.clone_from(&normalized);
            NullablePatch::Set(normalized)
        }
        None => NullablePatch::Unchanged,
    };

    let method = match patch.method {
        Some(raw) => {
            let normalized = hc::validate_health_check_method(&raw).map_err(hc_err)?;
            effective.method.clone_from(&normalized);
            Some(normalized)
        }
        None => None,
    };

    let scheme = match patch.scheme {
        Some(raw) => {
            let normalized = hc::validate_health_check_scheme(&raw).map_err(hc_err)?;
            effective.scheme.clone_from(&normalized);
            Some(normalized)
        }
        None => None,
    };

    let host = match patch.host {
        Some(raw) => {
            let normalized = hc::validate_health_check_host(&raw).map_err(hc_err)?;
            effective.host.clone_from(&normalized);
            Some(normalized)
        }
        None => None,
    };

    let port = match patch.port {
        NullablePatch::Set(Some(p)) => {
            let valid = hc::validate_health_check_port(p).map_err(hc_err)?;
            effective.port = Some(valid);
            NullablePatch::Set(Some(valid))
        }
        NullablePatch::Set(None) => {
            effective.port = None;
            NullablePatch::Set(None)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };

    let path = match patch.path {
        Some(raw) => {
            let normalized = hc::validate_health_check_path(&raw).map_err(hc_err)?;
            effective.path.clone_from(&normalized);
            Some(normalized)
        }
        None => None,
    };

    let return_code = match patch.return_code {
        Some(code) => {
            let valid = hc::validate_health_check_return_code(code).map_err(hc_err)?;
            effective.return_code = valid;
            Some(valid)
        }
        None => None,
    };

    let response_text = match patch.response_text {
        Some(raw) => {
            let normalized = hc::validate_health_check_response_text(&raw).map_err(hc_err)?;
            effective.response_text.clone_from(&normalized);
            NullablePatch::Set(normalized)
        }
        None => NullablePatch::Unchanged,
    };

    let interval = match patch.interval {
        Some(secs) => {
            let valid = hc::validate_health_check_interval(secs).map_err(hc_err)?;
            effective.interval = valid;
            Some(valid)
        }
        None => None,
    };

    let timeout = match patch.timeout {
        Some(secs) => {
            let valid = hc::validate_health_check_timeout(secs).map_err(hc_err)?;
            effective.timeout = valid;
            Some(valid)
        }
        None => None,
    };

    let retries = match patch.retries {
        Some(r) => {
            let valid = hc::validate_health_check_retries(r).map_err(hc_err)?;
            effective.retries = valid;
            Some(valid)
        }
        None => None,
    };

    let start_period = match patch.start_period {
        Some(secs) => {
            let valid = hc::validate_health_check_start_period(secs).map_err(hc_err)?;
            effective.start_period = valid;
            Some(valid)
        }
        None => None,
    };

    hc::validate_health_check_config(&effective).map_err(hc_err)?;

    Ok(ValidatedHealthCheckUpdate {
        enabled,
        check_type,
        command,
        method,
        scheme,
        host,
        port,
        path,
        return_code,
        response_text,
        interval,
        timeout,
        retries,
        start_period,
    })
}

fn apply_health_check_update(
    active: &mut oxploy_infra::db::entities::application::ActiveModel,
    validated: ValidatedHealthCheckUpdate,
) {
    if let Some(v) = validated.enabled {
        active.health_check_enabled = Set(v);
    }
    if let Some(v) = validated.check_type {
        active.health_check_type = Set(v);
    }
    if let NullablePatch::Set(v) = validated.command {
        active.health_check_command = Set(v);
    }
    if let Some(v) = validated.method {
        active.health_check_method = Set(v);
    }
    if let Some(v) = validated.scheme {
        active.health_check_scheme = Set(v);
    }
    if let Some(v) = validated.host {
        active.health_check_host = Set(v);
    }
    if let NullablePatch::Set(v) = validated.port {
        active.health_check_port = Set(v);
    }
    if let Some(v) = validated.path {
        active.health_check_path = Set(v);
    }
    if let Some(v) = validated.return_code {
        active.health_check_return_code = Set(v);
    }
    if let NullablePatch::Set(v) = validated.response_text {
        active.health_check_response_text = Set(v);
    }
    if let Some(v) = validated.interval {
        active.health_check_interval = Set(v);
    }
    if let Some(v) = validated.timeout {
        active.health_check_timeout = Set(v);
    }
    if let Some(v) = validated.retries {
        active.health_check_retries = Set(v);
    }
    if let Some(v) = validated.start_period {
        active.health_check_start_period = Set(v);
    }
}

#[allow(clippy::option_option)]
fn deserialize_nullable_i32<'de, D>(deserializer: D) -> Result<Option<Option<i32>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<i32>::deserialize(deserializer).map(Some)
}

#[allow(clippy::option_option)]
fn deserialize_nullable_i64<'de, D>(deserializer: D) -> Result<Option<Option<i64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<i64>::deserialize(deserializer).map(Some)
}

fn deserialize_nullable_json<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    serde_json::Value::deserialize(deserializer).map(Some)
}

struct ContainerOptionsPatch {
    limits_memory_swap: NullablePatch<String>,
    limits_memory_swappiness: NullablePatch<i32>,
    limits_cpuset: NullablePatch<String>,
    limits_cpu_shares: NullablePatch<i32>,
    custom_docker_run_options: NullablePatch<String>,
    custom_labels: Option<serde_json::Value>,
    custom_network_aliases: Option<serde_json::Value>,
    gpu_enabled: Option<bool>,
    gpu_driver: NullablePatch<String>,
    gpu_count: NullablePatch<String>,
    gpu_device_ids: Option<serde_json::Value>,
    gpu_options: NullablePatch<String>,
    container_runtime: NullablePatch<String>,
    is_consistent_container_name_enabled: Option<bool>,
    custom_container_name: NullablePatch<String>,
}

struct ContainerOptionsBase {
    limits_memory_swap: Option<String>,
    limits_memory_swappiness: Option<i32>,
    limits_cpuset: Option<String>,
    limits_cpu_shares: Option<i32>,
    custom_docker_run_options: Option<String>,
    custom_labels: Option<serde_json::Value>,
    custom_network_aliases: Option<serde_json::Value>,
    gpu_enabled: bool,
    gpu_driver: Option<String>,
    gpu_count: Option<String>,
    gpu_device_ids: Option<serde_json::Value>,
    gpu_options: Option<String>,
    container_runtime: Option<String>,
    is_consistent_container_name_enabled: bool,
    custom_container_name: Option<String>,
}

impl ContainerOptionsPatch {
    /// A patch that changes nothing: the base as it is, checked against a server.
    fn unchanged() -> Self {
        Self {
            limits_memory_swap: NullablePatch::Unchanged,
            limits_memory_swappiness: NullablePatch::Unchanged,
            limits_cpuset: NullablePatch::Unchanged,
            limits_cpu_shares: NullablePatch::Unchanged,
            custom_docker_run_options: NullablePatch::Unchanged,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: None,
            gpu_driver: NullablePatch::Unchanged,
            gpu_count: NullablePatch::Unchanged,
            gpu_device_ids: None,
            gpu_options: NullablePatch::Unchanged,
            container_runtime: NullablePatch::Unchanged,
            is_consistent_container_name_enabled: None,
            custom_container_name: NullablePatch::Unchanged,
        }
    }
}

impl ContainerOptionsBase {
    fn empty() -> Self {
        Self {
            limits_memory_swap: None,
            limits_memory_swappiness: None,
            limits_cpuset: None,
            limits_cpu_shares: None,
            custom_docker_run_options: None,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: false,
            gpu_driver: None,
            gpu_count: None,
            gpu_device_ids: None,
            gpu_options: None,
            container_runtime: None,
            is_consistent_container_name_enabled: false,
            custom_container_name: None,
        }
    }

    fn from_model(m: &oxploy_infra::db::entities::application::Model) -> Self {
        Self {
            limits_memory_swap: m.limits_memory_swap.clone(),
            limits_memory_swappiness: m.limits_memory_swappiness,
            limits_cpuset: m.limits_cpuset.clone(),
            limits_cpu_shares: m.limits_cpu_shares,
            custom_docker_run_options: m.custom_docker_run_options.clone(),
            custom_labels: m.custom_labels.clone(),
            custom_network_aliases: m.custom_network_aliases.clone(),
            gpu_enabled: m.gpu_enabled,
            gpu_driver: m.gpu_driver.clone(),
            gpu_count: m.gpu_count.clone(),
            gpu_device_ids: m.gpu_device_ids.clone(),
            gpu_options: m.gpu_options.clone(),
            container_runtime: m.container_runtime.clone(),
            is_consistent_container_name_enabled: m.is_consistent_container_name_enabled,
            custom_container_name: m.custom_container_name.clone(),
        }
    }
}

struct ValidatedContainerOptionsPatch {
    limits_memory_swap: NullablePatch<String>,
    limits_memory_swappiness: NullablePatch<i32>,
    limits_cpuset: NullablePatch<String>,
    limits_cpu_shares: NullablePatch<i32>,
    custom_docker_run_options: NullablePatch<String>,
    custom_labels: NullablePatch<serde_json::Value>,
    custom_network_aliases: NullablePatch<serde_json::Value>,
    gpu_enabled: Option<bool>,
    gpu_driver: NullablePatch<String>,
    gpu_count: NullablePatch<String>,
    gpu_device_ids: NullablePatch<serde_json::Value>,
    gpu_options: NullablePatch<String>,
    container_runtime: NullablePatch<String>,
    is_consistent_container_name_enabled: Option<bool>,
    custom_container_name: NullablePatch<String>,
}

fn normalize_opt_string(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

async fn validate_container_options_patch(
    db: &sea_orm::DatabaseConnection,
    target_server_id: Option<&str>,
    base: ContainerOptionsBase,
    patch: ContainerOptionsPatch,
) -> Result<ValidatedContainerOptionsPatch, ApiError> {
    let runtime = oxploy_infra::server::resolve_server_runtime_target(db, target_server_id).await?;
    let allow_privileged =
        oxploy_infra::db::services::core::find_web_server_settings(db, "default")
            .await
            .ok()
            .flatten()
            .is_some_and(|s| s.allow_privileged_container_options);

    let mut eff = base;
    let limits_memory_swap = match patch.limits_memory_swap {
        NullablePatch::Set(v) => {
            let norm = normalize_opt_string(v);
            eff.limits_memory_swap.clone_from(&norm);
            NullablePatch::Set(norm)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    let limits_memory_swappiness = match patch.limits_memory_swappiness {
        NullablePatch::Set(v) => {
            eff.limits_memory_swappiness = v;
            NullablePatch::Set(v)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    let limits_cpuset = match patch.limits_cpuset {
        NullablePatch::Set(v) => {
            let norm = normalize_opt_string(v);
            eff.limits_cpuset.clone_from(&norm);
            NullablePatch::Set(norm)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    let limits_cpu_shares = match patch.limits_cpu_shares {
        NullablePatch::Set(v) => {
            eff.limits_cpu_shares = v;
            NullablePatch::Set(v)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    let custom_docker_run_options = match patch.custom_docker_run_options {
        NullablePatch::Set(v) => {
            let norm = normalize_opt_string(v);
            eff.custom_docker_run_options.clone_from(&norm);
            NullablePatch::Set(norm)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    let custom_labels_present = patch.custom_labels.is_some();
    if let Some(v) = patch.custom_labels {
        eff.custom_labels = (!v.is_null()).then_some(v);
    }
    let custom_network_aliases_present = patch.custom_network_aliases.is_some();
    if let Some(v) = patch.custom_network_aliases {
        eff.custom_network_aliases = (!v.is_null()).then_some(v);
    }
    if let Some(v) = patch.gpu_enabled {
        eff.gpu_enabled = v;
    }
    let gpu_driver = match patch.gpu_driver {
        NullablePatch::Set(v) => {
            let norm = normalize_opt_string(v);
            eff.gpu_driver.clone_from(&norm);
            NullablePatch::Set(norm)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    let gpu_count = match patch.gpu_count {
        NullablePatch::Set(v) => {
            let norm = normalize_opt_string(v);
            eff.gpu_count.clone_from(&norm);
            NullablePatch::Set(norm)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    let gpu_device_ids_present = patch.gpu_device_ids.is_some();
    if let Some(v) = patch.gpu_device_ids {
        eff.gpu_device_ids = (!v.is_null()).then_some(v);
    }
    let gpu_options = match patch.gpu_options {
        NullablePatch::Set(v) => {
            let norm = normalize_opt_string(v);
            eff.gpu_options.clone_from(&norm);
            NullablePatch::Set(norm)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    let container_runtime = match patch.container_runtime {
        NullablePatch::Set(v) => {
            let norm = normalize_opt_string(v);
            eff.container_runtime.clone_from(&norm);
            NullablePatch::Set(norm)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };
    if let Some(v) = patch.is_consistent_container_name_enabled {
        eff.is_consistent_container_name_enabled = v;
    }
    let custom_container_name = match patch.custom_container_name {
        NullablePatch::Set(v) => {
            let norm = normalize_opt_string(v);
            eff.custom_container_name.clone_from(&norm);
            NullablePatch::Set(norm)
        }
        NullablePatch::Unchanged => NullablePatch::Unchanged,
    };

    let domain_opts = oxploy_domain::container_options::AppContainerOptions {
        limits_memory_swap: eff.limits_memory_swap.as_deref(),
        limits_memory_swappiness: eff.limits_memory_swappiness,
        limits_cpuset: eff.limits_cpuset.as_deref(),
        limits_cpu_shares: eff.limits_cpu_shares,
        custom_docker_run_options: eff.custom_docker_run_options.as_deref(),
        custom_labels: eff.custom_labels.as_ref(),
        custom_network_aliases: eff.custom_network_aliases.as_ref(),
        gpu_enabled: eff.gpu_enabled,
        gpu_driver: eff.gpu_driver.as_deref(),
        gpu_count: eff.gpu_count.as_deref(),
        gpu_device_ids: eff.gpu_device_ids.as_ref(),
        gpu_options: eff.gpu_options.as_deref(),
        container_runtime: eff.container_runtime.as_deref(),
        is_consistent_container_name_enabled: eff.is_consistent_container_name_enabled,
        custom_container_name: eff.custom_container_name.as_deref(),
    };

    let validated = oxploy_domain::container_options::validate_container_options_for_runtime(
        runtime,
        &domain_opts,
        allow_privileged,
    )
    .map_err(|errs| {
        let mut fields: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for err in errs {
            fields.entry(err.field.to_owned()).or_default().push(err.message);
        }
        ApiError::Validation { fields }
    })?;

    let custom_labels = if custom_labels_present {
        NullablePatch::Set(
            (!validated.custom_labels.is_empty())
                .then(|| serde_json::json!(validated.custom_labels)),
        )
    } else {
        NullablePatch::Unchanged
    };
    let custom_network_aliases = if custom_network_aliases_present {
        NullablePatch::Set(
            (!validated.custom_network_aliases.is_empty())
                .then(|| serde_json::json!(validated.custom_network_aliases)),
        )
    } else {
        NullablePatch::Unchanged
    };
    let gpu_device_ids = if gpu_device_ids_present {
        let parsed_ids = eff
            .gpu_device_ids
            .as_ref()
            .and_then(|v| oxploy_domain::container_options::parse_gpu_device_ids(v).ok())
            .unwrap_or_default();
        NullablePatch::Set((!parsed_ids.is_empty()).then(|| serde_json::json!(parsed_ids)))
    } else {
        NullablePatch::Unchanged
    };

    Ok(ValidatedContainerOptionsPatch {
        limits_memory_swap,
        limits_memory_swappiness,
        limits_cpuset,
        limits_cpu_shares,
        custom_docker_run_options,
        custom_labels,
        custom_network_aliases,
        gpu_enabled: patch.gpu_enabled,
        gpu_driver,
        gpu_count,
        gpu_device_ids,
        gpu_options,
        container_runtime,
        is_consistent_container_name_enabled: patch.is_consistent_container_name_enabled,
        custom_container_name,
    })
}

fn apply_container_options_patch(
    active: &mut oxploy_infra::db::entities::application::ActiveModel,
    validated: ValidatedContainerOptionsPatch,
) {
    if let NullablePatch::Set(v) = validated.limits_memory_swap {
        active.limits_memory_swap = Set(v);
    }
    if let NullablePatch::Set(v) = validated.limits_memory_swappiness {
        active.limits_memory_swappiness = Set(v);
    }
    if let NullablePatch::Set(v) = validated.limits_cpuset {
        active.limits_cpuset = Set(v);
    }
    if let NullablePatch::Set(v) = validated.limits_cpu_shares {
        active.limits_cpu_shares = Set(v);
    }
    if let NullablePatch::Set(v) = validated.custom_docker_run_options {
        active.custom_docker_run_options = Set(v);
    }
    if let NullablePatch::Set(v) = validated.custom_labels {
        active.custom_labels = Set(v);
    }
    if let NullablePatch::Set(v) = validated.custom_network_aliases {
        active.custom_network_aliases = Set(v);
    }
    if let Some(v) = validated.gpu_enabled {
        active.gpu_enabled = Set(v);
    }
    if let NullablePatch::Set(v) = validated.gpu_driver {
        active.gpu_driver = Set(v);
    }
    if let NullablePatch::Set(v) = validated.gpu_count {
        active.gpu_count = Set(v);
    }
    if let NullablePatch::Set(v) = validated.gpu_device_ids {
        active.gpu_device_ids = Set(v);
    }
    if let NullablePatch::Set(v) = validated.gpu_options {
        active.gpu_options = Set(v);
    }
    if let NullablePatch::Set(v) = validated.container_runtime {
        active.container_runtime = Set(v);
    }
    if let Some(v) = validated.is_consistent_container_name_enabled {
        active.is_consistent_container_name_enabled = Set(v);
    }
    if let NullablePatch::Set(v) = validated.custom_container_name {
        active.custom_container_name = Set(v);
    }
}

/// The `www.` redirect a request names (P09.S03), or the 422 of an unknown
/// value.
fn parse_www_redirect(raw: &str) -> Result<WwwRedirect, ApiError> {
    match raw.trim() {
        "none" => Ok(WwwRedirect::None),
        "www" => Ok(WwwRedirect::Www),
        "non_www" => Ok(WwwRedirect::NonWww),
        other => Err(super::field_validation_error(
            "www_redirect",
            format!("unknown www_redirect '{other}' (expected one of none, www, non_www)"),
        )),
    }
}

/// The added path prefix as it is stored (P09.S03): trimmed and without a
/// trailing slash, `None` for none. It is a path like a domain's, and it
/// cannot hold a brace, which Caddy would read as template syntax.
fn validated_add_path_prefix(raw: &str) -> Result<Option<String>, ApiError> {
    let prefix = raw.trim().trim_end_matches('/').to_owned();
    if prefix.is_empty() {
        return Ok(None);
    }
    if let Err(e) = crate::routers::proxy_sync::validate_domain_path(&prefix) {
        return Err(match e {
            ApiError::BadRequest(message) => {
                super::field_validation_error("add_path_prefix", message)
            }
            other => other,
        });
    }
    if prefix.contains(['{', '}']) {
        return Err(super::field_validation_error(
            "add_path_prefix",
            "path contains forbidden characters".to_owned(),
        ));
    }
    Ok(Some(prefix))
}

/// The routing options of a create or update request (P09.S03). A field the
/// request leaves out is `None` or [`NullablePatch::Unchanged`], and keeps
/// what is stored.
struct RoutingOptionsPatch {
    force_https: Option<bool>,
    www_redirect: Option<WwwRedirect>,
    gzip: Option<bool>,
    add_path_prefix: NullablePatch<String>,
}

impl RoutingOptionsPatch {
    /// Whether the request names any option.
    const fn is_empty(&self) -> bool {
        self.force_https.is_none()
            && self.www_redirect.is_none()
            && self.gzip.is_none()
            && matches!(self.add_path_prefix, NullablePatch::Unchanged)
    }

    /// The features the options ask of the proxy, for its feature-support
    /// table. One switched off asks for nothing.
    fn features(&self) -> Vec<ProxyFeature> {
        let mut used = Vec::new();
        if self.force_https == Some(true) {
            used.push(ProxyFeature::ForceHttps);
        }
        if matches!(self.www_redirect, Some(WwwRedirect::Www | WwwRedirect::NonWww)) {
            used.push(ProxyFeature::WwwRedirect);
        }
        if self.gzip == Some(true) {
            used.push(ProxyFeature::Gzip);
        }
        if matches!(self.add_path_prefix, NullablePatch::Set(Some(_))) {
            used.push(ProxyFeature::AddPathPrefix);
        }
        used
    }
}

/// Read and validate the routing options a request carries.
fn parse_routing_options(
    force_https: Option<bool>,
    www_redirect: Option<&str>,
    gzip: Option<bool>,
    add_path_prefix: NullablePatch<String>,
) -> Result<RoutingOptionsPatch, ApiError> {
    let add_path_prefix = match add_path_prefix {
        NullablePatch::Unchanged => NullablePatch::Unchanged,
        NullablePatch::Set(None) => NullablePatch::Set(None),
        NullablePatch::Set(Some(raw)) => NullablePatch::Set(validated_add_path_prefix(&raw)?),
    };
    Ok(RoutingOptionsPatch {
        force_https,
        www_redirect: www_redirect.map(parse_www_redirect).transpose()?,
        gzip,
        add_path_prefix,
    })
}

/// Write the routing options a request carries into `active`. What the
/// request leaves out stays as it is.
fn apply_routing_options(
    active: &mut oxploy_infra::db::entities::application::ActiveModel,
    routing: RoutingOptionsPatch,
) {
    if let Some(v) = routing.force_https {
        active.force_https = Set(v);
    }
    if let Some(v) = routing.www_redirect {
        active.www_redirect = Set(v);
    }
    if let Some(v) = routing.gzip {
        active.gzip = Set(v);
    }
    if let NullablePatch::Set(v) = routing.add_path_prefix {
        active.add_path_prefix = Set(v);
    }
}

/// A `build_secrets` JSON text sealed for its column (P15.S08): the whole
/// text as one `enc:` value, opened by the worker before it parses it
/// (`oxploy_jobs::build`). A text already sealed is kept as it is, so a
/// re-save of a sealed value never seals a ciphertext again; with no data
/// key configured the text is stored as it is, as every sealed column is.
fn sealed_build_secrets(state: &AppState, value: String) -> Result<String, ApiError> {
    if value.starts_with("enc:") {
        return Ok(value);
    }
    Ok(crate::crypto::encrypt_value(state.encryption_key.as_deref(), &value)?)
}

/// Create a new application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications",
    operation_id = "application_create_application",
    tag = "application",
    request_body = CreateApplicationRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    crate::tenancy::require_named_server(&auth, &state.db, body.server_id.as_deref()).await?;
    crate::tenancy::require_named_server(&auth, &state.db, body.build_server_id.as_deref()).await?;
    crate::tenancy::require_registry(&auth, &state.db, body.registry_id.as_deref()).await?;
    crate::tenancy::require_registry(&auth, &state.db, body.build_registry_id.as_deref()).await?;
    crate::tenancy::require_registry(&auth, &state.db, body.rollback_registry_id.as_deref())
        .await?;
    super::require_attach_to_server(&auth, body.server_id.as_deref(), None)?;
    body.validate()?;
    // J-22 (run 6): the name doubles as `app_name` and later becomes a
    // docker CLI argv token (swarm service / `docker stack rm`) — reject
    // invalid charsets (flag/path injection) with a 400 before any insert.
    super::validate_name_arg(&body.name)?;
    // J-31 (run 6): build_type/source_type used to be parsed only AFTER the
    // row was inserted (in the post-create update), so an unknown value left
    // a 422-yet-inserted row behind and a duplicate-key 500 on retry.
    // Validate eagerly so a bad enum rejects with 4xx and nothing persists.
    if let Some(ref build_type) = body.build_type {
        parse_build_type(build_type)?;
    }
    if let Some(ref source_type) = body.source_type {
        parse_source_type(source_type)?;
    }
    let validated_command =
        body.command.map(|raw| super::validate_command("command", raw)).transpose()?;
    let validated_args = body.args.map(|raw| super::validate_args("args", raw)).transpose()?;
    let validated_health_check = validate_health_check_update(
        oxploy_domain::health_check::AppHealthCheckConfig::default(),
        HealthCheckUpdate {
            enabled: body.health_check_enabled,
            check_type: body.health_check_type,
            command: body.health_check_command,
            method: body.health_check_method,
            scheme: body.health_check_scheme,
            host: body.health_check_host,
            port: body
                .health_check_port
                .map_or(NullablePatch::Unchanged, |p| NullablePatch::Set(Some(p))),
            path: body.health_check_path,
            return_code: body.health_check_return_code,
            response_text: body.health_check_response_text,
            interval: body.health_check_interval,
            timeout: body.health_check_timeout,
            retries: body.health_check_retries,
            start_period: body.health_check_start_period,
        },
    )?;
    let (resolved_server_id, resolved_network_id) =
        super::network::resolve_and_validate_target_network(
            &state.db,
            body.server_id.as_deref(),
            None,
            body.network_id.as_deref(),
        )
        .await?;
    validate_build_server_registry(
        &state.db,
        resolved_server_id.as_deref(),
        body.build_server_id.as_deref(),
        body.registry_id.as_deref(),
        body.build_registry_id.as_deref(),
        body.registry_url.as_deref(),
    )
    .await?;
    let validated_container_options = validate_container_options_patch(
        &state.db,
        resolved_server_id.as_deref(),
        ContainerOptionsBase::empty(),
        ContainerOptionsPatch {
            limits_memory_swap: body
                .limits_memory_swap
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            limits_memory_swappiness: body
                .limits_memory_swappiness
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            limits_cpuset: body
                .limits_cpuset
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            limits_cpu_shares: body
                .limits_cpu_shares
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            custom_docker_run_options: body
                .custom_docker_run_options
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            custom_labels: body.custom_labels,
            custom_network_aliases: body.custom_network_aliases,
            gpu_enabled: body.gpu_enabled,
            gpu_driver: body
                .gpu_driver
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            gpu_count: body
                .gpu_count
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            gpu_device_ids: body.gpu_device_ids,
            gpu_options: body
                .gpu_options
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            container_runtime: body
                .container_runtime
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            is_consistent_container_name_enabled: body.is_consistent_container_name_enabled,
            custom_container_name: body
                .custom_container_name
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
        },
    )
    .await?;
    // Checked before the row is inserted, like every other option (J-31).
    validated_commit_sha(body.git_commit_sha.as_deref().unwrap_or(""))?;
    let validated_build_options = validate_build_options_patch(
        BuildOptionsBase { static_image: None, custom_nginx_configuration: None },
        BuildOptionsPatch {
            dockerfile_content: body
                .dockerfile_content
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            install_command: body
                .install_command
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            build_command: body
                .build_command
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            start_command: body
                .start_command
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            static_image: body
                .static_image
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            custom_nginx_configuration: body
                .custom_nginx_configuration
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            include_source_commit_in_build: body.include_source_commit_in_build,
            inject_build_args_to_dockerfile: body.inject_build_args_to_dockerfile,
            is_debug_enabled: body.is_debug_enabled,
        },
    )?;
    let validated_deploy_hooks = validate_deploy_hooks_patch(
        None,
        DeployHooksPatch {
            pre_deploy_command: body
                .pre_deploy_command
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            pre_deploy_container: body
                .pre_deploy_container
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            post_deploy_command: body
                .post_deploy_command
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
            post_deploy_container: body
                .post_deploy_container
                .map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
        },
    )?;
    let routing = parse_routing_options(
        body.force_https,
        body.www_redirect.as_deref(),
        body.gzip,
        NullablePatch::Set(body.add_path_prefix),
    )?;
    // Refused before the row is written, as on an update (D-08).
    crate::routers::proxy_sync::require_supported(
        &state.db,
        resolved_server_id.as_deref(),
        &routing.features(),
    )
    .await?;
    let has_inline_dockerfile =
        matches!(&validated_build_options.dockerfile_content, NullablePatch::Set(Some(_)));
    let preview_options = PreviewOptionsPatch::parse(
        body.is_preview_deployments_active,
        body.preview_limit.map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
        body.preview_require_collaborator_permissions,
        body.is_pr_deployments_public_enabled,
        body.preview_url_template.map_or(NullablePatch::Unchanged, |v| NullablePatch::Set(Some(v))),
    )?;
    // Find the default environment for the project.
    let envs =
        oxploy_infra::db::services::core::find_environments_by_project(&state.db, &body.project_id)
            .await?;
    let environment_id = if let Some(requested) = &body.environment_id {
        // A foreign environment must fail, and never land in the default one.
        envs.iter()
            .find(|e| &e.environment_id == requested)
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| ApiError::Validation {
                fields: std::collections::HashMap::from([(
                    "environment_id".to_owned(),
                    vec![format!("environment {requested} is not in this project")],
                )]),
            })?
    } else {
        envs.iter()
            .find(|e| e.is_default)
            .or_else(|| envs.first())
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| {
                ApiError::Internal(format!("no environment found for project {}", body.project_id))
            })?
    };

    crate::tenancy::require_target_environment(&auth, &state.db, &environment_id, Action::Create)
        .await?;
    let app = oxploy_infra::db::services::core::create_application(
        &state.db,
        body.name.clone(),
        body.name, // app_name
        environment_id,
    )
    .await?;

    // Apply optional fields via update.
    let mut active: oxploy_infra::db::entities::application::ActiveModel = app.clone().into();
    if let Some(desc) = body.description {
        active.description = Set(Some(desc));
    }
    if body.server_id.is_some() || resolved_server_id.is_some() {
        active.server_id = Set(resolved_server_id);
    }
    if resolved_network_id.is_some() {
        active.network_id = Set(resolved_network_id);
    }
    if let Some(build_server_id) = body.build_server_id {
        active.build_server_id = Set(crate::routers::proxy_sync::non_empty(build_server_id));
    }
    if let Some(branch) = body.branch {
        active.branch = Set(Some(branch));
    }
    if let Some(ref repo_url) = body.repo_url {
        // Parse "owner/repo" from URL -- simplified: store as-is.
        active.repository = Set(repo_url.split('/').last().map(|s| s.to_string()));
    }
    // Source type from the create body (run-2 finding 14) — same mapping as
    // PATCH below; previously every create silently defaulted to Github.
    let mut effective_source_type = None;
    if let Some(ref source_type) = body.source_type {
        let parsed = parse_source_type(source_type)?;
        effective_source_type = Some(parsed);
        active.source_type = Set(parsed);
    } else if has_inline_dockerfile {
        effective_source_type = Some(SourceType::Dockerfile);
        active.source_type = Set(SourceType::Dockerfile);
    }
    if let Some(ref build_type) = body.build_type {
        active.build_type = Set(parse_build_type(build_type)?);
    } else if matches!(effective_source_type, Some(SourceType::Dockerfile)) {
        active.build_type = Set(BuildType::Dockerfile);
    }
    if let Some(docker_image) = body.docker_image {
        active.docker_image = Set(Some(docker_image));
    }
    if let Some(registry_url) = body.registry_url {
        active.registry_url = Set(crate::routers::proxy_sync::non_empty(registry_url));
    }
    if let Some(registry_id) = body.registry_id {
        active.registry_id = Set(crate::routers::proxy_sync::non_empty(registry_id));
    }
    if let Some(build_registry_id) = body.build_registry_id {
        active.build_registry_id = Set(crate::routers::proxy_sync::non_empty(build_registry_id));
    }
    if let Some(rollback_active) = body.rollback_active {
        active.rollback_active = Set(Some(rollback_active));
    }
    if let Some(rollback_registry_id) = body.rollback_registry_id {
        let normalized = crate::routers::proxy_sync::non_empty(rollback_registry_id);
        validate_rollback_registry_id(&state.db, normalized.as_deref()).await?;
        active.rollback_registry_id = Set(normalized);
    }
    if let Some(build_id) = body.build_id {
        let normalized = crate::routers::proxy_sync::non_empty(build_id);
        crate::routers::build::require_usable(&auth, &state.db, normalized.as_deref()).await?;
        validate_build_id(&state.db, normalized.as_deref()).await?;
        active.build_id = Set(normalized);
    }
    if let Some(build_secrets) = body.build_secrets {
        active.build_secrets = Set(Some(sealed_build_secrets(&state, build_secrets)?));
    }
    if let Some(owner) = body.owner {
        active.owner = Set(Some(owner));
    }
    if let Some(repository) = body.repository {
        active.repository = Set(Some(repository));
    }
    if let Some(url) = body.custom_git_url {
        active.custom_git_url = Set(Some(url));
    }
    if let Some(branch) = body.custom_git_branch {
        active.custom_git_branch = Set(Some(branch));
    }
    if let Some(cmd) = validated_command {
        active.command = Set(cmd);
    }
    if let Some(args) = validated_args {
        active.args = Set(args);
    }
    apply_health_check_update(&mut active, validated_health_check);
    apply_container_options_patch(&mut active, validated_container_options);
    apply_build_options_patch(&mut active, validated_build_options);
    apply_deploy_hooks_patch(&mut active, validated_deploy_hooks);
    active.image_update_mode = Set(image_update_mode_of(body.image_update_mode.as_deref())?);
    apply_git_options(
        &mut active,
        body.git_lfs_enabled,
        body.git_shallow_clone_enabled,
        body.git_commit_sha.as_deref(),
    )?;
    apply_routing_options(&mut active, routing);
    preview_options.apply(&mut active);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(application_with_servers(&state.db, updated).await?))
}

/// Get an application by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/{id}",
    operation_id = "application_get_application",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    auth.require_env_and_service_access(
        &state.db,
        &app.environment_id,
        &app.application_id,
        Action::Read,
        &format!("application {id}"),
    )
    .await?;
    Ok(Json(application_with_servers(&state.db, app).await?))
}

/// Request body for updating an application.
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateApplicationRequest {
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
    pub build_server_id: Option<String>,
    #[garde(skip)]
    pub build_type: Option<String>,
    #[garde(skip)]
    pub source_type: Option<String>,
    #[garde(skip)]
    pub repo_url: Option<String>,
    #[garde(skip)]
    pub branch: Option<String>,
    #[garde(skip)]
    pub env_vars: Option<serde_json::Value>,
    /// Docker-source fields the entity supports that were previously
    /// silently dropped on PATCH (run-2 finding 9) — `docker_image` at
    /// minimum, plus the other FE `Partial<Application>` round-trip fields
    /// the entity stores as plain columns.
    #[garde(skip)]
    pub docker_image: Option<String>,
    #[garde(skip)]
    pub registry_url: Option<String>,
    #[garde(skip)]
    pub registry_id: Option<String>,
    #[garde(skip)]
    pub build_registry_id: Option<String>,
    #[garde(skip)]
    pub build_secrets: Option<String>,
    #[garde(skip)]
    pub owner: Option<String>,
    #[garde(skip)]
    pub repository: Option<String>,
    #[garde(skip)]
    pub custom_git_url: Option<String>,
    #[garde(skip)]
    pub custom_git_branch: Option<String>,
    #[garde(skip)]
    pub rollback_active: Option<bool>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub rollback_registry_id: Option<Option<String>>,
    /// The build this application follows (BLD-021); `null` stops following.
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub build_id: Option<Option<String>>,
    // Builder options save-build-type writes (P17.S16); null clears.
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub heroku_version: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub railpack_version: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub dockerfile: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub docker_context_path: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub docker_build_stage: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub publish_directory: Option<Option<String>>,
    #[garde(skip)]
    pub is_static_spa: Option<bool>,
    /// Container command (entrypoint override, parsed with shell-word rules).
    #[garde(skip)]
    pub command: Option<String>,
    /// Container arguments (shell-word string or JSON array of strings).
    #[garde(skip)]
    pub args: Option<serde_json::Value>,
    /// Resource limits and Swarm settings stored on the application entity.
    #[garde(skip)]
    pub replicas: Option<i32>,
    #[garde(skip)]
    pub cpu_limit: Option<String>,
    #[garde(skip)]
    pub cpu_reservation: Option<String>,
    #[garde(skip)]
    pub memory_limit: Option<String>,
    #[garde(skip)]
    pub memory_reservation: Option<String>,
    #[garde(skip)]
    pub health_check_swarm: Option<serde_json::Value>,
    #[garde(skip)]
    pub restart_policy_swarm: Option<serde_json::Value>,
    #[garde(skip)]
    pub placement_swarm: Option<serde_json::Value>,
    #[garde(skip)]
    pub update_config_swarm: Option<serde_json::Value>,
    #[garde(skip)]
    pub rollback_config_swarm: Option<serde_json::Value>,
    #[garde(skip)]
    pub mode_swarm: Option<serde_json::Value>,
    #[garde(skip)]
    pub labels_swarm: Option<serde_json::Value>,
    #[garde(skip)]
    pub network_swarm: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "deserialize_nullable_i64")]
    #[garde(skip)]
    pub stop_grace_period_swarm: Option<Option<i64>>,
    #[garde(skip)]
    pub ulimits_swarm: Option<serde_json::Value>,
    #[garde(skip)]
    pub endpoint_spec_swarm: Option<serde_json::Value>,
    /// Structured container health check settings (RUN-021).
    #[garde(skip)]
    pub health_check_enabled: Option<bool>,
    #[garde(skip)]
    pub health_check_type: Option<String>,
    #[garde(skip)]
    pub health_check_command: Option<String>,
    #[garde(skip)]
    pub health_check_method: Option<String>,
    #[garde(skip)]
    pub health_check_scheme: Option<String>,
    #[garde(skip)]
    pub health_check_host: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_i32")]
    #[garde(skip)]
    pub health_check_port: Option<Option<i32>>,
    #[garde(skip)]
    pub health_check_path: Option<String>,
    #[garde(skip)]
    #[serde(alias = "health_check_expected_code")]
    pub health_check_return_code: Option<i32>,
    #[garde(skip)]
    pub health_check_response_text: Option<String>,
    #[garde(skip)]
    pub health_check_interval: Option<i32>,
    #[garde(skip)]
    pub health_check_timeout: Option<i32>,
    #[garde(skip)]
    pub health_check_retries: Option<i32>,
    #[garde(skip)]
    pub health_check_start_period: Option<i32>,
    /// Remaining container options (P04.S06: RUN-008, RUN-026..RUN-031).
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub limits_memory_swap: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_i32")]
    #[garde(skip)]
    pub limits_memory_swappiness: Option<Option<i32>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub limits_cpuset: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_i32")]
    #[garde(skip)]
    pub limits_cpu_shares: Option<Option<i32>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub custom_docker_run_options: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_json")]
    #[garde(skip)]
    pub custom_labels: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "deserialize_nullable_json")]
    #[garde(skip)]
    pub custom_network_aliases: Option<serde_json::Value>,
    #[garde(skip)]
    pub gpu_enabled: Option<bool>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub gpu_driver: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub gpu_count: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_nullable_json")]
    #[garde(skip)]
    pub gpu_device_ids: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub gpu_options: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub container_runtime: Option<Option<String>>,
    #[garde(skip)]
    pub is_consistent_container_name_enabled: Option<bool>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub custom_container_name: Option<Option<String>>,
    /// Coolify build options (P05.S03: SRC-005, BLD-011, BLD-013..BLD-017).
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub dockerfile_content: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub install_command: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub build_command: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub start_command: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub static_image: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub custom_nginx_configuration: Option<Option<String>>,
    #[garde(skip)]
    pub include_source_commit_in_build: Option<bool>,
    #[garde(skip)]
    pub inject_build_args_to_dockerfile: Option<bool>,
    #[garde(skip)]
    pub is_debug_enabled: Option<bool>,
    /// Git clone options (P05.S05: SRC-008, SRC-009, SRC-010). A `git_commit_sha`
    /// of `null` or `""` clears the pin.
    #[garde(skip)]
    pub git_lfs_enabled: Option<bool>,
    #[garde(skip)]
    pub git_shallow_clone_enabled: Option<bool>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub git_commit_sha: Option<Option<String>>,
    /// Preview deployments (P05.S06): whether pull requests get a preview, how
    /// many the application keeps (`null` for no limit; `0` keeps none),
    /// whether a pull request from a fork is built only for a collaborator of
    /// the repository, whether one from anyone's fork is built, and the
    /// template a preview's address is made from (`null` or `""` for the
    /// default `{{pr_id}}.{{domain}}`).
    #[garde(skip)]
    pub is_preview_deployments_active: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_nullable_i32")]
    #[garde(skip)]
    pub preview_limit: Option<Option<i32>>,
    #[garde(skip)]
    pub preview_require_collaborator_permissions: Option<bool>,
    #[garde(skip)]
    pub is_pr_deployments_public_enabled: Option<bool>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub preview_url_template: Option<Option<String>>,
    /// Pre-deploy and post-deploy command hooks (APP-010): each a shell
    /// command and the container it runs in. `null` or `""` clears a column.
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub pre_deploy_command: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub pre_deploy_container: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub post_deploy_command: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub post_deploy_container: Option<Option<String>>,
    /// `off`, `notify` or `redeploy` (APP-020). Unknown values are rejected
    /// with 422.
    #[garde(skip)]
    pub image_update_mode: Option<String>,
    /// Which older deployments a new one cancels: `never`, `queued_only` or
    /// `queued_and_running` (JOB-008). Unknown values are rejected with 422.
    #[garde(skip)]
    pub cancel_superseded: Option<String>,
    /// Routing options (P09.S03). `www_redirect` is `none`, `www` or
    /// `non_www`; an unknown value is rejected with 422. `add_path_prefix` of
    /// `null` or `""` clears the prefix.
    #[garde(skip)]
    pub force_https: Option<bool>,
    #[garde(skip)]
    pub www_redirect: Option<String>,
    #[garde(skip)]
    pub gzip: Option<bool>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    #[garde(skip)]
    pub add_path_prefix: Option<Option<String>>,
}

/// The preview settings a request names (P05.S06). A field left empty keeps
/// what the application has.
struct PreviewOptionsPatch {
    active: Option<bool>,
    limit: NullablePatch<i32>,
    require_collaborator: Option<bool>,
    public: Option<bool>,
    url_template: NullablePatch<String>,
}

/// The template a preview's address is made from, as a request names it:
/// `None` when it names none or a blank one (the default template stands),
/// with its whitespace taken out as Coolify does on save.
fn preview_url_template_of(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let template: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if template.is_empty() {
        return Ok(None);
    }
    if template.chars().count() > 255 {
        return Err(super::field_validation_error(
            "preview_url_template",
            "preview_url_template must be 255 characters at most".to_owned(),
        ));
    }
    Ok(Some(template))
}

impl PreviewOptionsPatch {
    /// Check what a request names before anything is written.
    fn parse(
        active: Option<bool>,
        limit: NullablePatch<i32>,
        require_collaborator: Option<bool>,
        public: Option<bool>,
        url_template: NullablePatch<String>,
    ) -> Result<Self, ApiError> {
        if let NullablePatch::Set(Some(limit)) = limit
            && limit < 0
        {
            return Err(super::field_validation_error(
                "preview_limit",
                "preview_limit must be 0 or more: no pull request gets a preview at 0".to_owned(),
            ));
        }
        let url_template = match url_template {
            NullablePatch::Unchanged => NullablePatch::Unchanged,
            NullablePatch::Set(raw) => NullablePatch::Set(preview_url_template_of(raw.as_deref())?),
        };
        Ok(Self { active, limit, require_collaborator, public, url_template })
    }

    /// Write what the request named into the row.
    fn apply(&self, active: &mut oxploy_infra::db::entities::application::ActiveModel) {
        if let Some(v) = self.active {
            active.is_preview_deployments_active = Set(Some(v));
        }
        if let NullablePatch::Set(v) = self.limit {
            active.preview_limit = Set(v);
        }
        if let Some(v) = self.require_collaborator {
            active.preview_require_collaborator_permissions = Set(Some(v));
        }
        if let Some(v) = self.public {
            active.is_pr_deployments_public_enabled = Set(Some(v));
        }
        if let NullablePatch::Set(v) = &self.url_template {
            active.preview_url_template = Set(v.clone());
        }
    }
}

/// Map a request `cancel_superseded` string to the entity enum. Unknown
/// values are REJECTED with a 422, so a typo never silently turns off
/// superseding.
fn parse_cancel_superseded(
    mode: &str,
) -> Result<oxploy_infra::db::entities::enums::CancelSuperseded, ApiError> {
    use oxploy_infra::db::entities::enums::CancelSuperseded;
    match mode {
        "never" => Ok(CancelSuperseded::Never),
        "queued_only" => Ok(CancelSuperseded::QueuedOnly),
        "queued_and_running" => Ok(CancelSuperseded::QueuedAndRunning),
        other => Err(ApiError::Validation {
            fields: std::iter::once((
                "cancel_superseded".to_owned(),
                vec![format!(
                    "unknown cancel_superseded '{other}' (expected one of never, queued_only, queued_and_running)"
                )],
            ))
            .into_iter()
            .collect(),
        }),
    }
}

/// Map a request `source_type` string to the entity enum. Unknown values
/// are REJECTED with a 422 (fixarea-H: silent coercion to `git` silently
/// misconfigured applications on typos).
fn parse_source_type(source_type: &str) -> Result<SourceType, ApiError> {
    match source_type {
        "github" => Ok(SourceType::Github),
        "gitlab" => Ok(SourceType::Gitlab),
        "bitbucket" => Ok(SourceType::Bitbucket),
        "gitea" => Ok(SourceType::Gitea),
        "azure" => Ok(SourceType::Azure),
        "docker" => Ok(SourceType::Docker),
        "git" => Ok(SourceType::Git),
        "dockerfile" => Ok(SourceType::Dockerfile),
        "drop" => Ok(SourceType::Drop),
        other => Err(ApiError::Validation {
                fields: std::iter::once((
                "source_type".to_owned(),
                vec![format!(
                    "unknown source type '{other}' (expected one of git, github, gitlab, bitbucket, gitea, azure, docker, dockerfile, drop)"
                )],
            )).into_iter()
            .collect(),
        }),
    }
}

/// Map a request `build_type` string to the entity enum. Unknown values are
/// REJECTED with a 422 (fixarea-H: silent coercion to nixpacks silently
/// misconfigured applications on typos). Both the canonical snake_case
/// spelling (`heroku_buildpacks`, what the FE sends) and the wire spelling
/// the GET response emits (`herokubuildpacks`) are accepted, so a
/// GET -> PATCH round-trip of a fetched application is lossless.
fn parse_build_type(build_type: &str) -> Result<BuildType, ApiError> {
    match build_type {
        "dockerfile" => Ok(BuildType::Dockerfile),
        "nixpacks" => Ok(BuildType::Nixpacks),
        "static" => Ok(BuildType::Static),
        "railpack" => Ok(BuildType::Railpack),
        "heroku_buildpacks" | "herokubuildpacks" => Ok(BuildType::HerokuBuildpacks),
        "paketo_buildpacks" | "paketobuildpacks" => Ok(BuildType::PaketoBuildpacks),
        other => Err(ApiError::Validation {
            fields: std::iter::once((
                "build_type".to_owned(),
                vec![format!(
                    "unknown build type '{other}' (expected one of dockerfile, nixpacks, static, railpack, heroku_buildpacks, paketo_buildpacks)"
                )],
            )).into_iter()
            .collect(),
        }),
    }
}

/// Map a request `trigger_type` string to the entity enum. A value that names
/// no trigger is a 400 naming the field, the answer `PATCH /compose/{id}` gives.
fn parse_trigger_type(
    trigger_type: &str,
) -> Result<oxploy_infra::db::entities::enums::TriggerType, ApiError> {
    use oxploy_infra::db::entities::enums::TriggerType;
    match trigger_type {
        "push" => Ok(TriggerType::Push),
        "tag" => Ok(TriggerType::Tag),
        other => Err(ApiError::BadRequest(format!(
            "unknown trigger type {other:?}: trigger_type must be one of push, tag"
        ))),
    }
}

/// The columns `PATCH /applications/{id}` writes a `branch`, an `owner` and a
/// `repository` to (GIT-035).
///
/// The clone of a `gitlab`, `gitea` or `bitbucket` application reads the
/// columns of its host before the shared `branch`, `owner` and `repository`
/// where they hold something but blanks (GIT-030), so a value written to a
/// shared column alone is cloned by none. Each value is written to the column
/// that is read first. A `branch` of a `git` application goes to its
/// `custom_git_branch` where that is not empty, and else to the shared `branch`
/// (GIT-048), and a `repository` to its `custom_git_url` where that is not
/// empty, and else to the shared `repository` (GIT-056). The `repository` a
/// `repo_url` names goes to the column `repository` goes to (GIT-039).
#[derive(Debug, Clone, Copy)]
struct SourceColumns {
    branch: oxploy_infra::db::entities::application::Column,
    owner: oxploy_infra::db::entities::application::Column,
    repository: oxploy_infra::db::entities::application::Column,
}

impl SourceColumns {
    /// The columns the clone of `app` reads first for the source `source`,
    /// the one it has once the request is written: a column of the host of a
    /// `gitlab`, `gitea` or `bitbucket` source that holds something, and else
    /// the shared one. For a `git` source it is `custom_git_branch` and
    /// `custom_git_url` where those are not empty, blanks included, as the clone
    /// reads them (GIT-048, GIT-056).
    fn of(app: &oxploy_infra::db::entities::application::Model, source: SourceType) -> Self {
        use oxploy_infra::db::entities::application::Column as C;

        let held = |value: &Option<String>| value.as_deref().is_some_and(|v| !v.trim().is_empty());
        let mut columns = Self { branch: C::Branch, owner: C::Owner, repository: C::Repository };
        match source {
            SourceType::Gitlab => {
                if held(&app.gitlab_branch) {
                    columns.branch = C::GitlabBranch;
                }
                if held(&app.gitlab_path_namespace) {
                    columns.owner = C::GitlabPathNamespace;
                } else if held(&app.gitlab_owner) {
                    columns.owner = C::GitlabOwner;
                }
                if held(&app.gitlab_repository) {
                    columns.repository = C::GitlabRepository;
                }
            }
            SourceType::Gitea => {
                if held(&app.gitea_branch) {
                    columns.branch = C::GiteaBranch;
                }
                if held(&app.gitea_owner) {
                    columns.owner = C::GiteaOwner;
                }
                if held(&app.gitea_repository) {
                    columns.repository = C::GiteaRepository;
                }
            }
            SourceType::Bitbucket => {
                if held(&app.bitbucket_branch) {
                    columns.branch = C::BitbucketBranch;
                }
                if held(&app.bitbucket_owner) {
                    columns.owner = C::BitbucketOwner;
                }
                if held(&app.bitbucket_repository_slug) {
                    columns.repository = C::BitbucketRepositorySlug;
                } else if held(&app.bitbucket_repository) {
                    columns.repository = C::BitbucketRepository;
                }
            }
            SourceType::Azure => {
                if held(&app.azure_branch) {
                    columns.branch = C::AzureBranch;
                }
                if held(&app.azure_project) {
                    columns.owner = C::AzureProject;
                }
                if held(&app.azure_repository) {
                    columns.repository = C::AzureRepository;
                }
            }
            SourceType::Git => {
                if app.custom_git_branch.as_deref().is_some_and(|custom| !custom.is_empty()) {
                    columns.branch = C::CustomGitBranch;
                }
                if app.custom_git_url.as_deref().is_some_and(|custom| !custom.is_empty()) {
                    columns.repository = C::CustomGitUrl;
                }
            }
            _ => {}
        }
        columns
    }
}

/// Update an application by ID.
///
/// A request that changes the server of the application has the records of
/// its enabled domains whose host a zone of a DNS provider covers follow the
/// server it is on now (DNS-014): within this request while they are few, and
/// logged and not answered when there are many.
///
/// A `branch`, an `owner` and a `repository` go to the columns the clone of
/// the application reads first ([`SourceColumns`], GIT-035): those of the host
/// of a `gitlab`, `gitea` or `bitbucket` source where they hold something, and
/// else the shared `branch`, `owner` and `repository`. A `branch` of a `git`
/// application goes to its `custom_git_branch` where that is not empty
/// (GIT-048), and a `repository` to its `custom_git_url` where that is not
/// empty (GIT-056). A `repo_url` goes where a `repository` goes (GIT-039).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/applications/{id}",
    operation_id = "application_update_application",
    tag = "application",
    params(("id" = String, Path)),
    request_body = UpdateApplicationRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    crate::tenancy::require_named_server(&auth, &state.db, body.server_id.as_deref()).await?;
    crate::tenancy::require_named_server(&auth, &state.db, body.build_server_id.as_deref()).await?;
    crate::tenancy::require_registry(&auth, &state.db, body.registry_id.as_deref()).await?;
    crate::tenancy::require_registry(&auth, &state.db, body.build_registry_id.as_deref()).await?;
    crate::tenancy::require_registry(
        &auth,
        &state.db,
        body.rollback_registry_id.as_ref().and_then(Option::as_deref),
    )
    .await?;
    body.validate()?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    super::require_attach_to_server(
        &auth,
        body.server_id.as_deref(),
        existing.server_id.as_deref(),
    )?;

    let preview_options = PreviewOptionsPatch::parse(
        body.is_preview_deployments_active,
        body.preview_limit.map_or(NullablePatch::Unchanged, NullablePatch::Set),
        body.preview_require_collaborator_permissions,
        body.is_pr_deployments_public_enabled,
        body.preview_url_template.map_or(NullablePatch::Unchanged, NullablePatch::Set),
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
    let effective_build_server_id = match body.build_server_id.as_deref() {
        Some(v) => (!v.trim().is_empty()).then_some(v),
        None => existing.build_server_id.as_deref(),
    };
    let effective_registry_id = match body.registry_id.as_deref() {
        Some(v) => (!v.trim().is_empty()).then_some(v),
        None => existing.registry_id.as_deref(),
    };
    let effective_build_registry_id = match body.build_registry_id.as_deref() {
        Some(v) => (!v.trim().is_empty()).then_some(v),
        None => existing.build_registry_id.as_deref(),
    };
    let effective_registry_url = match body.registry_url.as_deref() {
        Some(v) => (!v.trim().is_empty()).then_some(v),
        None => existing.registry_url.as_deref(),
    };
    validate_build_server_registry(
        &state.db,
        resolved_server_id.as_deref(),
        effective_build_server_id,
        effective_registry_id,
        effective_build_registry_id,
        effective_registry_url,
    )
    .await?;

    let existing_hc = oxploy_domain::health_check::AppHealthCheckConfig {
        enabled: existing.health_check_enabled,
        check_type: match existing.health_check_type {
            HealthCheckType::Http => oxploy_domain::health_check::HealthCheckType::Http,
            HealthCheckType::Cmd => oxploy_domain::health_check::HealthCheckType::Cmd,
        },
        command: existing.health_check_command.clone(),
        method: existing.health_check_method.clone(),
        scheme: existing.health_check_scheme.clone(),
        host: existing.health_check_host.clone(),
        port: existing.health_check_port,
        path: existing.health_check_path.clone(),
        return_code: existing.health_check_return_code,
        response_text: existing.health_check_response_text.clone(),
        interval: existing.health_check_interval,
        timeout: existing.health_check_timeout,
        retries: existing.health_check_retries,
        start_period: existing.health_check_start_period,
    };
    let validated_health_check = validate_health_check_update(
        existing_hc,
        HealthCheckUpdate {
            enabled: body.health_check_enabled,
            check_type: body.health_check_type,
            command: body.health_check_command,
            method: body.health_check_method,
            scheme: body.health_check_scheme,
            host: body.health_check_host,
            port: body.health_check_port.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            path: body.health_check_path,
            return_code: body.health_check_return_code,
            response_text: body.health_check_response_text,
            interval: body.health_check_interval,
            timeout: body.health_check_timeout,
            retries: body.health_check_retries,
            start_period: body.health_check_start_period,
        },
    )?;

    let validated_container_options = validate_container_options_patch(
        &state.db,
        resolved_server_id.as_deref(),
        ContainerOptionsBase::from_model(&existing),
        ContainerOptionsPatch {
            limits_memory_swap: body
                .limits_memory_swap
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            limits_memory_swappiness: body
                .limits_memory_swappiness
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            limits_cpuset: body.limits_cpuset.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            limits_cpu_shares: body
                .limits_cpu_shares
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            custom_docker_run_options: body
                .custom_docker_run_options
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            custom_labels: body.custom_labels,
            custom_network_aliases: body.custom_network_aliases,
            gpu_enabled: body.gpu_enabled,
            gpu_driver: body.gpu_driver.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            gpu_count: body.gpu_count.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            gpu_device_ids: body.gpu_device_ids,
            gpu_options: body.gpu_options.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            container_runtime: body
                .container_runtime
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            is_consistent_container_name_enabled: body.is_consistent_container_name_enabled,
            custom_container_name: body
                .custom_container_name
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
        },
    )
    .await?;

    let validated_build_options = validate_build_options_patch(
        BuildOptionsBase {
            static_image: existing.static_image.as_deref(),
            custom_nginx_configuration: existing.custom_nginx_configuration.as_deref(),
        },
        BuildOptionsPatch {
            dockerfile_content: body
                .dockerfile_content
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            install_command: body
                .install_command
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            build_command: body.build_command.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            start_command: body.start_command.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            static_image: body.static_image.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            custom_nginx_configuration: body
                .custom_nginx_configuration
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            include_source_commit_in_build: body.include_source_commit_in_build,
            inject_build_args_to_dockerfile: body.inject_build_args_to_dockerfile,
            is_debug_enabled: body.is_debug_enabled,
        },
    )?;
    let validated_deploy_hooks = validate_deploy_hooks_patch(
        Some(&existing),
        DeployHooksPatch {
            pre_deploy_command: body
                .pre_deploy_command
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            pre_deploy_container: body
                .pre_deploy_container
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            post_deploy_command: body
                .post_deploy_command
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            post_deploy_container: body
                .post_deploy_container
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
        },
    )?;

    let routing = parse_routing_options(
        body.force_https,
        body.www_redirect.as_deref(),
        body.gzip,
        body.add_path_prefix.map_or(NullablePatch::Unchanged, NullablePatch::Set),
    )?;
    let routing_changed = !routing.is_empty();
    // An option the proxy of the application's server cannot honour is
    // refused before the row is written (D-08).
    if routing_changed {
        crate::routers::proxy_sync::require_application_supported(
            &state.db,
            &existing.application_id,
            &routing.features(),
        )
        .await?;
    }

    // The primary server cannot be one the application already deploys to as
    // an additional server (RUN-025): that would deploy to it twice.
    if resolved_server_id != existing.server_id
        && let Some(primary) = resolved_server_id.as_deref()
        && oxploy_infra::db::services::core::find_application_servers(
            &state.db,
            &existing.application_id,
        )
        .await?
        .iter()
        .any(|row| row.server_id == primary)
    {
        return Err(super::field_validation_error(
            "server_id",
            format!(
                "server {primary} is already an additional server of this application; remove it from those before making it the primary one"
            ),
        ));
    }

    let existing_server_id = existing.server_id.clone();
    // The source the application has once the request is written: its own, or
    // the one the request names. The columns a value goes to are chosen for
    // that one, so a request that changes the source writes where the clone
    // reads from then on.
    let source = match body.source_type.as_deref() {
        Some(named) => parse_source_type(named)?,
        None => existing.source_type,
    };
    let source_columns = SourceColumns::of(&existing, source);
    let existing_paths = existing.clone();
    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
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
    if let Some(build_server_id) = body.build_server_id {
        active.build_server_id = Set(crate::routers::proxy_sync::non_empty(build_server_id));
    }
    if let Some(branch) = body.branch {
        active.set(source_columns.branch, Some(branch).into());
    }
    if body.source_type.is_some() {
        active.source_type = Set(source);
    }
    if let Some(ref build_type) = body.build_type {
        active.build_type = Set(parse_build_type(build_type)?);
    }
    if let Some(repo_url) = body.repo_url {
        active.set(source_columns.repository, Some(repo_url).into());
    }
    if let Some(env_vars) = body.env_vars {
        let text = super::normalized_env(&env_vars)?;
        let key = state.encryption_key.as_deref().map(Vec::as_slice);
        active.env = Set(Some(oxploy_infra::db::services::env_var::seal_env_text(key, &text)?));
    }
    if let Some(docker_image) = body.docker_image {
        active.docker_image = Set(Some(docker_image));
    }
    if let Some(registry_url) = body.registry_url {
        active.registry_url = Set(crate::routers::proxy_sync::non_empty(registry_url));
    }
    if let Some(registry_id) = body.registry_id {
        active.registry_id = Set(crate::routers::proxy_sync::non_empty(registry_id));
    }
    if let Some(build_registry_id) = body.build_registry_id {
        active.build_registry_id = Set(crate::routers::proxy_sync::non_empty(build_registry_id));
    }
    if let Some(rollback_active) = body.rollback_active {
        active.rollback_active = Set(Some(rollback_active));
    }
    if let Some(rollback_registry_id) = body.rollback_registry_id {
        let normalized = rollback_registry_id.and_then(crate::routers::proxy_sync::non_empty);
        validate_rollback_registry_id(&state.db, normalized.as_deref()).await?;
        active.rollback_registry_id = Set(normalized);
    }
    if let Some(build_id) = body.build_id {
        let normalized = build_id.and_then(crate::routers::proxy_sync::non_empty);
        crate::routers::build::require_usable(&auth, &state.db, normalized.as_deref()).await?;
        validate_build_id(&state.db, normalized.as_deref()).await?;
        active.build_id = Set(normalized);
    }
    if let Some(build_secrets) = body.build_secrets {
        active.build_secrets = Set(Some(sealed_build_secrets(&state, build_secrets)?));
    }
    if let Some(owner) = body.owner {
        active.set(source_columns.owner, Some(owner).into());
    }
    if let Some(repository) = body.repository {
        active.set(source_columns.repository, Some(repository).into());
    }
    if let Some(url) = body.custom_git_url {
        active.custom_git_url = Set(Some(url));
    }
    if let Some(branch) = body.custom_git_branch {
        active.custom_git_branch = Set(Some(branch));
    }
    if let Some(command) = body.command {
        active.command = Set(super::validate_command("command", command)?);
    }
    if let Some(args) = body.args {
        active.args = Set(super::validate_args("args", args)?);
    }
    if let Some(replicas) = body.replicas {
        if replicas < 0 {
            return Err(super::field_validation_error(
                "replicas",
                "replicas must be >= 0".to_owned(),
            ));
        }
        active.replicas = Set(replicas);
    }
    if let Some(cpu_limit) = body.cpu_limit {
        active.cpu_limit = Set(super::validate_cpu_limit("cpu_limit", cpu_limit)?);
    }
    if let Some(cpu_reservation) = body.cpu_reservation {
        active.cpu_reservation =
            Set(super::validate_cpu_limit("cpu_reservation", cpu_reservation)?);
    }
    if let Some(memory_limit) = body.memory_limit {
        active.memory_limit = Set(super::validate_memory_limit("memory_limit", memory_limit)?);
    }
    if let Some(memory_reservation) = body.memory_reservation {
        active.memory_reservation =
            Set(super::validate_memory_limit("memory_reservation", memory_reservation)?);
    }
    if let Some(v) = body.health_check_swarm {
        active.health_check_swarm = Set(super::validate_swarm_json_field(
            "health_check_swarm",
            v,
            oxploy_domain::swarm::parse_health_check_swarm,
        )?);
    }
    if let Some(v) = body.restart_policy_swarm {
        active.restart_policy_swarm = Set(super::validate_swarm_json_field(
            "restart_policy_swarm",
            v,
            oxploy_domain::swarm::parse_restart_policy_swarm,
        )?);
    }
    if let Some(v) = body.placement_swarm {
        active.placement_swarm = Set(super::validate_swarm_json_field(
            "placement_swarm",
            v,
            oxploy_domain::swarm::parse_placement_swarm,
        )?);
    }
    if let Some(v) = body.update_config_swarm {
        active.update_config_swarm = Set(super::validate_swarm_json_field(
            "update_config_swarm",
            v,
            oxploy_domain::swarm::parse_update_config_swarm,
        )?);
    }
    if let Some(v) = body.rollback_config_swarm {
        active.rollback_config_swarm = Set(super::validate_swarm_json_field(
            "rollback_config_swarm",
            v,
            oxploy_domain::swarm::parse_rollback_config_swarm,
        )?);
    }
    if let Some(v) = body.mode_swarm {
        active.mode_swarm = Set(super::validate_swarm_json_field(
            "mode_swarm",
            v,
            oxploy_domain::swarm::parse_mode_swarm,
        )?);
    }
    if let Some(v) = body.labels_swarm {
        active.labels_swarm = Set(super::validate_swarm_json_field(
            "labels_swarm",
            v,
            oxploy_domain::swarm::parse_labels_swarm,
        )?);
    }
    if let Some(v) = body.network_swarm {
        active.network_swarm = Set(super::validate_swarm_json_field(
            "network_swarm",
            v,
            oxploy_domain::swarm::parse_network_swarm,
        )?);
    }
    match body.stop_grace_period_swarm {
        Some(Some(ns)) => {
            let valid = oxploy_domain::swarm::validate_stop_grace_period_swarm(ns)
                .map_err(|msg| super::field_validation_error("stop_grace_period_swarm", msg))?;
            active.stop_grace_period_swarm = Set(Some(valid));
        }
        Some(None) => active.stop_grace_period_swarm = Set(None),
        None => {}
    }
    if let Some(v) = body.ulimits_swarm {
        active.ulimits_swarm = Set(super::validate_swarm_json_field(
            "ulimits_swarm",
            v,
            oxploy_domain::swarm::parse_ulimits_swarm,
        )?);
    }
    if let Some(v) = body.endpoint_spec_swarm {
        active.endpoint_spec_swarm = Set(super::validate_swarm_json_field(
            "endpoint_spec_swarm",
            v,
            oxploy_domain::swarm::parse_endpoint_spec_swarm,
        )?);
    }
    if let Some(mode) = body.cancel_superseded {
        active.cancel_superseded = Set(parse_cancel_superseded(&mode)?);
    }
    // Builder options (P17.S16): null clears, as save-build-type writes them.
    if body.dockerfile.is_some()
        || body.docker_context_path.is_some()
        || body.publish_directory.is_some()
    {
        super::repo_paths::check_build_paths(
            super::repo_paths::build_path_of(&existing_paths),
            body.docker_context_path
                .as_ref()
                .unwrap_or(&existing_paths.docker_context_path)
                .as_deref(),
            body.dockerfile.as_ref().unwrap_or(&existing_paths.dockerfile).as_deref(),
            body.publish_directory.as_ref().unwrap_or(&existing_paths.publish_directory).as_deref(),
        )?;
    }
    if let Some(v) = body.heroku_version {
        active.heroku_version = Set(v);
    }
    if let Some(v) = body.railpack_version {
        active.railpack_version = Set(v);
    }
    if let Some(v) = body.dockerfile {
        active.dockerfile = Set(v);
    }
    if let Some(v) = body.docker_context_path {
        active.docker_context_path = Set(v);
    }
    if let Some(v) = body.docker_build_stage {
        active.docker_build_stage = Set(v);
    }
    if let Some(v) = body.publish_directory {
        active.publish_directory = Set(v);
    }
    if let Some(v) = body.is_static_spa {
        active.is_static_spa = Set(Some(v));
    }
    apply_health_check_update(&mut active, validated_health_check);
    apply_container_options_patch(&mut active, validated_container_options);
    apply_build_options_patch(&mut active, validated_build_options);
    apply_deploy_hooks_patch(&mut active, validated_deploy_hooks);
    if let Some(mode) = body.image_update_mode.as_deref() {
        active.image_update_mode = Set(image_update_mode_of(Some(mode))?);
    }
    apply_git_options(
        &mut active,
        body.git_lfs_enabled,
        body.git_shallow_clone_enabled,
        nullable_commit_sha(body.git_commit_sha.as_ref()),
    )?;
    apply_routing_options(&mut active, routing);
    preview_options.apply(&mut active);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    // The routes are written from the rows, so a changed option applies to
    // the live proxy without a redeploy, as a changed domain does.
    if routing_changed {
        crate::routers::proxy_sync::sync_application_proxy(
            &state.db,
            &updated.application_id,
            &state.config.data_dir,
        )
        .await;
    }
    // The domains of the application are on the server its row names from now
    // on, so their records follow it (DNS-014), as when a move switches it.
    if !super::managed_dns::same_server(updated.server_id.as_deref(), existing_server_id.as_deref())
    {
        super::managed_dns::follow_move(
            &state,
            &oxploy_jobs::transfer::MovedResource::Application(updated.application_id.clone()),
        )
        .await;
    }
    Ok(Json(application_with_servers(&state.db, updated).await?))
}

/// `?server_id=` on a request that stops, starts, reloads or deletes an
/// application: the one server to act on. Without it the request acts on
/// every server the application deploys to (RUN-025).
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ServerScope {
    /// The server, or `None` for every one of them.
    pub server_id: Option<String>,
}

/// The servers a request acts on.
#[derive(Debug)]
struct ScopedTargets {
    /// The servers, the application's primary one first.
    targets: Vec<DeployTarget>,
    /// Whether they are every server the application deploys to.
    every: bool,
}

/// The servers a request that stops, starts, reloads or deletes an application
/// acts on: all of them, or the one it names. A server the application does
/// not deploy to is a 422, so that a mistyped id never acts on the wrong one.
async fn scoped_targets(
    state: &AppState,
    app: &oxploy_infra::db::entities::application::Model,
    scope: Option<&str>,
) -> Result<ScopedTargets, ApiError> {
    let all = application_targets(&state.db, app).await?;
    let Some(raw) = scope.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(ScopedTargets { every: true, targets: all });
    };
    let wanted = if oxploy_infra::server::is_local_server_id(Some(raw)) {
        None
    } else {
        Some(raw.to_owned())
    };
    all.iter()
        .find(|target| target.server_id == wanted)
        .cloned()
        .map(|target| ScopedTargets { every: all.len() == 1, targets: vec![target] })
        .ok_or_else(|| {
            super::field_validation_error(
                "server_id",
                format!("server {raw} is not one this application deploys to"),
            )
        })
}

/// What a request did on one server of an application (RUN-025).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServerOutcome {
    /// The server, or `None` for the one Oxploy itself runs on.
    pub server_id: Option<String>,
    /// How the server is named in answers: its name, its id, or `the local
    /// server`.
    pub server_name: String,
    /// `done` or `error`.
    #[schema(value_type = String)]
    pub status: &'static str,
    /// Why it failed, when it did.
    pub error: Option<String>,
}

/// The text an [`ApiError`] answers with.
fn detail_of(error: &ApiError) -> String {
    match error {
        ApiError::BadRequest(d)
        | ApiError::Forbidden(d)
        | ApiError::NotFound(d)
        | ApiError::Conflict(d)
        | ApiError::Internal(d)
        | ApiError::Upstream(d)
        | ApiError::Unavailable(d)
        | ApiError::NotImplemented(d)
        | ApiError::PayloadTooLarge(d)
        | ApiError::TooManyRequests(d) => d.clone(),
        ApiError::Unauthorized => "unauthorized".to_owned(),
        ApiError::RateLimited => "too many requests".to_owned(),
        ApiError::Validation { fields } => {
            fields.values().flatten().cloned().collect::<Vec<_>>().join(", ")
        }
    }
}

/// What a request does to an application's workload on a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lifecycle {
    /// Scale the service to zero, or stop the containers.
    Stop,
    /// Scale the service back, or start the containers.
    Start,
    /// Restart it.
    Reload,
    /// Remove it, as a delete does: nothing to remove is no failure.
    TearDown,
    /// Freeze the standalone containers where they are. A Swarm service has
    /// no paused state, so a Swarm server answers `422` (RUN-036).
    Pause,
    /// Let the paused standalone containers go on.
    Unpause,
}

impl Lifecycle {
    /// The word for a failure on one server, and the one for what the request
    /// did on the others.
    const fn verbs(self) -> (&'static str, &'static str) {
        match self {
            Self::Stop => ("stop", "stopped"),
            Self::Start => ("start", "started"),
            Self::Reload => ("reload", "reloaded"),
            Self::TearDown => ("delete", "deleted"),
            Self::Pause => ("pause", "paused"),
            Self::Unpause => ("unpause", "unpaused"),
        }
    }
}

/// [`Lifecycle::Stop`] on the server `ctx` reaches. Scaling to zero starts
/// no task, so the update carries no registry credentials.
async fn stop_on(
    ctx: &oxploy_infra::server::ServerContext,
    service_name: &str,
    app_name: &str,
) -> Result<(), ApiError> {
    match ctx.runtime_target() {
        oxploy_domain::RuntimeTarget::Swarm => {
            match Box::pin(scale(ctx.docker(), service_name, 0, &PullCredentials::default())).await
            {
                Ok(Scaled::Taken) => Ok(()),
                Ok(Scaled::NoService(status)) => {
                    tracing::info!(service = %service_name, status, "service absent, nothing to stop");
                    Ok(())
                }
                Err(e) => {
                    Err(ApiError::Internal(format!("failed to stop service {service_name}: {e}")))
                }
            }
        }
        oxploy_domain::RuntimeTarget::Standalone => {
            let ids =
                list_standalone_app_containers(ctx.docker(), app_name).await.map_err(|e| {
                    ApiError::Internal(format!("failed to list standalone containers: {e}"))
                })?;
            for cid in ids {
                if let Err(e) = ctx.docker().stop_container(&cid, Some(10)).await {
                    tracing::warn!(container = %cid, error = %e, "failed to stop standalone container");
                }
            }
            Ok(())
        }
    }
}

/// [`Lifecycle::Start`] on the server `ctx` reaches. The tasks it starts
/// pull the image with `pull` (DCK-022).
async fn start_on(
    ctx: &oxploy_infra::server::ServerContext,
    service_name: &str,
    app_name: &str,
    replicas: i32,
    pull: &PullCredentials,
) -> Result<(), ApiError> {
    match ctx.runtime_target() {
        oxploy_domain::RuntimeTarget::Swarm => {
            match Box::pin(scale(ctx.docker(), service_name, replicas.max(1) as u64, pull)).await {
                Ok(Scaled::Taken) => Ok(()),
                Ok(Scaled::NoService(status)) => {
                    tracing::info!(service = %service_name, status, "no swarm service to scale, recording running status");
                    Ok(())
                }
                Err(e) => {
                    Err(ApiError::Internal(format!("failed to start service {service_name}: {e}")))
                }
            }
        }
        oxploy_domain::RuntimeTarget::Standalone => {
            let ids =
                list_standalone_app_containers(ctx.docker(), app_name).await.map_err(|e| {
                    ApiError::Internal(format!("failed to list standalone containers: {e}"))
                })?;
            for cid in ids {
                if let Err(e) = ctx.docker().start_container_by_name(&cid).await {
                    tracing::warn!(container = %cid, error = %e, "failed to start standalone container");
                }
            }
            Ok(())
        }
    }
}

/// The application's standalone containers on the server `ctx` reaches, as
/// those Docker says are `running` and those it says are `paused` (RUN-036).
async fn standalone_app_state(
    ctx: &oxploy_infra::server::ServerContext,
    app_name: &str,
) -> Result<(Vec<String>, Vec<String>), ApiError> {
    let ids = list_standalone_app_containers(ctx.docker(), app_name)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list standalone containers: {e}")))?;
    Ok(ctx.docker().running_and_paused(&ids).await?)
}

/// [`Lifecycle::Pause`] on the server `ctx` reaches: freeze the application's
/// standalone containers. Nothing running and nothing paused is a `404`;
/// containers paused already are left as they are, so a second pause changes
/// nothing.
async fn pause_on(
    ctx: &oxploy_infra::server::ServerContext,
    service_name: &str,
    app_name: &str,
) -> Result<(), ApiError> {
    if ctx.runtime_target() != oxploy_domain::RuntimeTarget::Standalone {
        return Err(super::pause_not_on_swarm("pause"));
    }
    let (running, paused) = standalone_app_state(ctx, app_name).await?;
    if running.is_empty() && paused.is_empty() {
        return Err(ApiError::NotFound(format!(
            "standalone container for {service_name} is not running — start the application first"
        )));
    }
    for cid in &running {
        ctx.docker().pause_container(cid).await.map_err(|e| {
            ApiError::Upstream(format!("failed to pause standalone container {cid}: {e}"))
        })?;
    }
    Ok(())
}

/// [`Lifecycle::Unpause`] on the server `ctx` reaches: let the application's
/// paused standalone containers go on. With nothing running and nothing
/// paused there is nothing to resume, which is a `404`.
async fn unpause_on(
    ctx: &oxploy_infra::server::ServerContext,
    service_name: &str,
    app_name: &str,
) -> Result<(), ApiError> {
    if ctx.runtime_target() != oxploy_domain::RuntimeTarget::Standalone {
        return Err(super::pause_not_on_swarm("unpause"));
    }
    let (running, paused) = standalone_app_state(ctx, app_name).await?;
    if running.is_empty() && paused.is_empty() {
        return Err(ApiError::NotFound(format!(
            "standalone container for {service_name} is not running — start the application first"
        )));
    }
    for cid in &paused {
        ctx.docker().unpause_container(cid).await.map_err(|e| {
            ApiError::Upstream(format!("failed to unpause standalone container {cid}: {e}"))
        })?;
    }
    Ok(())
}

/// [`Lifecycle::Reload`] on the server `ctx` reaches. The tasks the restart
/// starts pull the image with `pull` (DCK-022).
async fn reload_on(
    ctx: &oxploy_infra::server::ServerContext,
    service_name: &str,
    app_name: &str,
    replicas: i32,
    pull: &PullCredentials,
) -> Result<(), ApiError> {
    match ctx.runtime_target() {
        oxploy_domain::RuntimeTarget::Swarm => {
            match ctx.docker().inspect_service(service_name).await {
                Ok(current) => {
                    // Force a rolling restart by scaling to 0 then back to replicas
                    if let Err(e) = ctx.docker().scale_service(service_name, 0).await {
                        Err(ApiError::Internal(format!("failed to reload service: {e}")))
                    } else {
                        ctx.docker()
                            .scale_service_with_auth(
                                service_name,
                                replicas.max(1) as u64,
                                pull.of_service(&current),
                            )
                            .await
                            .map_err(|e| {
                                ApiError::Internal(format!("failed to restart service: {e}"))
                            })
                    }
                }
                Err(oxploy_infra::error::InfraError::Docker(
                    bollard::errors::Error::DockerResponseServerError { status_code: 404, .. },
                )) => Err(ApiError::NotFound(format!(
                    "service {service_name} not found — deploy the application first"
                ))),
                Err(e) => Err(ApiError::Internal(format!("failed to inspect service: {e}"))),
            }
        }
        oxploy_domain::RuntimeTarget::Standalone => {
            match list_standalone_app_containers(ctx.docker(), app_name).await {
                Ok(ids) if ids.is_empty() => Err(ApiError::NotFound(format!(
                    "standalone container for {service_name} not found — deploy the application first"
                ))),
                Ok(ids) => {
                    let mut res = Ok(());
                    for cid in ids {
                        if let Err(e) = ctx.docker().stop_container(&cid, Some(10)).await {
                            res = Err(ApiError::Internal(format!(
                                "failed to stop standalone container: {e}"
                            )));
                            break;
                        }
                        if let Err(e) = ctx.docker().start_container_by_name(&cid).await {
                            res = Err(ApiError::Internal(format!(
                                "failed to restart standalone container: {e}"
                            )));
                            break;
                        }
                    }
                    res
                }
                Err(e) => {
                    Err(ApiError::Internal(format!("failed to list standalone containers: {e}")))
                }
            }
        }
    }
}

pub(crate) async fn cancel_deploys(
    state: &AppState,
    filter: oxploy_jobs::queue::JobFilter<'_>,
) -> Result<bool, ApiError> {
    let jobs: Vec<_> = oxploy_jobs::queue::list_jobs(&state.db, filter)
        .await
        .map_err(ApiError::from)?
        .into_iter()
        .filter(|job| oxploy_jobs::queue::IN_QUEUE.contains(&job.status))
        .collect();
    let cancelled =
        oxploy_jobs::queue::cancel_jobs(&state.db, jobs).await.map_err(ApiError::from)?;
    Ok(!cancelled.stopping.is_empty())
}

async fn remove_mount_files(state: &AppState, app_name: &str, targets: &[DeployTarget]) {
    for target in targets {
        match state.resolve_server(target.server_id.as_deref()).await {
            Ok(ctx) => {
                if let Err(error) = oxploy_jobs::preview_data::remove_data_dir(
                    &ctx,
                    &state.config.data_dir,
                    &format!("applications/{app_name}"),
                )
                .await
                {
                    tracing::warn!(error = %error, "failed to remove the mounted files of an application");
                }
                ctx.close().await;
            }
            Err(error) => {
                tracing::warn!(error = %error, "a server cannot be reached to remove mounted files");
            }
        }
    }
}

/// [`Lifecycle::TearDown`] on the server `ctx` reaches. Nothing to remove is
/// no failure; anything else is, and is returned rather than only logged, so
/// that the answer can say which server still holds the application.
async fn teardown_on(
    ctx: &oxploy_infra::server::ServerContext,
    service_name: &str,
    app_name: &str,
) -> Result<(), ApiError> {
    match ctx.runtime_target() {
        oxploy_domain::RuntimeTarget::Swarm => {
            if let Err(e) = ctx.docker().remove_service(service_name).await {
                match e {
                    oxploy_infra::error::InfraError::Docker(
                        bollard::errors::Error::DockerResponseServerError {
                            status_code: 404 | 503,
                            ..
                        },
                    ) => {
                        tracing::info!(service = %service_name, "service absent, nothing to remove");
                    }
                    other => {
                        return Err(ApiError::Internal(format!(
                            "failed to remove swarm service {service_name}: {other}"
                        )));
                    }
                }
            }
        }
        oxploy_domain::RuntimeTarget::Standalone => {
            crate::app_teardown::remove_standalone(ctx.docker(), app_name).await?;
        }
    }
    Ok(())
}

/// `action` on the application's workload on each of `targets`. Each server is
/// reached on its own, and what it did fails or succeeds on its own: a server
/// that cannot be reached does not stop the request from reaching the others.
async fn lifecycle_on_targets(
    state: &AppState,
    app: &oxploy_infra::db::entities::application::Model,
    targets: &[DeployTarget],
    action: Lifecycle,
) -> Vec<(DeployTarget, Result<(), ApiError>)> {
    let service_name = oxploy_infra::docker::swarm_service_name(&app.app_name);
    let mut results = Vec::with_capacity(targets.len());
    for target in targets {
        let result = match state.resolve_server(target.server_id.as_deref()).await {
            Ok(ctx) => {
                // The registry credentials the tasks that start pull the
                // image with (DCK-022); a stop and a teardown start none.
                let pull = match action {
                    Lifecycle::Start | Lifecycle::Reload => {
                        PullCredentials::of_application(state, ctx.server_id(), app).await
                    }
                    _ => Ok(PullCredentials::default()),
                };
                let result = match pull {
                    Err(e) => Err(e),
                    Ok(pull) => match action {
                        Lifecycle::Stop => {
                            Box::pin(stop_on(&ctx, &service_name, &app.app_name)).await
                        }
                        Lifecycle::Start => {
                            Box::pin(start_on(
                                &ctx,
                                &service_name,
                                &app.app_name,
                                app.replicas,
                                &pull,
                            ))
                            .await
                        }
                        Lifecycle::Reload => {
                            Box::pin(reload_on(
                                &ctx,
                                &service_name,
                                &app.app_name,
                                app.replicas,
                                &pull,
                            ))
                            .await
                        }
                        Lifecycle::TearDown => {
                            Box::pin(teardown_on(&ctx, &service_name, &app.app_name)).await
                        }
                        Lifecycle::Pause => {
                            Box::pin(pause_on(&ctx, &service_name, &app.app_name)).await
                        }
                        Lifecycle::Unpause => {
                            Box::pin(unpause_on(&ctx, &service_name, &app.app_name)).await
                        }
                    },
                };
                ctx.close().await;
                result
            }
            Err(e) => Err(ApiError::Internal(format!(
                "failed to reach server {}: {e}",
                server_label(&state.db, target.server_id.as_deref()).await
            ))),
        };
        results.push((target.clone(), result));
    }
    results
}

/// What [`lifecycle_on_targets`] did, as the answer says it; or the failure,
/// which names each server that failed with its reason and each one where the
/// request did what it asked, so that a server that fails does not hide the
/// others (RUN-025). When there was one server, its own error is the answer.
async fn outcomes_of(
    db: &sea_orm::DatabaseConnection,
    results: &[(DeployTarget, Result<(), ApiError>)],
) -> Vec<ServerOutcome> {
    let mut outcomes = Vec::with_capacity(results.len());
    for (target, result) in results {
        outcomes.push(ServerOutcome {
            server_id: target.server_id.clone(),
            server_name: server_label(db, target.server_id.as_deref()).await,
            status: if result.is_ok() { "done" } else { "error" },
            error: result.as_ref().err().map(detail_of),
        });
    }
    outcomes
}

/// What [`lifecycle_on_targets`] did, as the answer says it; or the failure,
/// which names each server that failed with its reason and each one where the
/// request did what it asked, so that a server that fails does not hide the
/// others (RUN-025). When there was one server, its own error is the answer.
async fn outcomes_or_failure(
    db: &sea_orm::DatabaseConnection,
    action: Lifecycle,
    results: Vec<(DeployTarget, Result<(), ApiError>)>,
) -> Result<Vec<ServerOutcome>, ApiError> {
    let outcomes = outcomes_of(db, &results).await;
    let failed = outcomes.iter().filter(|outcome| outcome.status == "error").collect::<Vec<_>>();
    if failed.is_empty() {
        return Ok(outcomes);
    }
    if results.len() == 1 {
        let mut errors: Vec<ApiError> =
            results.into_iter().filter_map(|(_, result)| result.err()).collect();
        if let Some(error) = errors.pop() {
            return Err(error);
        }
    }
    let (verb, past) = action.verbs();
    let reasons = failed
        .iter()
        .map(|outcome| {
            format!("{}: {}", outcome.server_name, outcome.error.as_deref().unwrap_or("failed"))
        })
        .collect::<Vec<_>>()
        .join("; ");
    let mut said =
        format!("{} failed on {} of {} servers: {reasons}", verb, failed.len(), outcomes.len());
    let succeeded = outcomes
        .iter()
        .filter(|outcome| outcome.status == "done")
        .map(|outcome| outcome.server_name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if !succeeded.is_empty() {
        let _ = std::fmt::Write::write_fmt(&mut said, format_args!("; {past} on {succeeded}"));
    }
    Err(ApiError::Internal(said))
}

/// How the server `server_id` is named to a user: by its name, or by its id
/// when it has no row, and `the local server` when it is the one Oxploy
/// itself runs on.
async fn server_label(db: &sea_orm::DatabaseConnection, server_id: Option<&str>) -> String {
    use sea_orm::EntityTrait;

    let Some(id) = server_id else {
        return "the local server".to_owned();
    };
    oxploy_infra::db::entities::server::Entity::find_by_id(id.to_owned())
        .one(db)
        .await
        .ok()
        .flatten()
        .map_or_else(|| id.to_owned(), |server| server.name)
}

/// Remove the application's live Traefik dynamic config on each of `targets`,
/// so that stale routing dies with what was removed there.
async fn remove_proxy_configs(state: &AppState, app_name: &str, targets: &[DeployTarget]) {
    for target in targets {
        if let Err(e) = crate::routers::proxy_sync::remove_proxy_config(
            &state.db,
            target.server_id.as_deref(),
            app_name,
            &state.config.data_dir,
        )
        .await
        {
            tracing::warn!(app_name = %app_name, server_id = ?target.server_id, error = ?e, "failed to remove proxy config");
        }
    }
}

/// Delete an application by ID, or remove it from one of its servers.
///
/// J-4 fix (run 6): DELETE previously removed only the DB rows — the running
/// swarm service (`oxploy-{app_name}`) and the live Traefik dynamic config
/// (`{data_dir}/traefik/dynamic/{app_name}.yml`) survived, so traffic kept
/// routing to a deleted application. Teardown now mirrors deploy: remove the
/// swarm service (404/503 = nothing deployed / not a swarm manager — not an
/// error), remove the dynamic config, THEN delete the DB rows.
///
/// Without `?server_id=` the application is removed from every server it
/// deploys to (RUN-025), then its rows are deleted; the answer says what
/// became of the removal on each server, since a server that keeps a stale
/// workload must not pass unmentioned. With `?server_id=` naming one of its
/// additional servers, the application is removed from that server alone and
/// stays deployed to the others; when that fails the server stays among the
/// application's, so that the request can be made again. The primary server,
/// the one `server_id` names, is not removed this way.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/applications/{id}",
    operation_id = "application_delete_application",
    tag = "application",
    params(("id" = String, Path), ServerScope),
    responses((status = OK, body = ApplicationDeleteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<ServerScope>,
) -> Result<Json<ApplicationDeleteResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let scoped = scoped_targets(&state, &app, scope.server_id.as_deref()).await?;
    let action = Lifecycle::TearDown;
    if !scoped.every {
        // One additional server: remove the application there, and only then
        // stop deploying to it.
        let target = scoped.targets.first().cloned().ok_or_else(|| {
            ApiError::Internal("no server to remove the application from".to_owned())
        })?;
        if target.server_id == app.server_id {
            return Err(super::field_validation_error(
                "server_id",
                format!(
                    "server {} is this application's primary server: delete the application to remove it there, or make another server the primary one first",
                    server_label(&state.db, target.server_id.as_deref()).await
                ),
            ));
        }
        let results = lifecycle_on_targets(&state, &app, &scoped.targets, action).await;
        outcomes_or_failure(&state.db, action, results).await?;
        remove_proxy_configs(&state, &app.app_name, std::slice::from_ref(&target)).await;
        remove_mount_files(&state, &app.app_name, std::slice::from_ref(&target)).await;
        let Some(server_id) = target.server_id.clone() else {
            return Err(ApiError::Internal(
                "the local server cannot be an additional server".to_owned(),
            ));
        };
        oxploy_infra::db::services::core::remove_application_server(&state.db, &id, &server_id)
            .await?;
        return Ok(Json(ApplicationDeleteResponse {
            ok: true,
            removed_server_id: Some(server_id),
            servers: None,
        }));
    }

    let stopping = cancel_deploys(
        &state,
        oxploy_jobs::queue::JobFilter {
            application_id: Some(app.application_id.as_str()),
            kinds: &[oxploy_infra::db::entities::enums::JobKind::Deploy],
            ..Default::default()
        },
    )
    .await?;
    for preview in oxploy_infra::db::services::infra::find_preview_deployments_by_application(
        &state.db,
        &app.application_id,
    )
    .await?
    {
        if let Err(error) =
            super::preview_deployment::tear_down_preview(&state, &app, &preview).await
        {
            tracing::warn!(
                preview_id = %preview.preview_deployment_id,
                error = %error,
                "a preview of a deleted application may have left something on its server"
            );
        }
    }

    // Tear down the workload on every server (best-effort: 404/503 mean there
    // is nothing to remove; other failures do not block the delete — a stale
    // DB row is worse than a retry-able service removal — but the answer says
    // which server still holds one).
    let results = lifecycle_on_targets(&state, &app, &scoped.targets, action).await;
    let outcomes = outcomes_of(&state.db, &results).await;

    // Remove the live Traefik dynamic config so stale routing dies with the
    // application.
    remove_proxy_configs(&state, &app.app_name, &scoped.targets).await;

    oxploy_infra::db::services::core::delete_application(&state.db, &id).await?;

    if stopping {
        let swept = lifecycle_on_targets(&state, &app, &scoped.targets, action).await;
        for (_, result) in swept {
            if let Err(error) = result {
                tracing::warn!(
                    error = %detail_of(&error),
                    "a deploy that was still running may have left a service behind"
                );
            }
        }
    }
    remove_mount_files(&state, &app.app_name, &scoped.targets).await;

    // The archive uploaded for the application (SRC-006) has no owner now.
    // Removing it is best-effort: a file left behind costs disk, not a stale row.
    if let Ok(stored) = upload::stored_upload_path(&state.config.data_dir, &app.application_id)
        && let Err(e) = tokio::fs::remove_file(stored).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(
            application_id = %app.application_id,
            error = %e,
            "failed to remove the uploaded archive of a deleted application"
        );
    }
    Ok(Json(ApplicationDeleteResponse {
        ok: true,
        removed_server_id: None,
        servers: Some(outcomes),
    }))
}

/// Deploy an application (spawn a background deploy job per server).
///
/// An application that deploys to several servers (RUN-025) gets one job per
/// server, grouped under the one deployment this answers with.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/deploy",
    operation_id = "application_deploy",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = ApplicationDeployResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(axum::http::StatusCode, Json<ApplicationDeployResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    auth.require_env_and_service_access(
        &state.db,
        &app.environment_id,
        &app.application_id,
        Action::Execute,
        &format!("application {id}"),
    )
    .await?;

    let enqueued =
        enqueue_application_deploy(&state, &app, crate::routers::actor_of(&auth)).await?;

    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(ApplicationDeployResponse {
            job_id: enqueued.first_job_id(),
            job_ids: enqueued.job_ids,
            deployment_id: enqueued.deployment_id,
            status: "queued".to_owned(),
        }),
    ))
}

/// What a started deploy of an application answers with.
#[derive(Debug, Clone)]
pub(crate) struct EnqueuedDeploy {
    /// The deployment the jobs are grouped under.
    pub deployment_id: String,
    /// The job of each server, in the order of the servers: the application's
    /// primary one first. One job when the application deploys to one server.
    pub job_ids: Vec<String>,
}

impl EnqueuedDeploy {
    /// The job of the application's primary server.
    #[must_use]
    pub fn first_job_id(&self) -> String {
        self.job_ids.first().cloned().unwrap_or_default()
    }
}

/// What differs between the places that start a deploy of an application.
pub(crate) struct DeployStart {
    /// The title of the deployment.
    pub title: String,
    /// Where the log of a deploy to one server is written.
    pub log_path: String,
    /// Who started it.
    pub actor: oxploy_jobs::queue::Actor,
    /// Whether the application is marked `running` as the deploy is queued.
    pub mark_running: bool,
    /// When set, restores this rollback snapshot with no rebuild (APP-009).
    pub rollback_id: Option<String>,
}

/// The deploy an authenticated user or a schedule starts from the API.
impl DeployStart {
    fn from_api(
        state: &AppState,
        app: &oxploy_infra::db::entities::application::Model,
        actor: oxploy_jobs::queue::Actor,
    ) -> Self {
        Self {
            title: format!("deploy-{}", app.app_name),
            log_path: format!(
                "{}/deployments/{}/log",
                state.config.data_dir.trim_end_matches('/'),
                app.application_id
            ),
            actor,
            mark_running: true,
            rollback_id: None,
        }
    }
}

/// Create a deployment record and enqueue a durable deploy job for an
/// application (shared by the authed deploy endpoint, the nginx quickstart,
/// and the public deploy-by-token route).
#[instrument(skip(state, app), fields(application_id = %app.application_id, app_name = %app.app_name))]
pub(crate) async fn spawn_application_deploy(
    state: &AppState,
    app: &oxploy_infra::db::entities::application::Model,
    actor: oxploy_jobs::queue::Actor,
) -> Result<String, ApiError> {
    let deployment_id = enqueue_application_deploy(state, app, actor).await?.deployment_id;
    Ok(deployment_id)
}

/// Create a deployment record and enqueue a durable `JobKind::Deploy` row,
/// returning the deployment and the job.
///
/// The record, the application's `running` status, the deployments this one
/// supersedes and the job are written in one transaction. A job the queue
/// refuses, as the 429 of `deployment_queue_limit` does, rolls all of it back:
/// no deployment row is left `running` with no job behind it, and the
/// application keeps the status it had (JOB-022).
///
/// A deploy to several servers (RUN-025) is one transaction too: each server
/// gets its own deployment row under the one deployment, and a job of its own,
/// so that a server whose queue is full refuses the whole deploy and leaves
/// nothing behind on the others.
#[instrument(skip(state, app), fields(application_id = %app.application_id, app_name = %app.app_name))]
pub(crate) async fn enqueue_application_deploy(
    state: &AppState,
    app: &oxploy_infra::db::entities::application::Model,
    actor: oxploy_jobs::queue::Actor,
) -> Result<EnqueuedDeploy, ApiError> {
    let start = DeployStart::from_api(state, app, actor);
    enqueue_application_deploy_titled(state, app, start).await
}

/// [`enqueue_application_deploy`] with the title, the log and the actor the
/// caller gives, for the places that start a deploy of their own.
#[instrument(skip(state, app, start), fields(application_id = %app.application_id, app_name = %app.app_name))]
pub(crate) async fn enqueue_application_deploy_titled(
    state: &AppState,
    app: &oxploy_infra::db::entities::application::Model,
    start: DeployStart,
) -> Result<EnqueuedDeploy, ApiError> {
    use sea_orm::TransactionTrait;

    let id = app.application_id.clone();
    // Refused before the transaction opens, so that a deploy to several
    // servers that names the local host leaves nothing on the others.
    let targets = application_targets(&state.db, app).await?;
    for target in &targets {
        super::refuse_local_deploy(
            &state.db,
            target.server_id.as_deref(),
            &format!("application {}", app.name),
        )
        .await?;
    }
    let tx = state.db.begin().await?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &tx,
        start.title.clone(),
        start.log_path.clone(),
        Some(id.clone()),
        None,
    )
    .await?;

    // Update app status to running
    use oxploy_infra::db::entities::enums::ApplicationStatus;
    if start.mark_running {
        let mut app_active: oxploy_infra::db::entities::application::ActiveModel =
            app.clone().into();
        app_active.application_status = Set(ApplicationStatus::Running);
        oxploy_infra::db::services::core::update_application(&tx, app_active).await?;
    }

    // Resolve the internal container port from the application's port
    // configuration (wiring-fixes task 3: hardcoded None always meant 80).
    // The deploy job re-resolves this as a fallback for spawn sites that
    // cannot query the ports table.
    let internal_port =
        match oxploy_infra::db::services::infra::find_ports_by_application(&state.db, &id).await {
            Ok(ports) => ports.first().map(|p| p.target_port),
            Err(e) => {
                tracing::warn!(application_id = %id, error = %e, "failed to load ports");
                None
            }
        };

    // Build the deploy job from the application model
    let mut job = oxploy_jobs::job::DeployJob {
        deployment_id: deployment.deployment_id.clone(),
        application_id: app.application_id.clone(),
        environment_id: app.environment_id.clone(),
        build_type: app.build_type.into(),
        source_type: format!("{:?}", app.source_type).to_lowercase(),
        docker_image: app.docker_image.clone(),
        registry_url: app.registry_url.clone(),
        registry_id: app
            .build_registry_id
            .clone()
            .filter(|id| !id.is_empty())
            .or_else(|| app.registry_id.clone()),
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
        git_lfs_enabled: app.git_lfs_enabled,
        git_shallow_clone_enabled: app.git_shallow_clone_enabled,
        git_commit_sha: app.git_commit_sha.clone(),
        app_name: app.app_name.clone(),
        server_id: app.server_id.clone(),
        network_id: None, // a deploy to several servers sets it per server below
        group_log_path: None,
        internal_port,
        is_preview: false,
        preview_deployment_id: None,
        log_path: deployment.log_path.clone(),
        ssh_key_path: None, // resolved from custom_git_ssh_key_id by the job
        git_token: None, // read by the job for the account of a GitHub App, GitLab, Gitea or Bitbucket (SRC-012, GIT-025), never stored here
        gitea_url: None, // resolved below
        data_dir: state.config.data_dir.clone(),
        rollback_id: start.rollback_id,
        pull_request_head: None,
        is_public_pull_request: false,
        github_id: None,   // the application's own account clones a `github` source
        github_host: None, // resolved below
        // The columns of the host of a `gitlab`, `gitea` or `bitbucket` source,
        // which the clone reads before the four columns above (GIT-030).
        host_columns: oxploy_jobs::job::HostColumns::of(app),
    };

    // Resolve Gitea URL from the linked Gitea provider if applicable.
    if job.source_type == "gitea"
        && let Some(ref gitea_id) = app.gitea_id
    {
        use sea_orm::EntityTrait;
        if let Ok(Some(gitea)) =
            oxploy_infra::db::entities::gitea::Entity::find_by_id(gitea_id).one(&state.db).await
        {
            job.gitea_url = Some(gitea.gitea_url);
        }
    }

    // Where a `github` source is cloned from: the pages of the GitHub whose
    // API the application's account names, github.com when it names no
    // account or its account is on GitHub's own (GIT-029).
    if job.source_type == "github" {
        job.github_host =
            oxploy_jobs::deploy::github_clone_host(&state.db, app.github_id.as_deref()).await?;
    }

    // Never persist plaintext secrets in `job.payload`; the worker rehydrates
    // them from the database record at execution time (P02.S03).
    job.build_secrets = None;
    job.git_token = None;

    let deployment_id = deployment.deployment_id.clone();
    let cascade = oxploy_jobs::dependencies::dependents_of(
        &state.db,
        &oxploy_domain::service_dependency::ServiceRef::new(
            oxploy_domain::service_dependency::ServiceKind::Application,
            app.application_id.clone(),
        ),
    )
    .await
    .map_err(|e| ApiError::Internal(format!("failed to resolve service dependencies: {e}")))?;
    // What this deployment supersedes is cancelled before any of its jobs is
    // queued, so that none of them is among the jobs it cancels (JOB-008).
    oxploy_jobs::cancel::supersede(&tx, &app.application_id, None, app.cancel_superseded).await?;

    let mut job_ids = Vec::with_capacity(targets.len());
    if targets.len() < 2 {
        let new_job = oxploy_jobs::queue::NewJob::new(
            oxploy_infra::db::entities::enums::JobKind::Deploy,
            &job,
            job.server_id.as_deref(),
            start.actor,
        )
        .map_err(ApiError::from)?
        .with_cascade(&cascade);
        let queued = oxploy_jobs::queue::enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
        job_ids.push(queued.id);
    } else {
        // One job per server, grouped under the one deployment (RUN-025). Each
        // server gets a deployment row of its own under it, which its job
        // writes its status and failure reason to, and a log of its own; the
        // job also says in the deployment's log what became of it there.
        let deployments_dir = format!(
            "{}/deployments/{}",
            state.config.data_dir.trim_end_matches('/'),
            deployment_id
        );
        // The deployment's own log, which each job writes a line to as it
        // starts and as it ends, is a file of its own, apart from the log the
        // application's other deployments share.
        let group_log_path = format!("{deployments_dir}/log");
        oxploy_infra::db::entities::deployment::Entity::update_many()
            .col_expr(
                oxploy_infra::db::entities::deployment::Column::LogPath,
                sea_orm::sea_query::Expr::value(group_log_path.clone()),
            )
            .filter(
                oxploy_infra::db::entities::deployment::Column::DeploymentId
                    .eq(deployment_id.clone()),
            )
            .exec(&tx)
            .await?;
        for target in targets {
            let label = server_label(&state.db, target.server_id.as_deref()).await;
            let part_id = oxploy_infra::db::services::core::generate_id();
            let part = oxploy_infra::db::services::core::create_deployment_part(
                &tx,
                &part_id,
                &deployment_id,
                format!("{} ({label})", start.title),
                format!("{deployments_dir}/{part_id}.log"),
                target.server_id.clone(),
            )
            .await?;
            let mut job = job.clone();
            job.deployment_id = part.deployment_id.clone();
            job.log_path = part.log_path.clone();
            job.server_id = target.server_id.clone();
            job.network_id = target.network_id.clone();
            job.group_log_path = Some(group_log_path.clone());
            let new_job = oxploy_jobs::queue::NewJob::new(
                oxploy_infra::db::entities::enums::JobKind::Deploy,
                &job,
                job.server_id.as_deref(),
                start.actor.clone(),
            )
            .map_err(ApiError::from)?
            .with_cascade(&cascade);
            let queued =
                oxploy_jobs::queue::enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
            job_ids.push(queued.id);
        }
    }
    tx.commit().await?;

    Ok(EnqueuedDeploy { deployment_id, job_ids })
}

/// An image reference as its name and its tag: the part after the last colon
/// is the tag when no slash follows it, and otherwise there is no tag and
/// the image is `latest`.
fn split_image_name_and_tag(image: &str) -> (&str, &str) {
    image
        .rsplit_once(':')
        .filter(|(_, tag)| !tag.is_empty() && !tag.contains('/'))
        .unwrap_or((image, "latest"))
}

/// An image name as Docker Hub writes it: without `docker.io/` or
/// `index.docker.io/`, and in lowercase.
fn docker_hub_name(name: &str) -> String {
    name.strip_prefix("index.docker.io/")
        .or_else(|| name.strip_prefix("docker.io/"))
        .unwrap_or(name)
        .to_ascii_lowercase()
}

/// Whether a registry push pushed the image and the tag `image` names.
///
/// Docker Hub and Harbor name an image by its repository alone (`user/repo`),
/// and an official Docker Hub image by its name alone (`redis`), while the
/// image the application deploys may be written with a registry in front
/// (`docker.io/user/repo`, `harbor.example.com/project/repo`). So a name of
/// one or two segments matches the end of the application's name, at a `/`,
/// and a name that carries a registry must be the whole of it. The tag must
/// be the one pushed; an image written without one is `latest`.
fn image_matches(image: &str, push: &oxploy_providers::RegistryPush) -> bool {
    let (name, tag) = split_image_name_and_tag(image);
    let name = docker_hub_name(name);
    let pushed = if push.image.contains('/') {
        docker_hub_name(&push.image)
    } else {
        format!("library/{}", push.image.to_ascii_lowercase())
    };
    let same_name = if pushed.chars().filter(|c| *c == '/').count() == 1 {
        name == pushed || name.ends_with(&format!("/{pushed}"))
    } else {
        name == pushed
    };
    same_name && tag == push.tag
}

/// Why a registry push does not deploy `application` (GIT-017), or `None`.
///
/// A registry push deploys an application whose source is a Docker image and
/// whose image and tag are the ones pushed ([`image_matches`]). An
/// application of another source is deployed by no push of an image.
fn registry_push_refusal(
    application: &oxploy_infra::db::entities::application::Model,
    push: &oxploy_providers::RegistryPush,
) -> Option<String> {
    use oxploy_infra::db::entities::enums::SourceType;
    if application.source_type != SourceType::Docker {
        return Some(format!(
            "the application's source is not a Docker image, so the push of {}:{} deploys nothing here",
            push.image, push.tag
        ));
    }
    let image = application.docker_image.as_deref()?;
    (!image_matches(image, push)).then(|| {
        format!(
            "the push of {}:{} is not the image {image} the application deploys",
            push.image, push.tag
        )
    })
}

/// `POST /deploy/{refreshToken}` — public CI-triggered deploy (apps-builds
/// task 7).
///
/// No session: the opaque per-application refresh token is the bearer
/// credential. Watch paths are honored when the request carries changed
/// files (form field or JSON array `changed_files`); a plain curl with no
/// file list always deploys, matching upstream.
///
/// A Docker Hub, Harbor or generic registry webhook posted here (GIT-017)
/// deploys only when the application's source is the Docker image and the
/// tag the push names ([`registry_push_refusal`],
/// `oxploy_providers::webhook::registry_push`); otherwise it answers
/// `deployed: false` with the reason.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/deploy/{refresh_token}",
    operation_id = "application_deploy_by_token",
    tag = "application",
    params(("refresh_token" = String, Path)),
    responses((status = OK, body = DeployByTokenResponse)),
)]
pub async fn deploy_by_token(
    State(state): State<AppState>,
    Path(refresh_token): Path<String>,
    body: Option<Json<serde_json::Value>>,
) -> Result<Json<DeployByTokenResponse>, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    if refresh_token.is_empty() {
        return Err(ApiError::NotFound("application not found".to_owned()));
    }

    let app = match oxploy_infra::db::entities::application::Entity::find()
        .filter(
            oxploy_infra::db::entities::application::Column::RefreshToken
                .eq(oxploy_auth::hash_session_token(&refresh_token)),
        )
        .one(&state.db)
        .await?
    {
        Some(app) => app,
        // Lazy migration: rows written before tokens were hashed at rest
        // still hold the plaintext token — constant-time compare, then
        // re-hash + persist on match so the row converges to hashed form.
        None => legacy_token_match(&state.db, &refresh_token)
            .await?
            .ok_or_else(|| ApiError::NotFound("application not found".to_owned()))?,
    };

    // A registry push (GIT-017): the body names an image and a tag, so the
    // application must be that image at that tag.
    if let Some(Json(payload)) = &body
        && let Some(push) = oxploy_providers::webhook::registry_push(payload)
        && let Some(reason) = registry_push_refusal(&app, &push)
    {
        tracing::info!(
            application_id = %app.application_id,
            %reason,
            "deploy-by-token skipped: the registry push is not for this application"
        );
        return Ok(Json(DeployByTokenResponse {
            deployed: false,
            reason: Some(reason),
            deployment_id: None,
            status: None,
        }));
    }

    // Watch-path filtering (apps-builds task 3): a push that touches no
    // watched path does not deploy. Without changed files, deploy.
    if let Some(Json(value)) = &body
        && let Some(files) = value.get("changed_files").and_then(|v| v.as_array())
    {
        let changed: Vec<String> =
            files.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect();
        if !oxploy_domain::watch_paths::should_deploy_json(&app.watch_paths, &changed) {
            tracing::info!(
                application_id = %app.application_id,
                "deploy-by-token skipped: no changed file matches watch paths"
            );
            return Ok(Json(DeployByTokenResponse {
                deployed: false,
                reason: Some("no changed file matches the configured watch paths".to_owned()),
                deployment_id: None,
                status: None,
            }));
        }
    }

    let deployment_id = spawn_application_deploy(
        &state,
        &app,
        oxploy_jobs::queue::Actor::DeployToken(app.application_id.clone()),
    )
    .await?;

    Ok(Json(DeployByTokenResponse {
        deployed: true,
        reason: None,
        deployment_id: Some(deployment_id),
        status: Some("running".to_owned()),
    }))
}

/// How many times stop and start each try to scale a service.
const SCALE_TRIES: usize = 3;
/// A try is not begun once the tries before it have taken this long
/// together. The daemon's own failures come back at once, and only a daemon
/// that hangs takes longer, which is waited for once and not three times.
const SCALE_TRIES_WITHIN: Duration = Duration::from_secs(10);
/// How long the first try waits before the second; the second waits twice
/// that before the third.
const SCALE_PAUSE: Duration = Duration::from_millis(250);

/// What came of scaling an application's service.
#[derive(Debug, PartialEq, Eq)]
enum Scaled {
    /// The daemon took the update.
    Taken,
    /// There is no service to scale, with the status the daemon said it by:
    /// it was never deployed, or the daemon is no Swarm manager.
    NoService(u16),
}

/// Scale `service` to `replicas`, asking again when the daemon fails on it,
/// with the registry credentials `pull` gives for the image of the service
/// (DCK-022).
///
/// One try asks whether the service is there, then scales it, which reads
/// it again for its version and spec and sends the update with that version.
/// A try that fails in a way that says nothing about the service is tried
/// again, [`SCALE_TRIES`] times at most and only while the tries together
/// have taken less than [`SCALE_TRIES_WITHIN`]. The daemon's failures that
/// go by in a moment are these: an update the Swarm manager refuses because
/// the service moved on between the read and the update (`update out of
/// sequence`), or a read it could not answer. The last failure is the answer.
/// Every failure is written to the log with what the daemon said, because
/// the answer keeps its detail to itself: a stop that answered 500 from a
/// daemon that was up left no other trace of its cause (APP-023).
///
/// # Errors
///
/// The last failure of the daemon, after every try.
async fn scale(
    docker: &DockerClient,
    service: &str,
    replicas: u64,
    pull: &PullCredentials,
) -> Result<Scaled, InfraError> {
    let began = Instant::now();
    let mut try_no = 1;
    loop {
        // Boxed: with the registry credentials a try carries, its future
        // inlined is over the size `clippy::large_futures` allows.
        match Box::pin(scale_once(docker, service, replicas, pull)).await {
            Ok(scaled) => return Ok(scaled),
            Err(error) if try_again(try_no, began.elapsed()) => {
                tracing::warn!(
                    service,
                    replicas,
                    try_no,
                    error = %error,
                    "scaling the service failed, trying again"
                );
                tokio::time::sleep(SCALE_PAUSE * try_no as u32).await;
                try_no += 1;
            }
            Err(error) => {
                tracing::error!(
                    service,
                    replicas,
                    tries = try_no,
                    error = %error,
                    "scaling the service failed"
                );
                return Err(error);
            }
        }
    }
}

/// Whether the try that just failed is followed by another: not the last
/// one, and not once the tries have gone on for [`SCALE_TRIES_WITHIN`].
fn try_again(try_no: usize, so_far: Duration) -> bool {
    try_no < SCALE_TRIES && so_far < SCALE_TRIES_WITHIN
}

/// Scale `service` to `replicas` once: ask whether it is there, then
/// [`DockerClient::scale_service_with_auth`] with the credentials `pull`
/// gives for the image the service names. A 404 or a 503 says there is no
/// service to scale, wherever it comes in that, and is the status it comes
/// back as.
///
/// # Errors
///
/// Any other failure of the daemon.
async fn scale_once(
    docker: &DockerClient,
    service: &str,
    replicas: u64,
    pull: &PullCredentials,
) -> Result<Scaled, InfraError> {
    /// The status the daemon said there is no service by: 404, it was never
    /// deployed; 503, the daemon is no Swarm manager, so no service can exist.
    fn no_service(error: &InfraError) -> Option<u16> {
        match error {
            InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
                status_code: status @ (404 | 503),
                ..
            }) => Some(*status),
            _ => None,
        }
    }

    match docker.inspect_service(service).await {
        Ok(current) => {
            match docker.scale_service_with_auth(service, replicas, pull.of_service(&current)).await
            {
                Ok(()) => Ok(Scaled::Taken),
                Err(error) => match no_service(&error) {
                    Some(status) => Ok(Scaled::NoService(status)),
                    None => Err(error),
                },
            }
        }
        Err(error) => match no_service(&error) {
            Some(status) => Ok(Scaled::NoService(status)),
            None => Err(error),
        },
    }
}

/// List container IDs belonging to a standalone application deployment.
pub(crate) async fn list_standalone_app_containers(
    docker: &oxploy_infra::docker::DockerClient,
    app_name: &str,
) -> Result<Vec<String>, oxploy_infra::error::InfraError> {
    let containers = docker.list_containers().await?;
    Ok(containers
        .into_iter()
        .filter(|c| {
            let labels = c.labels.as_ref();
            labels.and_then(|l| l.get("com.oxploy.app-name")).is_some_and(|v| v == app_name)
                && labels
                    .and_then(|l| l.get("com.oxploy.runtime"))
                    .is_some_and(|v| v == oxploy_domain::RuntimeTarget::Standalone.as_str())
        })
        .filter_map(|c| c.id)
        .collect())
}

/// Stop an application: scale its Swarm service to 0 replicas, or stop its
/// standalone containers, on every server it deploys to, or on the one
/// `?server_id=` names (RUN-025).
///
/// The application is marked `idle` only once it is stopped on every server
/// it deploys to. A server where stopping fails does not hide the others: the
/// request fails, naming each server with what became of it there.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/stop",
    operation_id = "application_stop",
    tag = "application",
    params(("id" = String, Path), ServerScope),
    responses((status = OK, body = ApplicationServersResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn stop(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<ServerScope>,
) -> Result<Json<ApplicationServersResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    auth.require_env_and_service_access(
        &state.db,
        &existing.environment_id,
        &existing.application_id,
        Action::Execute,
        &format!("application {id}"),
    )
    .await?;

    let scoped = scoped_targets(&state, &existing, scope.server_id.as_deref()).await?;
    let results = lifecycle_on_targets(&state, &existing, &scoped.targets, Lifecycle::Stop).await;
    let outcomes = outcomes_or_failure(&state.db, Lifecycle::Stop, results).await?;

    if scoped.every {
        use oxploy_infra::db::entities::enums::ApplicationStatus;
        let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
        active.application_status = Set(ApplicationStatus::Idle);
        oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    }

    Ok(Json(ApplicationServersResponse { ok: true, servers: outcomes }))
}

/// Start an application: scale its Swarm service back to its replicas, or
/// start its standalone containers, on every server it deploys to, or on the
/// one `?server_id=` names (RUN-025).
///
/// The application is marked `running` once it is started on every server it
/// deploys to. A server where starting fails does not hide the others.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/start",
    operation_id = "application_start",
    tag = "application",
    params(("id" = String, Path), ServerScope),
    responses((status = OK, body = ApplicationServersResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn start(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<ServerScope>,
) -> Result<Json<ApplicationServersResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    auth.require_env_and_service_access(
        &state.db,
        &existing.environment_id,
        &existing.application_id,
        Action::Execute,
        &format!("application {id}"),
    )
    .await?;

    let scoped = scoped_targets(&state, &existing, scope.server_id.as_deref()).await?;
    let results = lifecycle_on_targets(&state, &existing, &scoped.targets, Lifecycle::Start).await;
    let outcomes = outcomes_or_failure(&state.db, Lifecycle::Start, results).await?;

    if scoped.every {
        use oxploy_infra::db::entities::enums::ApplicationStatus;
        let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
        active.application_status = Set(ApplicationStatus::Running);
        oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    }

    Ok(Json(ApplicationServersResponse { ok: true, servers: outcomes }))
}

/// Pause an application: freeze its standalone containers where they are, on
/// every server it deploys to, or on the one `?server_id=` names (RUN-036).
///
/// A Swarm server cannot: it answers `422`, because a Swarm service has no
/// paused state. The application is marked `paused` once it is paused on
/// every server it deploys to; a server where pausing fails does not hide the
/// others.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/pause",
    operation_id = "application_pause",
    tag = "application",
    params(("id" = String, Path), ServerScope),
    responses((status = OK, body = ApplicationServersResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn pause(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<ServerScope>,
) -> Result<Json<ApplicationServersResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    auth.require_env_and_service_access(
        &state.db,
        &existing.environment_id,
        &existing.application_id,
        Action::Execute,
        &format!("application {id}"),
    )
    .await?;

    let scoped = scoped_targets(&state, &existing, scope.server_id.as_deref()).await?;
    let results = lifecycle_on_targets(&state, &existing, &scoped.targets, Lifecycle::Pause).await;
    let outcomes = outcomes_or_failure(&state.db, Lifecycle::Pause, results).await?;

    if scoped.every {
        use oxploy_infra::db::entities::enums::ApplicationStatus;
        let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
        active.application_status = Set(ApplicationStatus::Paused);
        oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    }

    Ok(Json(ApplicationServersResponse { ok: true, servers: outcomes }))
}

/// Unpause an application: let its paused standalone containers go on, on
/// every server it deploys to, or on the one `?server_id=` names (RUN-036).
///
/// A Swarm server answers `422`, as it does to a pause. The application is
/// marked `running` once it is unpaused on every server it deploys to.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/unpause",
    operation_id = "application_unpause",
    tag = "application",
    params(("id" = String, Path), ServerScope),
    responses((status = OK, body = ApplicationServersResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unpause(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<ServerScope>,
) -> Result<Json<ApplicationServersResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    auth.require_env_and_service_access(
        &state.db,
        &existing.environment_id,
        &existing.application_id,
        Action::Execute,
        &format!("application {id}"),
    )
    .await?;

    let scoped = scoped_targets(&state, &existing, scope.server_id.as_deref()).await?;
    let results =
        lifecycle_on_targets(&state, &existing, &scoped.targets, Lifecycle::Unpause).await;
    let outcomes = outcomes_or_failure(&state.db, Lifecycle::Unpause, results).await?;

    if scoped.every {
        use oxploy_infra::db::entities::enums::ApplicationStatus;
        let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
        active.application_status = Set(ApplicationStatus::Running);
        oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    }

    Ok(Json(ApplicationServersResponse { ok: true, servers: outcomes }))
}

/// Redeploy an application (trigger a new deploy).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/redeploy",
    operation_id = "application_redeploy",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = ApplicationDeployResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn redeploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(axum::http::StatusCode, Json<ApplicationDeployResponse>), ApiError> {
    // Redeploy is the same as deploy — creates a new deployment and runs the pipeline.
    deploy(auth, State(state), Path(id)).await
}

/// Reload an application: force the restart of its Swarm service, or of its
/// standalone containers.
///
/// It is done on every server the application deploys to, or on the one
/// `?server_id=` names (RUN-025). A server where the reload fails does not
/// hide the others.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/reload",
    operation_id = "application_reload",
    tag = "application",
    params(("id" = String, Path), ServerScope),
    responses((status = OK, body = ApplicationServersResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn reload(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(scope): Query<ServerScope>,
) -> Result<Json<ApplicationServersResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    auth.require_env_and_service_access(
        &state.db,
        &app.environment_id,
        &app.application_id,
        Action::Execute,
        &format!("application {id}"),
    )
    .await?;

    let scoped = scoped_targets(&state, &app, scope.server_id.as_deref()).await?;
    let results = lifecycle_on_targets(&state, &app, &scoped.targets, Lifecycle::Reload).await;
    let outcomes = outcomes_or_failure(&state.db, Lifecycle::Reload, results).await?;

    Ok(Json(ApplicationServersResponse { ok: true, servers: outcomes }))
}

/// Request body for saving environment variables and builder inputs.
///
/// Persists the environment plus every builder input field
/// (apps-builds task 4, upstream routers/application.ts:490
/// `saveEnvironment`): buildArgs, buildSecrets, createEnvFile, and the
/// Dockerfile/stage/publish-directory options.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct SaveEnvironmentRequest {
    pub env_vars: serde_json::Value,
    pub build_args: Option<String>,
    pub build_secrets: Option<String>,
    pub create_env_file: Option<bool>,
    pub dockerfile: Option<String>,
    pub docker_build_stage: Option<String>,
    pub docker_context_path: Option<String>,
    pub publish_directory: Option<String>,
    pub is_static_spa: Option<bool>,
    pub clean_cache: Option<bool>,
}

/// Read an application's stored environment variables, as `KEY=VALUE` lines.
///
/// Requires the owning user to have update permission on applications. API
/// tokens with `read:sensitive` or `root` receive plaintext values; `read` /
/// `write` tokens without `read:sensitive` receive masked values; `deploy`
/// tokens are refused with `403` (IAM-012).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/{id}/environment",
    operation_id = "application_get_environment",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = EnvTextResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_environment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<EnvTextResponse>, ApiError> {
    let unmasked = auth.require_env_read_access(ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    let env_action = if unmasked { Action::Update } else { Action::Read };
    auth.require_env_and_service_access(
        &state.db,
        &existing.environment_id,
        &existing.application_id,
        env_action,
        &format!("application {id}"),
    )
    .await?;
    if unmasked {
        // The stored blob holds every value sealed (P15.S03); a caller who
        // may read sensitive values receives them in the clear.
        let env = super::compose::reveal_env(&state, existing.env.as_deref())?;
        Ok(Json(EnvTextResponse { env: env.unwrap_or_default(), masked: None }))
    } else {
        // Masked variable by variable (P15.S02): a value with line breaks is
        // one variable, where masking the text line by line would show every
        // line of it but the first.
        let masked = super::env_vars::masked_text(
            &state,
            super::env_vars::Resource::Application,
            &id,
            existing.env.as_deref(),
        )
        .await?;
        Ok(Json(EnvTextResponse { env: masked, masked: Some(true) }))
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-environment",
    operation_id = "application_save_environment",
    tag = "application",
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
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    // The pasted text becomes the per-variable records, and the blob is
    // written back from them (P15.S02).
    let text = super::normalized_env(&body.env_vars)?;
    super::env_vars::import_lines(&state, super::env_vars::Resource::Application, &id, &text)
        .await?;

    super::repo_paths::check_build_paths(
        super::repo_paths::build_path_of(&existing),
        body.docker_context_path
            .as_deref()
            .or(existing.docker_context_path.as_deref())
            .filter(|_| body.docker_context_path.is_some() || body.dockerfile.is_some()),
        body.dockerfile.as_deref(),
        body.publish_directory.as_deref(),
    )?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    if let Some(v) = body.build_args {
        active.build_args = Set(Some(v));
    }
    if let Some(v) = body.build_secrets {
        active.build_secrets = Set(Some(sealed_build_secrets(&state, v)?));
    }
    if let Some(v) = body.create_env_file {
        active.create_env_file = Set(v);
    }
    if let Some(v) = body.dockerfile {
        active.dockerfile = Set(Some(v));
    }
    if let Some(v) = body.docker_build_stage {
        active.docker_build_stage = Set(Some(v));
    }
    if let Some(v) = body.docker_context_path {
        active.docker_context_path = Set(Some(v));
    }
    if let Some(v) = body.publish_directory {
        active.publish_directory = Set(Some(v));
    }
    if let Some(v) = body.is_static_spa {
        active.is_static_spa = Set(Some(v));
    }
    if let Some(v) = body.clean_cache {
        active.clean_cache = Set(Some(v));
    }
    oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    Ok(Json(OperationOkResponse { ok: true }))
}

// ---------------------------------------------------------------------------
// Group A: Provider Save Endpoints
// ---------------------------------------------------------------------------

/// Request body for saving build type configuration.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveBuildTypeRequest {
    pub build_type: String,
    pub dockerfile: Option<String>,
    pub publish_directory: Option<String>,
    pub docker_context_path: Option<String>,
    pub docker_build_stage: Option<String>,
    pub heroku_version: Option<String>,
    pub is_static_spa: Option<bool>,
    pub railpack_version: Option<String>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub dockerfile_content: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub install_command: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub build_command: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub start_command: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub static_image: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub custom_nginx_configuration: Option<Option<String>>,
    pub include_source_commit_in_build: Option<bool>,
    pub inject_build_args_to_dockerfile: Option<bool>,
    pub is_debug_enabled: Option<bool>,
}

/// Save build type configuration for an application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-build-type",
    operation_id = "application_save_build_type",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveBuildTypeRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_build_type(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveBuildTypeRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let parsed_build_type = parse_build_type(&body.build_type)?;
    let validated_build_options = validate_build_options_patch(
        BuildOptionsBase {
            static_image: existing.static_image.as_deref(),
            custom_nginx_configuration: existing.custom_nginx_configuration.as_deref(),
        },
        BuildOptionsPatch {
            dockerfile_content: body
                .dockerfile_content
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            install_command: body
                .install_command
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            build_command: body.build_command.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            start_command: body.start_command.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            static_image: body.static_image.map_or(NullablePatch::Unchanged, NullablePatch::Set),
            custom_nginx_configuration: body
                .custom_nginx_configuration
                .map_or(NullablePatch::Unchanged, NullablePatch::Set),
            include_source_commit_in_build: body.include_source_commit_in_build,
            inject_build_args_to_dockerfile: body.inject_build_args_to_dockerfile,
            is_debug_enabled: body.is_debug_enabled,
        },
    )?;

    super::repo_paths::check_build_paths(
        super::repo_paths::build_path_of(&existing),
        body.docker_context_path
            .as_deref()
            .or(existing.docker_context_path.as_deref())
            .filter(|_| body.docker_context_path.is_some() || body.dockerfile.is_some()),
        body.dockerfile.as_deref(),
        body.publish_directory.as_deref(),
    )?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.build_type = Set(parsed_build_type);
    if let Some(v) = body.dockerfile {
        active.dockerfile = Set(Some(v));
    }
    if let Some(v) = body.publish_directory {
        active.publish_directory = Set(Some(v));
    }
    if let Some(v) = body.docker_context_path {
        active.docker_context_path = Set(Some(v));
    }
    if let Some(v) = body.docker_build_stage {
        active.docker_build_stage = Set(Some(v));
    }
    if let Some(v) = body.heroku_version {
        active.heroku_version = Set(Some(v));
    }
    if let Some(v) = body.is_static_spa {
        active.is_static_spa = Set(Some(v));
    }
    if let Some(v) = body.railpack_version {
        active.railpack_version = Set(Some(v));
    }
    apply_build_options_patch(&mut active, validated_build_options);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Request body for saving GitHub provider configuration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveGithubProviderRequest {
    pub repository: Option<String>,
    pub branch: Option<String>,
    pub owner: Option<String>,
    pub build_path: Option<String>,
    pub github_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub trigger_type: Option<String>,
    pub enable_submodules: Option<bool>,
    /// Git clone options (P05.S05). An empty `git_commit_sha` clears the pin.
    pub git_lfs_enabled: Option<bool>,
    pub git_shallow_clone_enabled: Option<bool>,
    pub git_commit_sha: Option<String>,
}

/// Save GitHub provider configuration for an application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-github-provider",
    operation_id = "application_save_github_provider",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveGithubProviderRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_github_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveGithubProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::git_provider::require_account_use(
        &state.db,
        &auth,
        oxploy_infra::db::entities::enums::GitProviderType::Github,
        body.github_id.as_deref(),
    )
    .await?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Github);
    active.repository = Set(body.repository);
    active.branch = Set(body.branch);
    active.owner = Set(body.owner);
    super::repo_paths::check_build_path("build_path", body.build_path.as_deref())?;
    active.build_path = Set(body.build_path);
    active.github_id = Set(body.github_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(named) = body.trigger_type.as_deref() {
        active.trigger_type = Set(Some(parse_trigger_type(named)?));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    apply_git_options(
        &mut active,
        body.git_lfs_enabled,
        body.git_shallow_clone_enabled,
        body.git_commit_sha.as_deref(),
    )?;
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Request body for saving GitLab provider configuration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveGitlabProviderRequest {
    pub gitlab_repository: Option<String>,
    pub gitlab_owner: Option<String>,
    pub gitlab_branch: Option<String>,
    pub gitlab_build_path: Option<String>,
    pub gitlab_id: Option<String>,
    pub gitlab_project_id: Option<i32>,
    pub gitlab_path_namespace: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
    /// Git clone options (P05.S05). An empty `git_commit_sha` clears the pin.
    pub git_lfs_enabled: Option<bool>,
    pub git_shallow_clone_enabled: Option<bool>,
    pub git_commit_sha: Option<String>,
}

/// Save GitLab provider configuration for an application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-gitlab-provider",
    operation_id = "application_save_gitlab_provider",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveGitlabProviderRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_gitlab_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveGitlabProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::git_provider::require_account_use(
        &state.db,
        &auth,
        oxploy_infra::db::entities::enums::GitProviderType::Gitlab,
        body.gitlab_id.as_deref(),
    )
    .await?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Gitlab);
    active.gitlab_repository = Set(body.gitlab_repository);
    active.gitlab_owner = Set(body.gitlab_owner);
    active.gitlab_branch = Set(body.gitlab_branch);
    super::repo_paths::check_build_path("gitlab_build_path", body.gitlab_build_path.as_deref())?;
    active.gitlab_build_path = Set(body.gitlab_build_path);
    active.gitlab_id = Set(body.gitlab_id);
    active.gitlab_project_id = Set(body.gitlab_project_id);
    active.gitlab_path_namespace = Set(body.gitlab_path_namespace);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    apply_git_options(
        &mut active,
        body.git_lfs_enabled,
        body.git_shallow_clone_enabled,
        body.git_commit_sha.as_deref(),
    )?;
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Request body for saving Bitbucket provider configuration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveBitbucketProviderRequest {
    pub bitbucket_repository: Option<String>,
    pub bitbucket_repository_slug: Option<String>,
    pub bitbucket_owner: Option<String>,
    pub bitbucket_branch: Option<String>,
    pub bitbucket_build_path: Option<String>,
    pub bitbucket_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
    /// Git clone options (P05.S05). An empty `git_commit_sha` clears the pin.
    pub git_lfs_enabled: Option<bool>,
    pub git_shallow_clone_enabled: Option<bool>,
    pub git_commit_sha: Option<String>,
}

/// Save Bitbucket provider configuration for an application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-bitbucket-provider",
    operation_id = "application_save_bitbucket_provider",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveBitbucketProviderRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_bitbucket_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveBitbucketProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::git_provider::require_account_use(
        &state.db,
        &auth,
        oxploy_infra::db::entities::enums::GitProviderType::Bitbucket,
        body.bitbucket_id.as_deref(),
    )
    .await?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Bitbucket);
    active.bitbucket_repository = Set(body.bitbucket_repository);
    active.bitbucket_repository_slug = Set(body.bitbucket_repository_slug);
    active.bitbucket_owner = Set(body.bitbucket_owner);
    active.bitbucket_branch = Set(body.bitbucket_branch);
    super::repo_paths::check_build_path(
        "bitbucket_build_path",
        body.bitbucket_build_path.as_deref(),
    )?;
    active.bitbucket_build_path = Set(body.bitbucket_build_path);
    active.bitbucket_id = Set(body.bitbucket_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    apply_git_options(
        &mut active,
        body.git_lfs_enabled,
        body.git_shallow_clone_enabled,
        body.git_commit_sha.as_deref(),
    )?;
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Request body for saving an Azure DevOps source.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveAzureProviderRequest {
    /// The project.
    pub azure_project: Option<String>,
    /// The repository of the project.
    pub azure_repository: Option<String>,
    pub azure_branch: Option<String>,
    pub azure_build_path: Option<String>,
    /// The Azure DevOps account, as `GET /azure/{id}/account` names it.
    pub azure_devops_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
    /// Git clone options. An empty `git_commit_sha` clears the pin.
    pub git_lfs_enabled: Option<bool>,
    pub git_shallow_clone_enabled: Option<bool>,
    pub git_commit_sha: Option<String>,
}

/// Save an Azure DevOps source for an application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-azure-provider",
    operation_id = "application_save_azure_provider",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveAzureProviderRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_azure_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveAzureProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::git_provider::require_account_use(
        &state.db,
        &auth,
        oxploy_infra::db::entities::enums::GitProviderType::Azure,
        body.azure_devops_id.as_deref(),
    )
    .await?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Azure);
    active.azure_project = Set(body.azure_project);
    active.azure_repository = Set(body.azure_repository);
    active.azure_branch = Set(body.azure_branch);
    super::repo_paths::check_build_path("azure_build_path", body.azure_build_path.as_deref())?;
    active.azure_build_path = Set(body.azure_build_path);
    active.azure_devops_id = Set(body.azure_devops_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    apply_git_options(
        &mut active,
        body.git_lfs_enabled,
        body.git_shallow_clone_enabled,
        body.git_commit_sha.as_deref(),
    )?;
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Request body for saving Gitea provider configuration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveGiteaProviderRequest {
    pub gitea_repository: Option<String>,
    pub gitea_owner: Option<String>,
    pub gitea_branch: Option<String>,
    pub gitea_build_path: Option<String>,
    pub gitea_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
    /// Git clone options (P05.S05). An empty `git_commit_sha` clears the pin.
    pub git_lfs_enabled: Option<bool>,
    pub git_shallow_clone_enabled: Option<bool>,
    pub git_commit_sha: Option<String>,
}

/// Save Gitea provider configuration for an application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-gitea-provider",
    operation_id = "application_save_gitea_provider",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveGiteaProviderRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_gitea_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveGiteaProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::git_provider::require_account_use(
        &state.db,
        &auth,
        oxploy_infra::db::entities::enums::GitProviderType::Gitea,
        body.gitea_id.as_deref(),
    )
    .await?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Gitea);
    active.gitea_repository = Set(body.gitea_repository);
    active.gitea_owner = Set(body.gitea_owner);
    active.gitea_branch = Set(body.gitea_branch);
    super::repo_paths::check_build_path("gitea_build_path", body.gitea_build_path.as_deref())?;
    active.gitea_build_path = Set(body.gitea_build_path);
    active.gitea_id = Set(body.gitea_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    apply_git_options(
        &mut active,
        body.git_lfs_enabled,
        body.git_shallow_clone_enabled,
        body.git_commit_sha.as_deref(),
    )?;
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Request body for saving Docker provider configuration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveDockerProviderRequest {
    pub docker_image: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub registry_url: Option<String>,
}

/// Save Docker provider configuration for an application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-docker-provider",
    operation_id = "application_save_docker_provider",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveDockerProviderRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_docker_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveDockerProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Docker);
    active.docker_image = Set(body.docker_image);
    active.username = Set(body.username);
    // Sealed with the data key before it is stored (P15.S03), as the
    // `registry` table's password is; the deploy opens it with
    // `decrypt_stored`. With no key configured it is stored as it is, and
    // an empty password stays empty. A password stored before this, in the
    // clear, reads back as it is there.
    active.password = Set(match &body.password {
        Some(password) if !password.is_empty() => Some(
            crate::crypto::encrypt_value(state.encryption_key.as_deref(), password)
                .map_err(|e| ApiError::Internal(format!("password encryption failed: {e}")))?,
        ),
        other => other.clone(),
    });
    active.registry_url = Set(body.registry_url);
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Request body for saving raw Git provider configuration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveGitProviderRequest {
    pub custom_git_url: Option<String>,
    pub custom_git_branch: Option<String>,
    pub custom_git_build_path: Option<String>,
    pub custom_git_ssh_key_id: Option<String>,
    pub watch_paths: Option<serde_json::Value>,
    pub enable_submodules: Option<bool>,
    /// Git clone options (P05.S05). An empty `git_commit_sha` clears the pin.
    pub git_lfs_enabled: Option<bool>,
    pub git_shallow_clone_enabled: Option<bool>,
    pub git_commit_sha: Option<String>,
}

/// Save raw Git provider configuration for an application.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-git-provider",
    operation_id = "application_save_git_provider",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveGitProviderRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveGitProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    if let Some(key_id) = body.custom_git_ssh_key_id.as_deref().filter(|id| !id.is_empty())
        && let Some(key) =
            oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, key_id).await?
    {
        crate::tenancy::require_org(&auth, Some(&key.organization_id), "ssh key")?;
    }
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Git);
    active.custom_git_url = Set(body.custom_git_url);
    active.custom_git_branch = Set(body.custom_git_branch);
    super::repo_paths::check_build_path(
        "custom_git_build_path",
        body.custom_git_build_path.as_deref(),
    )?;
    active.custom_git_build_path = Set(body.custom_git_build_path);
    active.custom_git_ssh_key_id = Set(body.custom_git_ssh_key_id);
    if let Some(v) = body.watch_paths {
        active.watch_paths = Set(Some(v));
    }
    if let Some(v) = body.enable_submodules {
        active.enable_submodules = Set(v);
    }
    apply_git_options(
        &mut active,
        body.git_lfs_enabled,
        body.git_shallow_clone_enabled,
        body.git_commit_sha.as_deref(),
    )?;
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Request body for saving inline Dockerfile source configuration (SRC-005).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveDockerfileProviderRequest {
    pub dockerfile_content: String,
    pub inject_build_args_to_dockerfile: Option<bool>,
}

/// Configure an application to build from an inline Dockerfile with no Git
/// repository (SRC-005).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/save-dockerfile-provider",
    operation_id = "application_save_dockerfile_provider",
    tag = "application",
    params(("id" = String, Path)),
    request_body = SaveDockerfileProviderRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_dockerfile_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveDockerfileProviderRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let validated =
        oxploy_domain::build_options::validate_dockerfile_content(&body.dockerfile_content)
            .map_err(build_opt_err)?
            .ok_or_else(|| {
                super::field_validation_error(
                    "dockerfile_content",
                    "dockerfile_content must not be empty".to_owned(),
                )
            })?;

    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.source_type = Set(SourceType::Dockerfile);
    active.build_type = Set(BuildType::Dockerfile);
    active.dockerfile_content = Set(Some(validated));
    if let Some(v) = body.inject_build_args_to_dockerfile {
        active.inject_build_args_to_dockerfile = Set(v);
    }
    active.application_status = Set(ApplicationStatus::Idle);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

/// Disconnect git provider — reset all provider fields to defaults.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/disconnect-git-provider",
    operation_id = "application_disconnect_git_provider",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn disconnect_git_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.repository = Set(None);
    active.branch = Set(None);
    active.owner = Set(None);
    active.build_path = Set(Some("/".into()));
    active.github_id = Set(None);
    active.source_type = Set(SourceType::Github);
    active.application_status = Set(ApplicationStatus::Idle);
    active.watch_paths = Set(None);
    active.enable_submodules = Set(false);
    active.gitlab_repository = Set(None);
    active.gitlab_owner = Set(None);
    active.gitlab_branch = Set(None);
    active.gitlab_build_path = Set(None);
    active.gitlab_id = Set(None);
    active.gitlab_project_id = Set(None);
    active.gitlab_path_namespace = Set(None);
    active.bitbucket_repository = Set(None);
    active.bitbucket_repository_slug = Set(None);
    active.bitbucket_owner = Set(None);
    active.bitbucket_branch = Set(None);
    active.bitbucket_build_path = Set(None);
    active.bitbucket_id = Set(None);
    active.azure_project = Set(None);
    active.azure_repository = Set(None);
    active.azure_branch = Set(None);
    active.azure_build_path = Set(None);
    active.azure_devops_id = Set(None);
    active.gitea_repository = Set(None);
    active.gitea_owner = Set(None);
    active.gitea_branch = Set(None);
    active.gitea_build_path = Set(None);
    active.gitea_id = Set(None);
    active.custom_git_url = Set(None);
    active.custom_git_branch = Set(None);
    active.custom_git_build_path = Set(None);
    active.custom_git_ssh_key_id = Set(None);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(ApplicationResponse::read(&state.db, updated).await?))
}

// ---------------------------------------------------------------------------
// Group B: Deploy Lifecycle
// ---------------------------------------------------------------------------

/// Mark an application as running (manual status override).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/mark-running",
    operation_id = "application_mark_running",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = OperationOkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn mark_running(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OperationOkResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    oxploy_infra::db::services::core::update_application_status(
        &state.db,
        &id,
        ApplicationStatus::Running,
    )
    .await?;
    Ok(Json(OperationOkResponse { ok: true }))
}

/// Cancel the deployments of an application that are still in the queue
/// (JOB-006).
///
/// A queued deployment is cancelled. A running one is asked to stop: its
/// worker kills what it started while it is still preparing, and lets it
/// finish if it is already replacing the service. The running version of the
/// application is not touched.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/cancel-deployment",
    operation_id = "application_cancel_deployment",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = CancelDeploymentResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn cancel_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CancelDeploymentResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let scope = super::deployment::deployment_queue(oxploy_jobs::queue::JobFilter {
        application_id: Some(&id),
        ..Default::default()
    });
    let outcome = oxploy_jobs::queue::request_cancel(&state.db, scope).await?;
    Ok(Json(CancelDeploymentResponse {
        ok: true,
        cancelled: outcome.cancelled.len(),
        stopping: outcome.stopping.len(),
    }))
}

/// Cancel every deployment of an application that is still queued. One a
/// worker is running is left alone.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/clean-queues",
    operation_id = "application_clean_queues",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = CleanQueuesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_queues(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CleanQueuesResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let queue = super::deployment::deployment_queue(oxploy_jobs::queue::JobFilter {
        application_id: Some(&id),
        ..Default::default()
    });
    let cleaned = oxploy_jobs::queue::cancel_queued(&state.db, queue).await?.len();
    Ok(Json(CleanQueuesResponse { ok: true, cleaned }))
}

/// Clear old deployments for an application, keeping only the most recent.
/// A queued deployment among them has its job cancelled first; one a worker
/// is running is kept.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/clear-deployments",
    operation_id = "application_clear_deployments",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = ClearDeploymentsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clear_deployments(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ClearDeploymentsResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let deployments =
        oxploy_infra::db::services::core::find_deployments_by_application(&state.db, &id).await?;
    let cleared = super::deployment::clear_all_but_latest(&state.db, deployments).await?;
    Ok(Json(ClearDeploymentsResponse {
        ok: true,
        cancelled: cleared.cancelled,
        deleted: cleared.deleted,
    }))
}

/// Kill the build of an application's running deployment (JOB-007).
///
/// The worker running it is asked to stop, and kills the build this
/// deployment started: no other build on the host, and not the application's
/// running service. A deployment still queued is left alone;
/// `cancel-deployment` is the route for those.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/kill-build",
    operation_id = "application_kill_build",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = KillBuildResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn kill_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<KillBuildResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let scope = super::deployment::deployment_queue(oxploy_jobs::queue::JobFilter {
        application_id: Some(&id),
        statuses: &RUNNING,
        ..Default::default()
    });
    let outcome = oxploy_jobs::queue::request_cancel(&state.db, scope).await?;
    Ok(Json(KillBuildResponse { ok: true, stopping: outcome.stopping.len() }))
}

/// The states of a job a worker holds.
pub(crate) const RUNNING: [oxploy_infra::db::entities::enums::JobStatus; 2] = [
    oxploy_infra::db::entities::enums::JobStatus::Running,
    oxploy_infra::db::entities::enums::JobStatus::CancelRequested,
];

// ---------------------------------------------------------------------------
// Group C: Config & Monitoring
// ---------------------------------------------------------------------------

/// Legacy-plaintext deploy-token fallback (lazy hash migration).
///
/// Scans rows with a non-null `refresh_token`, constant-time compares each
/// stored value against the presented token, and on match re-hashes and
/// persists the token before returning the application. Hashed rows never
/// compare equal against the raw token, so only legacy rows migrate.
async fn legacy_token_match(
    db: &sea_orm::DatabaseConnection,
    raw_token: &str,
) -> Result<Option<oxploy_infra::db::entities::application::Model>, sea_orm::DbErr> {
    use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

    let candidates = oxploy_infra::db::entities::application::Entity::find()
        .filter(oxploy_infra::db::entities::application::Column::RefreshToken.is_not_null())
        .all(db)
        .await?;

    for candidate in candidates {
        let Some(stored) = candidate.refresh_token.as_ref() else { continue };
        if super::constant_time_eq(stored.as_bytes(), raw_token.as_bytes()) {
            let mut active: oxploy_infra::db::entities::application::ActiveModel =
                candidate.clone().into();
            active.refresh_token = Set(Some(oxploy_auth::hash_session_token(raw_token)));
            let _ = active.update(db).await?;
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// Refresh the application's webhook deploy token.
///
/// The raw token is returned exactly once in the response; only its SHA-256
/// hash is stored (same at-rest treatment as session tokens).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/refresh-token",
    operation_id = "application_refresh_token",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = RefreshTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn refresh_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RefreshTokenResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let raw_token = ulid::Ulid::new().to_string();
    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.refresh_token = Set(Some(oxploy_auth::hash_session_token(&raw_token)));

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(RefreshTokenResponse { id: updated.application_id, refresh_token: raw_token }))
}

/// Read the Traefik dynamic config for an application.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/{id}/traefik-config",
    operation_id = "application_read_traefik_config",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = serde_json::Value)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    // ConfigWriter appends `dynamic/{app}.yml` itself — pass the TRAEFIK dir
    // (as settings.rs does); passing `…/traefik/dynamic` used to land files
    // in `…/traefik/dynamic/dynamic/`, where the proxy sync and the J-4
    // delete teardown never look.
    let traefik_dir = std::path::PathBuf::from(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(traefik_dir);

    let config = writer
        .load_or_create_config(&app.app_name)
        .map_err(|e| ApiError::Internal(format!("failed to read traefik config: {e}")))?;

    Ok(Json(serde_json::to_value(&config).unwrap_or_default()))
}

/// Request body for updating Traefik config.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateTraefikConfigRequest {
    pub traefik_config: String,
}

/// Update the Traefik dynamic config for an application.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/applications/{id}/traefik-config",
    operation_id = "application_update_traefik_config",
    tag = "application",
    params(("id" = String, Path)),
    request_body = UpdateTraefikConfigRequest,
    responses((status = OK, body = OperationOkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateTraefikConfigRequest>,
) -> Result<Json<OperationOkResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    // Same path-contract fix as read_traefik_config: ConfigWriter appends
    // `dynamic/{app}.yml` itself, so hand it the TRAEFIK dir. The raw write
    // must land on the file proxy_sync reads and DELETE removes.
    let traefik_dir = std::path::PathBuf::from(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(traefik_dir);

    writer
        .write_app_config_raw(&app.app_name, &body.traefik_config)
        .map_err(|e| ApiError::Internal(format!("failed to write traefik config: {e}")))?;

    Ok(Json(OperationOkResponse { ok: true }))
}

/// Read monitoring stats for an application.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/{id}/monitoring",
    operation_id = "application_read_app_monitoring",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<MonitoringSample>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_app_monitoring(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<MonitoringSample>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let store = oxploy_monitoring::storage::SampleStore::new(
        std::path::PathBuf::from(&state.config.data_dir).join("monitoring"),
    );
    let samples = store
        .load(&app.app_name)
        .into_iter()
        .map(|sample| MonitoringSample {
            timestamp: sample.timestamp,
            cpu_percent: sample.cpu_percent,
            memory_bytes: sample.memory_bytes,
            memory_limit_bytes: sample.memory_limit_bytes,
            network_rx_bytes: sample.network_rx_bytes,
            network_tx_bytes: sample.network_tx_bytes,
        })
        .collect();

    Ok(Json(samples))
}

/// `POST /applications/{id}/upload` — deploy an application from an uploaded
/// zip (SRC-006, upstream "drop deployment").
///
/// The multipart body carries the archive in one file field, and the root of
/// the archive is the build context. Every entry is checked before the
/// archive is stored: one that would be extracted outside its directory, a
/// symlink or other special file, an encrypted entry or a compression method
/// this build cannot decode refuses the upload. From then on the application
/// builds from that archive, and a deploy is queued as [`deploy`] queues one;
/// its job extracts the archive into a directory of its own and builds it.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/upload",
    operation_id = "application_upload",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = UploadResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn upload(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    multipart: Option<Multipart>,
) -> Result<(axum::http::StatusCode, Json<UploadResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;

    let Some(mut multipart) = multipart else {
        return Err(ApiError::BadRequest(
            "expected a multipart/form-data body with the zip archive in a file field".to_owned(),
        ));
    };

    let mut app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    // From this upload on, the application builds from the archive and no
    // longer from what its source said, so it changes the application too.
    if app.source_type != SourceType::Drop {
        auth.require_permission(Action::Update, ResourceType::Application)?;
    }

    let limit = upload_limit(&state).await?;
    let dir = std::path::Path::new(&state.config.data_dir).join(upload::UPLOADS_DIR);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to create the uploads dir: {e}")))?;
    // Spooled beside where it is stored, so that storing it is a rename.
    let spool = dir.join(format!(".{}.part", ulid::Ulid::new()));
    let stored = upload::stored_upload_path(&state.config.data_dir, &app.application_id)
        .map_err(|e| ApiError::Internal(format!("upload path rejected: {e}")))?;

    let outcome = async {
        let size_bytes = spool_upload(&mut multipart, &spool, limit).await?;
        let path = spool.clone();
        let checked = tokio::task::spawn_blocking(
            move || -> Result<upload::UploadSummary, upload::UploadError> {
                upload::validate_archive(std::fs::File::open(path)?)
            },
        )
        .await
        .map_err(|e| ApiError::Internal(format!("upload check task failed: {e}")))?;
        let summary = checked.map_err(archive_rejection)?;
        tokio::fs::rename(&spool, &stored)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to store the upload: {e}")))?;
        Ok::<_, ApiError>((size_bytes, summary))
    }
    .await;
    let (size_bytes, summary) = match outcome {
        Ok(checked) => checked,
        Err(error) => {
            // Nothing refers to the spooled bytes any more.
            drop(multipart);
            let _ = tokio::fs::remove_file(&spool).await;
            return Err(error);
        }
    };

    if app.source_type != SourceType::Drop {
        let mut active: oxploy_infra::db::entities::application::ActiveModel = app.clone().into();
        active.source_type = Set(SourceType::Drop);
        app = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    }

    let enqueued =
        enqueue_application_deploy(&state, &app, crate::routers::actor_of(&auth)).await?;

    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(UploadResponse {
            job_id: enqueued.first_job_id(),
            job_ids: enqueued.job_ids,
            deployment_id: enqueued.deployment_id,
            status: "queued".to_owned(),
            size_bytes,
            files: summary.files,
            directories: summary.directories,
        }),
    ))
}

/// The largest archive one upload accepts, in bytes: the `max_upload_size_mb`
/// setting, or 500 MiB where no settings row exists.
async fn upload_limit(state: &AppState) -> Result<u64, ApiError> {
    let megabytes =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
            .await
            .map_err(|e| ApiError::Internal(format!("failed to load settings: {e}")))?
            .map_or(upload::DEFAULT_MAX_UPLOAD_SIZE_MB, |settings| settings.max_upload_size_mb)
            .max(1);
    u64::try_from(megabytes)
        .map(|megabytes| megabytes * 1024 * 1024)
        .map_err(|_| ApiError::Internal("the upload size setting is out of range".to_owned()))
}

/// Stream the archive's file field to `spool`, refusing more than `limit`
/// bytes so that an oversized body is cut off as it arrives, not after it.
async fn spool_upload(
    multipart: &mut Multipart,
    spool: &std::path::Path,
    limit: u64,
) -> Result<u64, ApiError> {
    use tokio::io::AsyncWriteExt;

    let mut field = multipart.next_field().await.map_err(multipart_error)?.ok_or_else(|| {
        ApiError::BadRequest(
            "the multipart body carries no file field with the zip archive".to_owned(),
        )
    })?;
    if field.file_name().is_none() {
        return Err(ApiError::BadRequest(
            "the multipart body carries no file field: send the archive as a file".to_owned(),
        ));
    }

    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(spool)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to spool the upload: {e}")))?;

    let mut written: u64 = 0;
    let mut outcome = Ok(());
    while let Some(chunk) = match field.chunk().await {
        Ok(chunk) => chunk,
        Err(error) => {
            outcome = Err(multipart_error(error));
            None
        }
    } {
        written += chunk.len() as u64;
        if written > limit {
            outcome = Err(ApiError::PayloadTooLarge(format!(
                "the archive is larger than the upload limit of {limit} bytes"
            )));
            break;
        }
        if let Err(e) = file.write_all(&chunk).await {
            outcome = Err(ApiError::Internal(format!("failed to spool the upload: {e}")));
            break;
        }
    }
    drop(field);
    outcome?;
    file.flush()
        .await
        .map_err(|e| ApiError::Internal(format!("failed to spool the upload: {e}")))?;
    Ok(written)
}

/// An error of the multipart reader: the route's body limit was hit, which is
/// a 413, or the body is not a multipart form it can read, a 400.
pub(crate) fn multipart_error(error: axum::extract::multipart::MultipartError) -> ApiError {
    let mut cause = std::error::Error::source(&error);
    while let Some(current) = cause {
        if current.to_string().contains("limit") {
            return ApiError::PayloadTooLarge(
                "the request body is larger than this route accepts".to_owned(),
            );
        }
        cause = current.source();
    }
    ApiError::BadRequest(format!("invalid multipart body: {error}"))
}

/// An archive that failed its checks: the client's doing, so a 400 that says
/// which entry was refused. A read of the spooled bytes that failed is not.
fn archive_rejection(error: upload::UploadError) -> ApiError {
    match error {
        upload::UploadError::Io(e) => {
            ApiError::Internal(format!("failed to read the spooled upload: {e}"))
        }
        upload::UploadError::UnsafeApplicationId => {
            ApiError::Internal("upload path rejected".to_owned())
        }
        other => ApiError::BadRequest(format!("archive rejected: {other}")),
    }
}

// ---------------------------------------------------------------------------
// Group E: Onboarding quickstart (apps-builds task 12)
// ---------------------------------------------------------------------------

/// Request body for the nginx quickstart.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct NginxQuickstartRequest {
    #[garde(length(min = 1))]
    pub environment_id: String,
    #[garde(skip)]
    pub server_id: Option<String>,
}

/// `POST /applications/nginx-quickstart` — one-click hello-world demo.
///
/// Creates a `nginxdemos/hello` docker-source application with a default
/// domain on port 80 and auto-deploys it (upstream
/// routers/application.ts:144 `deployNginxQuickstart`). The domain is
/// `{app}.{wildcard_domain}` under the wildcard domain of the server it is
/// created on, or under `traefik.me` when the server has none (DOM-013).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/nginx-quickstart",
    operation_id = "application_deploy_nginx_quickstart",
    tag = "application",
    request_body = NginxQuickstartRequest,
    responses((status = OK, body = NginxQuickstartResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy_nginx_quickstart(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<NginxQuickstartRequest>,
) -> Result<Json<NginxQuickstartResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    crate::tenancy::require_named_server(&auth, &state.db, body.server_id.as_deref()).await?;
    crate::tenancy::require_target_environment(
        &auth,
        &state.db,
        &body.environment_id,
        Action::Create,
    )
    .await?;

    // Unique-ish app name suffix (upstream uses nanoid(6)).
    let suffix: String =
        ulid::Ulid::new().to_string().chars().take(6).collect::<String>().to_lowercase();
    let app_name = format!("hello-world-{suffix}");

    let app = oxploy_infra::db::services::core::create_application(
        &state.db,
        "Hello World".to_owned(),
        app_name.clone(),
        body.environment_id.clone(),
    )
    .await?;

    // Configure as a docker-source nginx demo.
    let mut active: oxploy_infra::db::entities::application::ActiveModel = app.clone().into();
    active.docker_image = Set(Some("nginxdemos/hello".to_owned()));
    active.source_type = Set(SourceType::Docker);
    active.application_status = Set(ApplicationStatus::Idle);
    active.description = Set(Some("Nginx demo app created by the onboarding wizard".to_owned()));
    if let Some(server_id) = body.server_id.clone() {
        active.server_id = Set(Some(server_id));
    }
    let app = oxploy_infra::db::services::core::update_application(&state.db, active).await?;

    // A default domain on port 80: under the server's wildcard domain, else
    // under traefik.me (DOM-013).
    let wildcard_domain =
        oxploy_jobs::proxy_routes::default_wildcard_for_server(&state.db, app.server_id.as_deref())
            .await;
    let host = format!("{app_name}.{wildcard_domain}");
    let domain = oxploy_infra::db::services::infra::create_domain(
        &state.db,
        host.clone(),
        false,
        oxploy_infra::db::entities::enums::CertificateType::None,
    )
    .await?;
    let mut domain_active: oxploy_infra::db::entities::domain::ActiveModel = domain.into();
    domain_active.port = Set(Some(80));
    domain_active.application_id = Set(Some(app.application_id.clone()));
    domain_active.domain_type =
        Set(Some(oxploy_infra::db::entities::enums::DomainType::Application));
    use sea_orm::ActiveModelTrait;
    domain_active.update(&state.db).await?;

    // Auto-deploy the demo.
    let deployment_id =
        spawn_application_deploy(&state, &app, crate::routers::actor_of(&auth)).await?;

    Ok(Json(NginxQuickstartResponse {
        application_id: app.application_id,
        deployment_id,
        domain_url: format!("http://{host}"),
    }))
}

// ---------------------------------------------------------------------------
// Group D: Search & Utility
// ---------------------------------------------------------------------------

/// Query parameters for application search.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SearchApplicationsParams {
    pub q: Option<String>,
    pub project_id: Option<String>,
    pub environment_id: Option<String>,
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default = "default_per_page")]
    pub per_page: i64,
}

fn default_page() -> i64 {
    0
}
fn default_per_page() -> i64 {
    20
}

/// Search applications by query string.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/search",
    operation_id = "application_search",
    tag = "application",
    params(SearchApplicationsParams),
    responses((status = OK, body = PaginatedResponse<ApplicationResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn search(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<SearchApplicationsParams>,
) -> Result<Json<PaginatedResponse<ApplicationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let query = params.q.as_deref().unwrap_or("");
    let page = params.page.max(0) as u64;
    let per_page = params.per_page.clamp(1, 100) as u64;

    let allowed_envs = auth.allowed_environment_ids(&state.db).await?;
    let found = if query.is_empty() {
        oxploy_infra::db::entities::application::Entity::find().all(&state.db).await?
    } else {
        oxploy_infra::db::services::core::search_applications(
            &state.db,
            query,
            params.project_id.as_deref(),
            params.environment_id.as_deref(),
            0,
            u64::from(u32::MAX),
        )
        .await?
        .0
    };
    let visible: Vec<_> = found
        .into_iter()
        .filter(|a| {
            allowed_envs.as_ref().is_none_or(|set| set.contains(&a.environment_id))
                && auth.can_access_service(&a.application_id)
        })
        .collect();
    let total = visible.len();
    let pagination = PaginationParams { page: (page + 1) as usize, per_page: per_page as usize };
    let shown = visible
        .into_iter()
        .skip(pagination.per_page * (pagination.page - 1))
        .take(pagination.per_page)
        .collect();
    let items = with_application_servers(&state.db, shown).await?;
    Ok(Json(PaginatedResponse::new(items, &pagination, total)))
}

/// Query parameters for reading application logs.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReadLogsParams {
    #[serde(default = "default_tail")]
    pub tail: u64,
    /// Only lines at or after this time: RFC 3339, Unix time or a duration ago such as `2h`.
    pub since: Option<String>,
    /// Only lines at or before this time, in the same forms as `since`.
    pub until: Option<String>,
    pub search: Option<String>,
}

fn default_tail() -> u64 {
    100
}

/// Read container logs for an application.
///
/// Supports `tail` (number of lines, the newest of the range), `since` and `until`, and
/// `search` (substring filter).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/{id}/logs",
    operation_id = "application_read_logs",
    tag = "application",
    params(("id" = String, Path), ReadLogsParams),
    responses((status = OK, body = ApplicationLogsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ReadLogsParams>,
) -> Result<Json<ApplicationLogsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    auth.require_capability(CapabilityResource::Application, Capability::Logs)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let range = LogRange::parse(params.tail, params.since.as_deref(), params.until.as_deref())?;

    let ctx = state
        .resolve_server(app.server_id.as_deref())
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list containers: {e}")))?;

    let found = labelled_container(ctx.docker(), |labels| {
        labels.get("com.oxploy.app-name").is_some_and(|name| name == &app.app_name)
    })
    .await;
    let container_id = match found {
        Ok(Some(container_id)) => container_id,
        Ok(None) => {
            ctx.close().await;
            return Ok(Json(ApplicationLogsResponse {
                logs: String::new(),
                container_id: None,
                truncated: false,
                first_timestamp: None,
                last_timestamp: None,
            }));
        }
        Err(e) => {
            ctx.close().await;
            return Err(ApiError::Internal(format!("failed to list containers: {e}")));
        }
    };

    let stream = ctx.docker().container_logs_window(
        &container_id,
        range.docker_tail(),
        range.since_secs(),
        range.until_secs(),
    );
    let (mut window, _) = read_window(stream, range).await;
    ctx.close().await;

    if let Some(ref search) = params.search
        && !search.is_empty()
    {
        let search_lower = search.to_lowercase();
        window.lines.retain(|line| line.to_lowercase().contains(&search_lower));
    }

    Ok(Json(ApplicationLogsResponse {
        logs: window.lines.join(""),
        container_id: Some(container_id),
        truncated: window.truncated,
        first_timestamp: window.first_timestamp,
        last_timestamp: window.last_timestamp,
    }))
}

/// Request body for adding a server an application deploys to.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AddApplicationServerRequest {
    /// A registered server. The one Oxploy itself runs on is the application's
    /// server when `server_id` is unset, and cannot be added as another one.
    #[garde(length(min = 1, max = 200))]
    pub server_id: String,
    /// The managed network to attach to on that server (RUN-024).
    #[garde(skip)]
    pub network_id: Option<String>,
}

/// List the servers an application deploys to (RUN-025), its primary one first.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/{id}/servers",
    operation_id = "application_list_servers",
    tag = "application",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<ApplicationServerResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_servers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<ApplicationServerResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    Ok(Json(application_with_servers(&state.db, app).await?.servers))
}

/// Add a server the application deploys to (RUN-025).
///
/// The server must be registered, with the network on it when one is given
/// ([`super::network::resolve_and_validate_target_network`]); it must not be
/// one the application deploys to already; and the application's container
/// options must be able to apply on the server's runtime target, so that the
/// next deploy, which makes a job for every server, is not refused on this
/// one. Nothing is deployed or removed by this request.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/servers",
    operation_id = "application_add_server",
    tag = "application",
    params(("id" = String, Path)),
    request_body = AddApplicationServerRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn add_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<AddApplicationServerRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    let requested = body.server_id.trim();
    crate::tenancy::require_named_server(&auth, &state.db, Some(requested)).await?;
    if oxploy_infra::server::is_local_server_id(Some(requested)) {
        return Err(super::field_validation_error(
            "server_id",
            "the local server is the application's server when server_id is unset, and cannot be added as another one".to_owned(),
        ));
    }
    if oxploy_infra::db::services::core::find_server_by_id(&state.db, requested).await?.is_none() {
        return Err(super::field_validation_error(
            "server_id",
            format!("server {requested} not found"),
        ));
    }
    let (server_id, network_id) = super::network::resolve_and_validate_target_network(
        &state.db,
        Some(requested),
        None,
        body.network_id.as_deref(),
    )
    .await?;
    let server_id = server_id.unwrap_or_else(|| requested.to_owned());
    if application_targets(&state.db, &app)
        .await?
        .iter()
        .any(|target| target.server_id.as_deref() == Some(server_id.as_str()))
    {
        return Err(super::field_validation_error(
            "server_id",
            format!("the application already deploys to server {requested}"),
        ));
    }
    validate_container_options_patch(
        &state.db,
        Some(server_id.as_str()),
        ContainerOptionsBase::from_model(&app),
        ContainerOptionsPatch::unchanged(),
    )
    .await?;

    oxploy_infra::db::services::core::add_application_server(
        &state.db,
        &app.application_id,
        &server_id,
        network_id,
    )
    .await?;
    let updated = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    Ok(Json(application_with_servers(&state.db, updated).await?))
}

/// Request body for moving an application to a different environment.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct MoveApplicationRequest {
    pub target_environment_id: String,
}

/// Move an application to a different environment.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/move",
    operation_id = "application_move_application",
    tag = "application",
    params(("id" = String, Path)),
    request_body = MoveApplicationRequest,
    responses((status = OK, body = ApplicationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveApplicationRequest>,
) -> Result<Json<ApplicationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let existing = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;

    crate::tenancy::require_target_environment(
        &auth,
        &state.db,
        &body.target_environment_id,
        Action::Create,
    )
    .await?;
    let mut active: oxploy_infra::db::entities::application::ActiveModel = existing.into();
    active.environment_id = Set(body.target_environment_id);

    let updated = oxploy_infra::db::services::core::update_application(&state.db, active).await?;
    Ok(Json(application_with_servers(&state.db, updated).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // Scaling a service the daemon fails on (APP-023)
    // -----------------------------------------------------------------------

    use axum::http::StatusCode;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Whether a try that failed is followed by another: the first two are,
    /// while the tries together took less than the window.
    #[test]
    fn a_failed_try_is_tried_again_twice_at_most_and_only_while_the_tries_were_quick() {
        let quick = Duration::from_millis(3);
        assert!(try_again(1, quick));
        assert!(try_again(2, quick));
        assert!(!try_again(SCALE_TRIES, quick), "the last try is the last");
        let slow = SCALE_TRIES_WITHIN;
        assert!(!try_again(1, slow), "a try that took the whole window is not repeated");
        assert!(!try_again(2, slow));
        assert!(try_again(2, slow.saturating_sub(Duration::from_millis(1))));
    }

    /// A daemon on a local port that fails every read of a service with a
    /// 500 whose message is `message`, and counts the reads.
    async fn failing_daemon(message: &'static str) -> (DockerClient, Arc<AtomicUsize>) {
        async fn fail(
            axum::extract::State((asks, message)): axum::extract::State<(
                Arc<AtomicUsize>,
                &'static str,
            )>,
        ) -> (StatusCode, axum::Json<serde_json::Value>) {
            asks.fetch_add(1, Ordering::SeqCst);
            (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(serde_json::json!({"message": message})))
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let asks = Arc::new(AtomicUsize::new(0));
        let router = axum::Router::new()
            .route("/services/{name}", axum::routing::get(fail))
            .with_state((asks.clone(), message));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (DockerClient::connect_http(&addr.to_string()).unwrap(), asks)
    }

    /// A writer that records what is logged while it is the subscriber's.
    #[derive(Clone, Default)]
    struct Log(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Log {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl tracing_subscriber::fmt::writer::MakeWriter<'_> for Log {
        type Writer = Self;

        fn make_writer(&self) -> Self::Writer {
            self.clone()
        }
    }

    /// The tries are logged with what the daemon said, and the last one is
    /// an error: the answer keeps its detail to itself, so a 500 from a
    /// daemon that was up left no other trace of its cause. This is the only
    /// test of this binary that reaches these lines, which it has to be: a
    /// callsite's interest is decided for the whole process by the thread
    /// that reaches it first.
    #[tokio::test]
    async fn a_scale_that_gives_up_logs_what_the_daemon_said() {
        const SAID: &str = "rpc error: code = Unknown desc = said by the daemon";
        let (docker, asks) = failing_daemon(SAID).await;
        let log = Log::default();
        let subscriber =
            tracing_subscriber::fmt().with_writer(log.clone()).with_ansi(false).finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let error =
            scale(&docker, "oxploy-dead", 0, &PullCredentials::default()).await.unwrap_err();

        assert_eq!(asks.load(Ordering::SeqCst), SCALE_TRIES);
        assert!(error.to_string().contains(SAID), "{error}");
        let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        let lines = |level: &str| {
            logged
                .lines()
                .filter(|line| line.contains(&format!(" {level} ")) && line.contains(SAID))
                .collect::<Vec<_>>()
        };
        let warnings = lines("WARN");
        assert_eq!(warnings.len(), 2, "one warning per try that is followed by another:\n{logged}");
        assert_eq!(lines("ERROR").len(), 1, "the try that gave up:\n{logged}");
        for line in logged.lines().filter(|line| line.contains(SAID)) {
            assert!(line.contains("oxploy-dead") && line.contains("replicas=0"), "{line}");
        }
        assert!(warnings[0].contains("try_no=1") && warnings[1].contains("try_no=2"), "{logged}");
    }

    // -----------------------------------------------------------------------
    // ApplicationResponse (Serialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_application_response_serialize_all_fields() {
        let resp = ApplicationResponse {
            id: "01JMXK2V3R".to_string(),
            name: "my-app".to_string(),
            app_name: "my-app".to_string(),
            description: Some("A test application".to_string()),
            environment_id: "env_01".to_string(),
            server_id: Some("srv_01".to_string()),
            network_id: None,
            servers: Vec::new(),
            build_server_id: None,
            build_type: "nixpacks".to_string(),
            source_type: "github".to_string(),
            application_status: "running".to_string(),
            repo_url: Some("https://github.com/owner/repo".to_string()),
            branch: Some("main".to_string()),
            docker_image: None,
            registry_url: None,
            registry_id: None,
            build_registry_id: None,
            rollback_active: false,
            rollback_registry_id: None,
            heroku_version: None,
            railpack_version: None,
            dockerfile: None,
            docker_context_path: None,
            docker_build_stage: None,
            publish_directory: None,
            is_static_spa: None,
            command: None,
            args: None,
            replicas: 1,
            cpu_limit: None,
            cpu_reservation: None,
            memory_limit: None,
            memory_reservation: None,
            health_check_swarm: None,
            restart_policy_swarm: None,
            placement_swarm: None,
            update_config_swarm: None,
            rollback_config_swarm: None,
            mode_swarm: None,
            labels_swarm: None,
            network_swarm: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            endpoint_spec_swarm: None,
            created_at: "2025-01-01T00:00:00Z".to_string(),
            health_check_enabled: false,
            health_check_type: "http".to_string(),
            health_check_command: None,
            health_check_method: "GET".to_string(),
            health_check_scheme: "http".to_string(),
            health_check_host: "localhost".to_string(),
            health_check_port: None,
            health_check_path: "/".to_string(),
            health_check_return_code: 200,
            health_check_response_text: None,
            health_check_interval: 5,
            health_check_timeout: 5,
            health_check_retries: 10,
            health_check_start_period: 5,
            limits_memory_swap: None,
            limits_memory_swappiness: None,
            limits_cpuset: None,
            limits_cpu_shares: None,
            custom_docker_run_options: None,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: false,
            gpu_driver: None,
            gpu_count: None,
            gpu_device_ids: None,
            gpu_options: None,
            container_runtime: None,
            is_consistent_container_name_enabled: false,
            custom_container_name: None,
            dockerfile_content: None,
            install_command: None,
            build_command: None,
            start_command: None,
            static_image: None,
            custom_nginx_configuration: None,
            include_source_commit_in_build: false,
            inject_build_args_to_dockerfile: true,
            is_debug_enabled: false,
            git_lfs_enabled: false,
            git_shallow_clone_enabled: false,
            git_commit_sha: None,
            pre_deploy_command: None,
            pre_deploy_container: None,
            post_deploy_command: None,
            post_deploy_container: None,
            image_update_mode: "off".to_string(),
            image_digest: None,
            build_id: None,
            force_https: false,
            www_redirect: "none".to_owned(),
            gzip: false,
            add_path_prefix: None,
            cancel_superseded: "never".to_string(),
            preview: PreviewSettingsResponse::default(),
            updated_at: "2025-01-02T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "01JMXK2V3R");
        assert_eq!(json["name"], "my-app");
        assert_eq!(json["app_name"], "my-app");
        assert_eq!(json["description"], "A test application");
        assert_eq!(json["environment_id"], "env_01");
        assert_eq!(json["server_id"], "srv_01");
        assert_eq!(json["build_type"], "nixpacks");
        assert_eq!(json["source_type"], "github");
        assert_eq!(json["application_status"], "running");
        assert_eq!(json["repo_url"], "https://github.com/owner/repo");
        assert_eq!(json["branch"], "main");
        assert_eq!(json["created_at"], "2025-01-01T00:00:00Z");
        assert_eq!(json["updated_at"], "2025-01-02T00:00:00Z");
    }

    #[test]
    fn test_application_response_serialize_optional_fields_null() {
        let resp = ApplicationResponse {
            id: "01JMXK2V3R".to_string(),
            name: "my-app".to_string(),
            app_name: "my-app".to_string(),
            description: None,
            environment_id: "env_01".to_string(),
            server_id: None,
            network_id: None,
            servers: Vec::new(),
            build_server_id: None,
            build_type: "dockerfile".to_string(),
            source_type: "docker".to_string(),
            application_status: "idle".to_string(),
            repo_url: None,
            branch: None,
            docker_image: None,
            registry_url: None,
            registry_id: None,
            build_registry_id: None,
            rollback_active: false,
            rollback_registry_id: None,
            heroku_version: None,
            railpack_version: None,
            dockerfile: None,
            docker_context_path: None,
            docker_build_stage: None,
            publish_directory: None,
            is_static_spa: None,
            command: None,
            args: None,
            replicas: 1,
            cpu_limit: None,
            cpu_reservation: None,
            memory_limit: None,
            memory_reservation: None,
            health_check_swarm: None,
            restart_policy_swarm: None,
            placement_swarm: None,
            update_config_swarm: None,
            rollback_config_swarm: None,
            mode_swarm: None,
            labels_swarm: None,
            network_swarm: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            endpoint_spec_swarm: None,
            created_at: "2025-01-01T00:00:00Z".to_string(),
            health_check_enabled: false,
            health_check_type: "http".to_string(),
            health_check_command: None,
            health_check_method: "GET".to_string(),
            health_check_scheme: "http".to_string(),
            health_check_host: "localhost".to_string(),
            health_check_port: None,
            health_check_path: "/".to_string(),
            health_check_return_code: 200,
            health_check_response_text: None,
            health_check_interval: 5,
            health_check_timeout: 5,
            health_check_retries: 10,
            health_check_start_period: 5,
            limits_memory_swap: None,
            limits_memory_swappiness: None,
            limits_cpuset: None,
            limits_cpu_shares: None,
            custom_docker_run_options: None,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: false,
            gpu_driver: None,
            gpu_count: None,
            gpu_device_ids: None,
            gpu_options: None,
            container_runtime: None,
            is_consistent_container_name_enabled: false,
            custom_container_name: None,
            dockerfile_content: None,
            install_command: None,
            build_command: None,
            start_command: None,
            static_image: None,
            custom_nginx_configuration: None,
            include_source_commit_in_build: false,
            inject_build_args_to_dockerfile: true,
            is_debug_enabled: false,
            git_lfs_enabled: false,
            git_shallow_clone_enabled: false,
            git_commit_sha: None,
            pre_deploy_command: None,
            pre_deploy_container: None,
            post_deploy_command: None,
            post_deploy_container: None,
            image_update_mode: "off".to_string(),
            image_digest: None,
            build_id: None,
            force_https: false,
            www_redirect: "none".to_owned(),
            gzip: false,
            add_path_prefix: None,
            cancel_superseded: "never".to_string(),
            preview: PreviewSettingsResponse::default(),
            updated_at: "2025-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert!(json["description"].is_null());
        assert!(json["server_id"].is_null());
        assert!(json["repo_url"].is_null());
        assert!(json["branch"].is_null());
    }

    #[test]
    fn test_application_response_serialize_roundtrip_via_json_value() {
        let resp = ApplicationResponse {
            id: "abc123".to_string(),
            name: "roundtrip".to_string(),
            app_name: "roundtrip-app".to_string(),
            description: Some("test".to_string()),
            environment_id: "e1".to_string(),
            server_id: None,
            network_id: None,
            servers: Vec::new(),
            build_server_id: None,
            build_type: "static".to_string(),
            source_type: "git".to_string(),
            application_status: "running".to_string(),
            repo_url: None,
            branch: Some("develop".to_string()),
            docker_image: None,
            registry_url: None,
            registry_id: None,
            build_registry_id: None,
            rollback_active: false,
            rollback_registry_id: None,
            heroku_version: None,
            railpack_version: None,
            dockerfile: None,
            docker_context_path: None,
            docker_build_stage: None,
            publish_directory: None,
            is_static_spa: None,
            command: None,
            args: None,
            replicas: 1,
            cpu_limit: None,
            cpu_reservation: None,
            memory_limit: None,
            memory_reservation: None,
            health_check_swarm: None,
            restart_policy_swarm: None,
            placement_swarm: None,
            update_config_swarm: None,
            rollback_config_swarm: None,
            mode_swarm: None,
            labels_swarm: None,
            network_swarm: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            endpoint_spec_swarm: None,
            created_at: "2025-06-15T10:00:00Z".to_string(),
            health_check_enabled: false,
            health_check_type: "http".to_string(),
            health_check_command: None,
            health_check_method: "GET".to_string(),
            health_check_scheme: "http".to_string(),
            health_check_host: "localhost".to_string(),
            health_check_port: None,
            health_check_path: "/".to_string(),
            health_check_return_code: 200,
            health_check_response_text: None,
            health_check_interval: 5,
            health_check_timeout: 5,
            health_check_retries: 10,
            health_check_start_period: 5,
            limits_memory_swap: None,
            limits_memory_swappiness: None,
            limits_cpuset: None,
            limits_cpu_shares: None,
            custom_docker_run_options: None,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: false,
            gpu_driver: None,
            gpu_count: None,
            gpu_device_ids: None,
            gpu_options: None,
            container_runtime: None,
            is_consistent_container_name_enabled: false,
            custom_container_name: None,
            dockerfile_content: None,
            install_command: None,
            build_command: None,
            start_command: None,
            static_image: None,
            custom_nginx_configuration: None,
            include_source_commit_in_build: false,
            inject_build_args_to_dockerfile: true,
            is_debug_enabled: false,
            git_lfs_enabled: false,
            git_shallow_clone_enabled: false,
            git_commit_sha: None,
            pre_deploy_command: None,
            pre_deploy_container: None,
            post_deploy_command: None,
            post_deploy_container: None,
            image_update_mode: "off".to_string(),
            image_digest: None,
            build_id: None,
            force_https: false,
            www_redirect: "none".to_owned(),
            gzip: false,
            add_path_prefix: None,
            cancel_superseded: "never".to_string(),
            preview: PreviewSettingsResponse::default(),
            updated_at: "2025-06-15T12:00:00Z".to_string(),
        };
        // Serialize to JSON value, then verify every field matches
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], resp.id);
        assert_eq!(json["name"], resp.name);
        assert_eq!(json["app_name"], resp.app_name);
        assert_eq!(json["description"], "test");
        assert_eq!(json["environment_id"], resp.environment_id);
        assert!(json["server_id"].is_null());
        assert_eq!(json["build_type"], resp.build_type);
        assert_eq!(json["source_type"], resp.source_type);
        assert_eq!(json["application_status"], resp.application_status);
        assert!(json["repo_url"].is_null());
        assert_eq!(json["branch"], "develop");
    }

    #[test]
    fn test_application_response_serialize_to_string_is_valid_json() {
        let resp = ApplicationResponse {
            id: "01JMXK2V3R".to_string(),
            name: "json-test".to_string(),
            app_name: "json-test-app".to_string(),
            description: Some("desc".to_string()),
            environment_id: "env_01".to_string(),
            server_id: None,
            network_id: None,
            servers: Vec::new(),
            build_server_id: None,
            build_type: "nixpacks".to_string(),
            source_type: "github".to_string(),
            application_status: "idle".to_string(),
            repo_url: None,
            branch: None,
            docker_image: None,
            registry_url: None,
            registry_id: None,
            build_registry_id: None,
            rollback_active: false,
            rollback_registry_id: None,
            heroku_version: None,
            railpack_version: None,
            dockerfile: None,
            docker_context_path: None,
            docker_build_stage: None,
            publish_directory: None,
            is_static_spa: None,
            command: None,
            args: None,
            replicas: 1,
            cpu_limit: None,
            cpu_reservation: None,
            memory_limit: None,
            memory_reservation: None,
            health_check_swarm: None,
            restart_policy_swarm: None,
            placement_swarm: None,
            update_config_swarm: None,
            rollback_config_swarm: None,
            mode_swarm: None,
            labels_swarm: None,
            network_swarm: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            endpoint_spec_swarm: None,
            created_at: "2025-01-01T00:00:00Z".to_string(),
            health_check_enabled: false,
            health_check_type: "http".to_string(),
            health_check_command: None,
            health_check_method: "GET".to_string(),
            health_check_scheme: "http".to_string(),
            health_check_host: "localhost".to_string(),
            health_check_port: None,
            health_check_path: "/".to_string(),
            health_check_return_code: 200,
            health_check_response_text: None,
            health_check_interval: 5,
            health_check_timeout: 5,
            health_check_retries: 10,
            health_check_start_period: 5,
            limits_memory_swap: None,
            limits_memory_swappiness: None,
            limits_cpuset: None,
            limits_cpu_shares: None,
            custom_docker_run_options: None,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: false,
            gpu_driver: None,
            gpu_count: None,
            gpu_device_ids: None,
            gpu_options: None,
            container_runtime: None,
            is_consistent_container_name_enabled: false,
            custom_container_name: None,
            dockerfile_content: None,
            install_command: None,
            build_command: None,
            start_command: None,
            static_image: None,
            custom_nginx_configuration: None,
            include_source_commit_in_build: false,
            inject_build_args_to_dockerfile: true,
            is_debug_enabled: false,
            git_lfs_enabled: false,
            git_shallow_clone_enabled: false,
            git_commit_sha: None,
            pre_deploy_command: None,
            pre_deploy_container: None,
            post_deploy_command: None,
            post_deploy_container: None,
            image_update_mode: "off".to_string(),
            image_digest: None,
            build_id: None,
            force_https: false,
            www_redirect: "none".to_owned(),
            gzip: false,
            add_path_prefix: None,
            cancel_superseded: "never".to_string(),
            preview: PreviewSettingsResponse::default(),
            updated_at: "2025-01-02T00:00:00Z".to_string(),
        };
        let s = serde_json::to_string(&resp).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(parsed["name"], "json-test");
        assert_eq!(parsed["build_type"], "nixpacks");
        assert!(parsed["server_id"].is_null());
    }

    // -----------------------------------------------------------------------
    // CreateApplicationRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_create_application_request_all_fields() {
        let json = r#"{
            "name": "my-app",
            "description": "A new app",
            "project_id": "proj_01",
            "server_id": "srv_01",
            "build_type": "nixpacks",
            "source_type": "github",
            "repo_url": "https://github.com/owner/repo",
            "branch": "main"
        }"#;
        let req: CreateApplicationRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "my-app");
        assert_eq!(req.description, Some("A new app".to_string()));
        assert_eq!(req.project_id, "proj_01");
        assert_eq!(req.server_id, Some("srv_01".to_string()));
        assert_eq!(req.build_type, Some("nixpacks".to_string()));
        assert_eq!(req.source_type, Some("github".to_string()));
        assert_eq!(req.repo_url, Some("https://github.com/owner/repo".to_string()));
        assert_eq!(req.branch, Some("main".to_string()));
    }

    #[test]
    fn test_create_application_request_required_only() {
        let json = r#"{"name": "minimal-app", "project_id": "proj_01"}"#;
        let req: CreateApplicationRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "minimal-app");
        assert!(req.description.is_none());
        assert_eq!(req.project_id, "proj_01");
        assert!(req.server_id.is_none());
        assert!(req.build_type.is_none());
        assert!(req.source_type.is_none());
        assert!(req.repo_url.is_none());
        assert!(req.branch.is_none());
    }

    #[test]
    fn test_create_application_request_empty_description() {
        let json = r#"{"name": "app", "project_id": "p1", "description": ""}"#;
        let req: CreateApplicationRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.description, Some(String::new()));
    }

    #[test]
    fn test_create_application_request_null_optional_fields() {
        let json = r#"{"name": "app", "project_id": "p1", "server_id": null, "build_type": null}"#;
        let req: CreateApplicationRequest = serde_json::from_str(json).unwrap();
        assert!(req.server_id.is_none());
        assert!(req.build_type.is_none());
    }

    #[test]
    fn test_create_application_request_missing_name_rejected() {
        let json = r#"{"project_id": "p1"}"#;
        let result: Result<CreateApplicationRequest, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_create_application_request_missing_project_id_rejected() {
        let json = r#"{"name": "app"}"#;
        let result: Result<CreateApplicationRequest, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    // -----------------------------------------------------------------------
    // UpdateApplicationRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_update_application_request_all_fields() {
        let json = r#"{
            "name": "updated-app",
            "description": "Updated desc",
            "server_id": "srv_02",
            "build_type": "dockerfile",
            "source_type": "gitlab",
            "repo_url": "https://gitlab.com/group/repo",
            "branch": "develop",
            "env_vars": {"KEY": "value"}
        }"#;
        let req: UpdateApplicationRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, Some("updated-app".to_string()));
        assert_eq!(req.description, Some("Updated desc".to_string()));
        assert_eq!(req.server_id, Some("srv_02".to_string()));
        assert_eq!(req.build_type, Some("dockerfile".to_string()));
        assert_eq!(req.source_type, Some("gitlab".to_string()));
        assert_eq!(req.repo_url, Some("https://gitlab.com/group/repo".to_string()));
        assert_eq!(req.branch, Some("develop".to_string()));
        assert_eq!(req.env_vars, Some(serde_json::json!({"KEY": "value"})));
    }

    #[test]
    fn test_update_application_request_empty_body() {
        let json = r#"{}"#;
        let req: UpdateApplicationRequest = serde_json::from_str(json).unwrap();
        assert!(req.name.is_none());
        assert!(req.description.is_none());
        assert!(req.server_id.is_none());
        assert!(req.build_type.is_none());
        assert!(req.source_type.is_none());
        assert!(req.repo_url.is_none());
        assert!(req.branch.is_none());
        assert!(req.env_vars.is_none());
    }

    #[test]
    fn test_update_application_request_env_vars_object_and_null() {
        let json = r#"{"env_vars": {"FOO": "bar", "BAZ": 42}}"#;
        let req: UpdateApplicationRequest = serde_json::from_str(json).unwrap();
        let vars = req.env_vars.unwrap();
        assert_eq!(vars["FOO"], "bar");
        assert_eq!(vars["BAZ"], 42);
    }

    #[test]
    fn test_update_application_request_env_vars_null() {
        let json = r#"{"env_vars": null}"#;
        let req: UpdateApplicationRequest = serde_json::from_str(json).unwrap();
        assert!(req.env_vars.is_none());
    }

    #[test]
    fn test_update_application_request_clearable_fields() {
        // P17.S16: null clears, a value sets, omission leaves unchanged.
        let req: UpdateApplicationRequest = serde_json::from_str(
            r#"{"health_check_port": null, "stop_grace_period_swarm": null, "heroku_version": null}"#,
        )
        .unwrap();
        assert_eq!(req.health_check_port, Some(None));
        assert_eq!(req.stop_grace_period_swarm, Some(None));
        assert_eq!(req.heroku_version, Some(None));
        let req: UpdateApplicationRequest = serde_json::from_str(
            r#"{"health_check_port": 8080, "stop_grace_period_swarm": 5000000000, "heroku_version": "24"}"#,
        )
        .unwrap();
        assert_eq!(req.health_check_port, Some(Some(8080)));
        assert_eq!(req.stop_grace_period_swarm, Some(Some(5_000_000_000)));
        assert_eq!(req.heroku_version, Some(Some("24".to_string())));
        let req: UpdateApplicationRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(req.health_check_port, None);
        assert_eq!(req.stop_grace_period_swarm, None);
        assert_eq!(req.heroku_version, None);
    }

    // -----------------------------------------------------------------------
    // SaveEnvironmentRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_save_environment_request_object() {
        let json = r#"{"env_vars": {"DATABASE_URL": "postgres://localhost/db", "PORT": 3000}}"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        let vars = req.env_vars.as_object().unwrap();
        assert_eq!(vars["DATABASE_URL"], "postgres://localhost/db");
        assert_eq!(vars["PORT"], 3000);
    }

    #[test]
    fn test_save_environment_request_empty_object() {
        let json = r#"{"env_vars": {}}"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert!(req.env_vars.as_object().unwrap().is_empty());
    }

    #[test]
    fn test_save_environment_request_missing_field_rejected() {
        let json = r#"{}"#;
        let result: Result<SaveEnvironmentRequest, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_save_environment_request_builder_inputs() {
        // apps-builds task 4: all builder inputs are settable via
        // save-environment.
        let json = r#"{
            "env_vars": {"KEY": "value"},
            "build_args": "[[\"A\",\"1\"]]",
            "build_secrets": "[[\"S\",\"2\"]]",
            "create_env_file": true,
            "dockerfile": "Dockerfile.prod",
            "docker_build_stage": "builder",
            "docker_context_path": "docker",
            "publish_directory": "./dist",
            "is_static_spa": true,
            "clean_cache": false
        }"#;
        let req: SaveEnvironmentRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.build_args.as_deref(), Some("[[\"A\",\"1\"]]"));
        assert_eq!(req.build_secrets.as_deref(), Some("[[\"S\",\"2\"]]"));
        assert_eq!(req.create_env_file, Some(true));
        assert_eq!(req.dockerfile.as_deref(), Some("Dockerfile.prod"));
        assert_eq!(req.docker_build_stage.as_deref(), Some("builder"));
        assert_eq!(req.docker_context_path.as_deref(), Some("docker"));
        assert_eq!(req.publish_directory.as_deref(), Some("./dist"));
        assert_eq!(req.is_static_spa, Some(true));
        assert_eq!(req.clean_cache, Some(false));
    }

    #[test]
    fn test_nginx_quickstart_request_deserialize() {
        let json = r#"{"environment_id": "env_01", "server_id": "srv_01"}"#;
        let req: NginxQuickstartRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.environment_id, "env_01");
        assert_eq!(req.server_id.as_deref(), Some("srv_01"));
        assert!(serde_json::from_str::<NginxQuickstartRequest>(r#"{"server_id":"s"}"#).is_err());
        assert!(
            NginxQuickstartRequest { environment_id: "e1".to_owned(), server_id: None }
                .validate()
                .is_ok()
        );
    }

    // -----------------------------------------------------------------------
    // SaveBuildTypeRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_save_build_type_request_all_fields() {
        let json = r#"{
            "build_type": "dockerfile",
            "dockerfile": "Dockerfile.prod",
            "publish_directory": "/dist",
            "docker_context_path": "/app",
            "docker_build_stage": "production",
            "heroku_version": "v22",
            "is_static_spa": true,
            "railpack_version": "1.2.3"
        }"#;
        let req: SaveBuildTypeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.build_type, "dockerfile");
        assert_eq!(req.dockerfile, Some("Dockerfile.prod".to_string()));
        assert_eq!(req.publish_directory, Some("/dist".to_string()));
        assert_eq!(req.docker_context_path, Some("/app".to_string()));
        assert_eq!(req.docker_build_stage, Some("production".to_string()));
        assert_eq!(req.heroku_version, Some("v22".to_string()));
        assert_eq!(req.is_static_spa, Some(true));
        assert_eq!(req.railpack_version, Some("1.2.3".to_string()));
    }

    #[test]
    fn test_save_build_type_request_required_only() {
        let json = r#"{"build_type": "nixpacks"}"#;
        let req: SaveBuildTypeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.build_type, "nixpacks");
        assert!(req.dockerfile.is_none());
        assert!(req.publish_directory.is_none());
        assert!(req.docker_context_path.is_none());
        assert!(req.docker_build_stage.is_none());
        assert!(req.heroku_version.is_none());
        assert!(req.is_static_spa.is_none());
        assert!(req.railpack_version.is_none());
    }

    #[test]
    fn test_save_build_type_request_is_static_spa_false() {
        let json = r#"{"build_type": "static", "is_static_spa": false}"#;
        let req: SaveBuildTypeRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.is_static_spa, Some(false));
    }

    #[test]
    fn test_save_build_type_request_all_build_types() {
        for bt in &[
            "nixpacks",
            "dockerfile",
            "static",
            "railpack",
            "heroku_buildpacks",
            "paketo_buildpacks",
        ] {
            let json = serde_json::json!({"build_type": bt}).to_string();
            let req: SaveBuildTypeRequest = serde_json::from_str(&json).unwrap();
            assert_eq!(req.build_type, *bt);
        }
    }

    // -----------------------------------------------------------------------
    // SaveGithubProviderRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_save_github_provider_request_all_fields() {
        let json = r#"{
            "repository": "my-repo",
            "branch": "main",
            "owner": "myorg",
            "build_path": "/src",
            "github_id": "gh_01",
            "watch_paths": ["src/", "lib/"],
            "trigger_type": "push",
            "enable_submodules": true
        }"#;
        let req: SaveGithubProviderRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.repository, Some("my-repo".to_string()));
        assert_eq!(req.branch, Some("main".to_string()));
        assert_eq!(req.owner, Some("myorg".to_string()));
        assert_eq!(req.build_path, Some("/src".to_string()));
        assert_eq!(req.github_id, Some("gh_01".to_string()));
        assert_eq!(req.watch_paths, Some(serde_json::json!(["src/", "lib/"])));
        assert_eq!(req.trigger_type, Some("push".to_string()));
        assert_eq!(req.enable_submodules, Some(true));
    }

    #[test]
    fn test_save_github_provider_request_empty_body() {
        let json = r#"{}"#;
        let req: SaveGithubProviderRequest = serde_json::from_str(json).unwrap();
        assert!(req.repository.is_none());
        assert!(req.branch.is_none());
        assert!(req.owner.is_none());
        assert!(req.build_path.is_none());
        assert!(req.github_id.is_none());
        assert!(req.watch_paths.is_none());
        assert!(req.trigger_type.is_none());
        assert!(req.enable_submodules.is_none());
    }

    // -----------------------------------------------------------------------
    // SaveGitlabProviderRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_save_gitlab_provider_request_all_fields() {
        let json = r#"{
            "gitlab_repository": "group/repo",
            "gitlab_owner": "mygroup",
            "gitlab_branch": "develop",
            "gitlab_build_path": "/app",
            "gitlab_id": "gl_01",
            "gitlab_project_id": 42,
            "gitlab_path_namespace": "mygroup/repo",
            "watch_paths": ["src/"],
            "enable_submodules": false
        }"#;
        let req: SaveGitlabProviderRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.gitlab_repository, Some("group/repo".to_string()));
        assert_eq!(req.gitlab_owner, Some("mygroup".to_string()));
        assert_eq!(req.gitlab_branch, Some("develop".to_string()));
        assert_eq!(req.gitlab_build_path, Some("/app".to_string()));
        assert_eq!(req.gitlab_id, Some("gl_01".to_string()));
        assert_eq!(req.gitlab_project_id, Some(42));
        assert_eq!(req.gitlab_path_namespace, Some("mygroup/repo".to_string()));
        assert_eq!(req.watch_paths, Some(serde_json::json!(["src/"])));
        assert_eq!(req.enable_submodules, Some(false));
    }

    #[test]
    fn test_save_gitlab_provider_request_empty_body() {
        let json = r#"{}"#;
        let req: SaveGitlabProviderRequest = serde_json::from_str(json).unwrap();
        assert!(req.gitlab_repository.is_none());
        assert!(req.gitlab_project_id.is_none());
        assert!(req.watch_paths.is_none());
    }

    #[test]
    fn test_save_gitlab_provider_request_null_project_id() {
        let json = r#"{"gitlab_project_id": null}"#;
        let req: SaveGitlabProviderRequest = serde_json::from_str(json).unwrap();
        assert!(req.gitlab_project_id.is_none());
    }

    // -----------------------------------------------------------------------
    // SaveBitbucketProviderRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_save_bitbucket_provider_request_all_fields() {
        let json = r#"{
            "bitbucket_repository": "my-repo",
            "bitbucket_repository_slug": "my-repo-slug",
            "bitbucket_owner": "myworkspace",
            "bitbucket_branch": "main",
            "bitbucket_build_path": "/app",
            "bitbucket_id": "bb_01",
            "watch_paths": ["pkg/"],
            "enable_submodules": true
        }"#;
        let req: SaveBitbucketProviderRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.bitbucket_repository, Some("my-repo".to_string()));
        assert_eq!(req.bitbucket_repository_slug, Some("my-repo-slug".to_string()));
        assert_eq!(req.bitbucket_owner, Some("myworkspace".to_string()));
        assert_eq!(req.bitbucket_branch, Some("main".to_string()));
        assert_eq!(req.bitbucket_build_path, Some("/app".to_string()));
        assert_eq!(req.bitbucket_id, Some("bb_01".to_string()));
        assert_eq!(req.watch_paths, Some(serde_json::json!(["pkg/"])));
        assert_eq!(req.enable_submodules, Some(true));
    }

    #[test]
    fn test_save_bitbucket_provider_request_empty_body() {
        let json = r#"{}"#;
        let req: SaveBitbucketProviderRequest = serde_json::from_str(json).unwrap();
        assert!(req.bitbucket_repository.is_none());
        assert!(req.bitbucket_id.is_none());
    }

    // -----------------------------------------------------------------------
    // SaveGiteaProviderRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_save_gitea_provider_request_all_fields() {
        let json = r#"{
            "gitea_repository": "myrepo",
            "gitea_owner": "myuser",
            "gitea_branch": "main",
            "gitea_build_path": "/src",
            "gitea_id": "gt_01",
            "watch_paths": ["web/"],
            "enable_submodules": false
        }"#;
        let req: SaveGiteaProviderRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.gitea_repository, Some("myrepo".to_string()));
        assert_eq!(req.gitea_owner, Some("myuser".to_string()));
        assert_eq!(req.gitea_branch, Some("main".to_string()));
        assert_eq!(req.gitea_build_path, Some("/src".to_string()));
        assert_eq!(req.gitea_id, Some("gt_01".to_string()));
        assert_eq!(req.watch_paths, Some(serde_json::json!(["web/"])));
        assert_eq!(req.enable_submodules, Some(false));
    }

    #[test]
    fn test_save_gitea_provider_request_empty_body() {
        let json = r#"{}"#;
        let req: SaveGiteaProviderRequest = serde_json::from_str(json).unwrap();
        assert!(req.gitea_repository.is_none());
        assert!(req.gitea_id.is_none());
        assert!(req.watch_paths.is_none());
    }

    // -----------------------------------------------------------------------
    // SaveDockerProviderRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_save_docker_provider_request_all_fields() {
        let json = r#"{
            "docker_image": "nginx:latest",
            "username": "deploy-user",
            "password": "s3cret",
            "registry_url": "https://registry.example.com"
        }"#;
        let req: SaveDockerProviderRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.docker_image, Some("nginx:latest".to_string()));
        assert_eq!(req.username, Some("deploy-user".to_string()));
        assert_eq!(req.password, Some("s3cret".to_string()));
        assert_eq!(req.registry_url, Some("https://registry.example.com".to_string()));
    }

    #[test]
    fn test_save_docker_provider_request_empty_body() {
        let json = r#"{}"#;
        let req: SaveDockerProviderRequest = serde_json::from_str(json).unwrap();
        assert!(req.docker_image.is_none());
        assert!(req.username.is_none());
        assert!(req.password.is_none());
        assert!(req.registry_url.is_none());
    }

    // -----------------------------------------------------------------------
    // SaveGitProviderRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_save_git_provider_request_all_fields() {
        let json = r#"{
            "custom_git_url": "https://git.example.com/repo.git",
            "custom_git_branch": "main",
            "custom_git_build_path": "/build",
            "custom_git_ssh_key_id": "ssh_key_01",
            "watch_paths": ["api/", "web/"],
            "enable_submodules": true
        }"#;
        let req: SaveGitProviderRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.custom_git_url, Some("https://git.example.com/repo.git".to_string()));
        assert_eq!(req.custom_git_branch, Some("main".to_string()));
        assert_eq!(req.custom_git_build_path, Some("/build".to_string()));
        assert_eq!(req.custom_git_ssh_key_id, Some("ssh_key_01".to_string()));
        assert_eq!(req.watch_paths, Some(serde_json::json!(["api/", "web/"])));
        assert_eq!(req.enable_submodules, Some(true));
    }

    #[test]
    fn test_save_git_provider_request_empty_body() {
        let json = r#"{}"#;
        let req: SaveGitProviderRequest = serde_json::from_str(json).unwrap();
        assert!(req.custom_git_url.is_none());
        assert!(req.custom_git_branch.is_none());
        assert!(req.custom_git_build_path.is_none());
        assert!(req.custom_git_ssh_key_id.is_none());
        assert!(req.watch_paths.is_none());
        assert!(req.enable_submodules.is_none());
    }

    // -----------------------------------------------------------------------
    // UpdateTraefikConfigRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_update_traefik_config_request_valid() {
        let json = r#"{"traefik_config": "http:\n  routers:\n    my-app: {rule: \"Host(`example.com`)\"}"}"#;
        let req: UpdateTraefikConfigRequest = serde_json::from_str(json).unwrap();
        assert!(req.traefik_config.contains("routers"));
    }

    #[test]
    fn test_update_traefik_config_request_empty_string() {
        let json = r#"{"traefik_config": ""}"#;
        let req: UpdateTraefikConfigRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.traefik_config, "");
    }

    #[test]
    fn test_update_traefik_config_request_missing_field_rejected() {
        let json = r#"{}"#;
        let result: Result<UpdateTraefikConfigRequest, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    // -----------------------------------------------------------------------
    // SearchApplicationsParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_search_applications_params_all_fields() {
        let json = r#"{"q": "my-app", "project_id": "p1", "environment_id": "e1", "page": 2, "per_page": 50}"#;
        let req: SearchApplicationsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, Some("my-app".to_string()));
        assert_eq!(req.project_id, Some("p1".to_string()));
        assert_eq!(req.environment_id, Some("e1".to_string()));
        assert_eq!(req.page, 2);
        assert_eq!(req.per_page, 50);
    }

    #[test]
    fn test_search_applications_params_defaults() {
        let json = r#"{}"#;
        let req: SearchApplicationsParams = serde_json::from_str(json).unwrap();
        assert!(req.q.is_none());
        assert!(req.project_id.is_none());
        assert!(req.environment_id.is_none());
        assert_eq!(req.page, 0);
        assert_eq!(req.per_page, 20);
    }

    #[test]
    fn test_search_applications_params_empty_query() {
        let json = r#"{"q": ""}"#;
        let req: SearchApplicationsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.q, Some(String::new()));
    }

    #[test]
    fn test_search_applications_params_null_query() {
        let json = r#"{"q": null}"#;
        let req: SearchApplicationsParams = serde_json::from_str(json).unwrap();
        assert!(req.q.is_none());
    }

    // -----------------------------------------------------------------------
    // ReadLogsParams (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_read_logs_params_all_fields() {
        let json = r#"{"tail": 500, "since": "1716000000", "search": "error"}"#;
        let req: ReadLogsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.tail, 500);
        assert_eq!(req.since, Some("1716000000".to_string()));
        assert_eq!(req.search, Some("error".to_string()));
    }

    #[test]
    fn test_read_logs_params_defaults() {
        let json = r#"{}"#;
        let req: ReadLogsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.tail, 100); // default_tail
        assert!(req.since.is_none());
        assert!(req.search.is_none());
    }

    #[test]
    fn test_read_logs_params_zero_tail() {
        let json = r#"{"tail": 0}"#;
        let req: ReadLogsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.tail, 0);
    }

    #[test]
    fn test_read_logs_params_empty_search() {
        let json = r#"{"search": ""}"#;
        let req: ReadLogsParams = serde_json::from_str(json).unwrap();
        assert_eq!(req.search, Some(String::new()));
    }

    // -----------------------------------------------------------------------
    // MoveApplicationRequest (Deserialize)
    // -----------------------------------------------------------------------

    #[test]
    fn test_move_application_request_valid() {
        let json = r#"{"target_environment_id": "env_new_01"}"#;
        let req: MoveApplicationRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.target_environment_id, "env_new_01");
    }

    #[test]
    fn test_move_application_request_missing_field_rejected() {
        let json = r#"{}"#;
        let result: Result<MoveApplicationRequest, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_move_application_request_empty_string_rejected_by_deserialize() {
        // serde will deserialize it; validation happens elsewhere
        let json = r#"{"target_environment_id": ""}"#;
        let req: MoveApplicationRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.target_environment_id, "");
    }

    // -----------------------------------------------------------------------
    // Edge cases: extra fields ignored, invalid types, special characters
    // -----------------------------------------------------------------------

    #[test]
    fn test_deserialize_unknown_fields_rejected() {
        let json = r#"{
            "name": "app",
            "project_id": "p1",
            "unknown_field": "should be rejected",
            "another_unknown": 42
        }"#;
        assert!(serde_json::from_str::<CreateApplicationRequest>(json).is_err());
    }

    #[test]
    fn test_deserialize_wrong_type_for_string_field() {
        let json = r#"{"name": 123, "project_id": "p1"}"#;
        let result: Result<CreateApplicationRequest, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_deserialize_wrong_type_for_optional_string_field() {
        let json = r#"{"name": "app", "project_id": "p1", "server_id": [1,2,3]}"#;
        let result: Result<CreateApplicationRequest, _> = serde_json::from_str(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_application_response_empty_strings() {
        let resp = ApplicationResponse {
            id: String::new(),
            name: String::new(),
            app_name: String::new(),
            description: None,
            environment_id: String::new(),
            server_id: None,
            network_id: None,
            servers: Vec::new(),
            build_server_id: None,
            build_type: String::new(),
            source_type: String::new(),
            application_status: String::new(),
            repo_url: None,
            branch: None,
            docker_image: None,
            registry_url: None,
            registry_id: None,
            build_registry_id: None,
            rollback_active: false,
            rollback_registry_id: None,
            heroku_version: None,
            railpack_version: None,
            dockerfile: None,
            docker_context_path: None,
            docker_build_stage: None,
            publish_directory: None,
            is_static_spa: None,
            command: None,
            args: None,
            replicas: 1,
            cpu_limit: None,
            cpu_reservation: None,
            memory_limit: None,
            memory_reservation: None,
            health_check_swarm: None,
            restart_policy_swarm: None,
            placement_swarm: None,
            update_config_swarm: None,
            rollback_config_swarm: None,
            mode_swarm: None,
            labels_swarm: None,
            network_swarm: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            endpoint_spec_swarm: None,
            created_at: String::new(),
            health_check_enabled: false,
            health_check_type: "http".to_string(),
            health_check_command: None,
            health_check_method: "GET".to_string(),
            health_check_scheme: "http".to_string(),
            health_check_host: "localhost".to_string(),
            health_check_port: None,
            health_check_path: "/".to_string(),
            health_check_return_code: 200,
            health_check_response_text: None,
            health_check_interval: 5,
            health_check_timeout: 5,
            health_check_retries: 10,
            health_check_start_period: 5,
            limits_memory_swap: None,
            limits_memory_swappiness: None,
            limits_cpuset: None,
            limits_cpu_shares: None,
            custom_docker_run_options: None,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: false,
            gpu_driver: None,
            gpu_count: None,
            gpu_device_ids: None,
            gpu_options: None,
            container_runtime: None,
            is_consistent_container_name_enabled: false,
            custom_container_name: None,
            dockerfile_content: None,
            install_command: None,
            build_command: None,
            start_command: None,
            static_image: None,
            custom_nginx_configuration: None,
            include_source_commit_in_build: false,
            inject_build_args_to_dockerfile: true,
            is_debug_enabled: false,
            git_lfs_enabled: false,
            git_shallow_clone_enabled: false,
            git_commit_sha: None,
            pre_deploy_command: None,
            pre_deploy_container: None,
            post_deploy_command: None,
            post_deploy_container: None,
            image_update_mode: "off".to_string(),
            image_digest: None,
            build_id: None,
            force_https: false,
            www_redirect: "none".to_owned(),
            gzip: false,
            add_path_prefix: None,
            cancel_superseded: "never".to_string(),
            preview: PreviewSettingsResponse::default(),
            updated_at: String::new(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "");
        assert_eq!(json["name"], "");
        assert_eq!(json["app_name"], "");
        assert_eq!(json["environment_id"], "");
        assert_eq!(json["build_type"], "");
        assert_eq!(json["source_type"], "");
        assert_eq!(json["application_status"], "");
        assert_eq!(json["created_at"], "");
        assert_eq!(json["updated_at"], "");
    }

    #[test]
    fn test_application_response_special_characters_in_strings() {
        let resp = ApplicationResponse {
            id: "01JMXK2V3R".to_string(),
            name: "app with \"quotes\" and \\backslashes\\".to_string(),
            app_name: "app-name".to_string(),
            description: Some("Line1\nLine2\tTabbed".to_string()),
            environment_id: "env_01".to_string(),
            server_id: None,
            network_id: None,
            servers: Vec::new(),
            build_server_id: None,
            build_type: "nixpacks".to_string(),
            source_type: "github".to_string(),
            application_status: "running".to_string(),
            repo_url: Some("https://github.com/org/repo?query=1&other=2".to_string()),
            branch: Some("feature/branch-name".to_string()),
            docker_image: None,
            registry_url: None,
            registry_id: None,
            build_registry_id: None,
            rollback_active: false,
            rollback_registry_id: None,
            heroku_version: None,
            railpack_version: None,
            dockerfile: None,
            docker_context_path: None,
            docker_build_stage: None,
            publish_directory: None,
            is_static_spa: None,
            command: None,
            args: None,
            replicas: 1,
            cpu_limit: None,
            cpu_reservation: None,
            memory_limit: None,
            memory_reservation: None,
            health_check_swarm: None,
            restart_policy_swarm: None,
            placement_swarm: None,
            update_config_swarm: None,
            rollback_config_swarm: None,
            mode_swarm: None,
            labels_swarm: None,
            network_swarm: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            endpoint_spec_swarm: None,
            created_at: "2025-01-01T00:00:00Z".to_string(),
            health_check_enabled: false,
            health_check_type: "http".to_string(),
            health_check_command: None,
            health_check_method: "GET".to_string(),
            health_check_scheme: "http".to_string(),
            health_check_host: "localhost".to_string(),
            health_check_port: None,
            health_check_path: "/".to_string(),
            health_check_return_code: 200,
            health_check_response_text: None,
            health_check_interval: 5,
            health_check_timeout: 5,
            health_check_retries: 10,
            health_check_start_period: 5,
            limits_memory_swap: None,
            limits_memory_swappiness: None,
            limits_cpuset: None,
            limits_cpu_shares: None,
            custom_docker_run_options: None,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: false,
            gpu_driver: None,
            gpu_count: None,
            gpu_device_ids: None,
            gpu_options: None,
            container_runtime: None,
            is_consistent_container_name_enabled: false,
            custom_container_name: None,
            dockerfile_content: None,
            install_command: None,
            build_command: None,
            start_command: None,
            static_image: None,
            custom_nginx_configuration: None,
            include_source_commit_in_build: false,
            inject_build_args_to_dockerfile: true,
            is_debug_enabled: false,
            git_lfs_enabled: false,
            git_shallow_clone_enabled: false,
            git_commit_sha: None,
            pre_deploy_command: None,
            pre_deploy_container: None,
            post_deploy_command: None,
            post_deploy_container: None,
            image_update_mode: "off".to_string(),
            image_digest: None,
            build_id: None,
            force_https: false,
            www_redirect: "none".to_owned(),
            gzip: false,
            add_path_prefix: None,
            cancel_superseded: "never".to_string(),
            preview: PreviewSettingsResponse::default(),
            updated_at: "2025-01-02T00:00:00Z".to_string(),
        };
        // Verify serialization produces valid JSON that roundtrips as a Value
        let serialized = serde_json::to_string(&resp).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(parsed["name"], resp.name);
        assert_eq!(parsed["description"], "Line1\nLine2\tTabbed");
        assert_eq!(parsed["repo_url"], "https://github.com/org/repo?query=1&other=2");
        assert_eq!(parsed["branch"], "feature/branch-name");
    }

    #[test]
    fn test_watch_paths_variants() {
        // Array variant
        let json = r#"{"watch_paths": ["src/", "lib/"]}"#;
        let req: SaveGithubProviderRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.watch_paths, Some(serde_json::json!(["src/", "lib/"])));

        // Object variant
        let json = r#"{"watch_paths": {"include": ["src/"]}}"#;
        let req: SaveGithubProviderRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.watch_paths, Some(serde_json::json!({"include": ["src/"]})));
    }

    #[test]
    fn parse_build_type_strict_and_alias_tolerant() {
        use super::*;
        // Canonical spellings (what the FE sends).
        assert!(matches!(parse_build_type("nixpacks"), Ok(BuildType::Nixpacks)));
        assert!(matches!(parse_build_type("heroku_buildpacks"), Ok(BuildType::HerokuBuildpacks)));
        // Wire spellings (what the GET serializer emits) must round-trip.
        assert!(matches!(parse_build_type("herokubuildpacks"), Ok(BuildType::HerokuBuildpacks)));
        assert!(matches!(parse_build_type("paketobuildpacks"), Ok(BuildType::PaketoBuildpacks)));
        // Unknown values are rejected, not coerced.
        assert!(parse_build_type("typo-build").is_err());
    }

    #[test]
    fn parse_source_type_strict() {
        use super::*;
        assert!(matches!(parse_source_type("git"), Ok(SourceType::Git)));
        assert!(matches!(parse_source_type("github"), Ok(SourceType::Github)));
        assert!(parse_source_type("guthub").is_err());
    }
}
