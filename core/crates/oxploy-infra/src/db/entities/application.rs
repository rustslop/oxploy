//! Maps to: dokploy/packages/server/src/db/schema/application.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::{
    ApplicationStatus, BuildType, CancelSuperseded, CertificateType, HealthCheckType, SourceType,
    TriggerType, WwwRedirect,
};

/// Application (service) model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "application")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "applicationId")]
    pub application_id: String,
    pub name: String,
    #[sea_orm(unique)]
    pub app_name: String,
    pub description: Option<String>,
    pub env: Option<String>,
    pub preview_env: Option<String>,
    pub watch_paths: Option<Json>,
    pub preview_build_args: Option<String>,
    pub preview_build_secrets: Option<String>,
    pub preview_labels: Option<Json>,
    pub preview_wildcard: Option<String>,
    pub preview_port: Option<i32>,
    pub preview_https: Option<bool>,
    pub preview_path: Option<String>,
    pub preview_certificate_type: CertificateType,
    pub preview_custom_cert_resolver: Option<String>,
    pub preview_limit: Option<i32>,
    pub is_preview_deployments_active: Option<bool>,
    pub preview_require_collaborator_permissions: Option<bool>,
    /// The template a preview's address is made from, with `{{pr_id}}` and
    /// `{{domain}}` (P05.S06, PRV-008); empty for the default.
    #[sea_orm(column_name = "previewUrlTemplate")]
    pub preview_url_template: Option<String>,
    /// Whether a pull request from anyone's fork gets a preview (P05.S06,
    /// PRV-009).
    #[sea_orm(column_name = "isPrDeploymentsPublicEnabled")]
    pub is_pr_deployments_public_enabled: Option<bool>,
    pub rollback_active: Option<bool>,
    pub build_args: Option<String>,
    pub build_secrets: Option<String>,
    pub memory_reservation: Option<String>,
    pub memory_limit: Option<String>,
    pub cpu_reservation: Option<String>,
    pub cpu_limit: Option<String>,
    pub title: Option<String>,
    pub enabled: Option<bool>,
    pub subtitle: Option<String>,
    pub command: Option<String>,
    pub args: Option<Json>,
    pub icon: Option<String>,
    pub refresh_token: Option<String>,
    pub source_type: SourceType,
    pub clean_cache: Option<bool>,
    pub repository: Option<String>,
    pub owner: Option<String>,
    pub branch: Option<String>,
    pub build_path: Option<String>,
    pub trigger_type: Option<TriggerType>,
    pub auto_deploy: Option<bool>,
    pub gitlab_project_id: Option<i32>,
    pub gitlab_repository: Option<String>,
    pub gitlab_owner: Option<String>,
    pub gitlab_branch: Option<String>,
    pub gitlab_build_path: Option<String>,
    pub gitlab_path_namespace: Option<String>,
    pub gitea_repository: Option<String>,
    pub gitea_owner: Option<String>,
    pub gitea_branch: Option<String>,
    pub gitea_build_path: Option<String>,
    pub bitbucket_repository: Option<String>,
    pub bitbucket_repository_slug: Option<String>,
    pub bitbucket_owner: Option<String>,
    pub bitbucket_branch: Option<String>,
    pub bitbucket_build_path: Option<String>,
    pub azure_project: Option<String>,
    pub azure_repository: Option<String>,
    pub azure_branch: Option<String>,
    pub azure_build_path: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub docker_image: Option<String>,
    pub registry_url: Option<String>,
    pub custom_git_url: Option<String>,
    pub custom_git_branch: Option<String>,
    pub custom_git_build_path: Option<String>,
    pub custom_git_ssh_key_id: Option<String>,
    pub enable_submodules: bool,
    pub dockerfile: Option<String>,
    pub docker_context_path: Option<String>,
    pub docker_build_stage: Option<String>,
    pub drop_build_path: Option<String>,
    pub health_check_swarm: Option<Json>,
    pub restart_policy_swarm: Option<Json>,
    pub placement_swarm: Option<Json>,
    pub update_config_swarm: Option<Json>,
    pub rollback_config_swarm: Option<Json>,
    pub mode_swarm: Option<Json>,
    pub labels_swarm: Option<Json>,
    pub network_swarm: Option<Json>,
    pub stop_grace_period_swarm: Option<i64>,
    pub endpoint_spec_swarm: Option<Json>,
    pub ulimits_swarm: Option<Json>,
    pub replicas: i32,
    pub application_status: ApplicationStatus,
    /// A shared variable of the team or of the server changed under this
    /// application, and no deploy since has applied it (ENV-004).
    pub needs_redeploy: bool,
    pub build_type: BuildType,
    pub railpack_version: Option<String>,
    pub heroku_version: Option<String>,
    pub publish_directory: Option<String>,
    pub is_static_spa: Option<bool>,
    pub create_env_file: bool,
    pub created_at: String,
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: String,
    #[sea_orm(column_name = "registryId")]
    pub registry_id: Option<String>,
    #[sea_orm(column_name = "rollbackRegistryId")]
    pub rollback_registry_id: Option<String>,
    #[sea_orm(column_name = "environmentId")]
    pub environment_id: String,
    #[sea_orm(column_name = "githubId")]
    pub github_id: Option<String>,
    #[sea_orm(column_name = "gitlabId")]
    pub gitlab_id: Option<String>,
    #[sea_orm(column_name = "giteaId")]
    pub gitea_id: Option<String>,
    #[sea_orm(column_name = "bitbucketId")]
    pub bitbucket_id: Option<String>,
    #[sea_orm(column_name = "azureDevopsId")]
    pub azure_devops_id: Option<String>,
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    /// Target managed Docker network for this application (RUN-024).
    #[sea_orm(column_name = "networkId")]
    pub network_id: Option<String>,
    #[sea_orm(column_name = "buildServerId")]
    pub build_server_id: Option<String>,
    #[sea_orm(column_name = "buildRegistryId")]
    pub build_registry_id: Option<String>,
    /// Managed networks to attach (upstream `networkIds`, stored as jsonb).
    #[sea_orm(column_name = "networkIds")]
    pub network_ids: Option<Json>,
    /// Skip the default `oxploy-network` attachment.
    #[sea_orm(column_name = "detachDefaultNetwork")]
    pub detach_default_network: bool,
    /// Which older deployments a new one cancels (JOB-008).
    pub cancel_superseded: CancelSuperseded,
    /// Structured container health check settings (RUN-021).
    pub health_check_enabled: bool,
    pub health_check_type: HealthCheckType,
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
    /// Remaining container options (P04.S06: RUN-008, RUN-026..RUN-031).
    pub limits_memory_swap: Option<String>,
    pub limits_memory_swappiness: Option<i32>,
    pub limits_cpuset: Option<String>,
    pub limits_cpu_shares: Option<i32>,
    pub custom_docker_run_options: Option<String>,
    pub custom_labels: Option<Json>,
    pub custom_network_aliases: Option<Json>,
    pub gpu_enabled: bool,
    pub gpu_driver: Option<String>,
    pub gpu_count: Option<String>,
    pub gpu_device_ids: Option<Json>,
    pub gpu_options: Option<String>,
    pub container_runtime: Option<String>,
    pub is_consistent_container_name_enabled: bool,
    pub custom_container_name: Option<String>,
    /// Coolify build options (P05.S03: SRC-005, BLD-011, BLD-013..BLD-017).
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
    pub pre_deploy_command: Option<String>,
    pub pre_deploy_container: Option<String>,
    pub post_deploy_command: Option<String>,
    pub post_deploy_container: Option<String>,
    /// What to do when the image tag points at a new digest (APP-020):
    /// `off`, `notify` or `redeploy`.
    pub image_update_mode: String,
    /// The digest of the image tag as the last check saw it (APP-020).
    pub image_digest: Option<String>,
    /// The build this application follows (BLD-021): its deploys take the
    /// build's newest version and build nothing.
    #[sea_orm(column_name = "buildId")]
    pub build_id: Option<String>,
    /// Routing options of the application (P09.S03): answer plain HTTP with a
    /// 301 to HTTPS.
    pub force_https: bool,
    /// Where the `www.` variant of its hosts goes (PRX-015).
    pub www_redirect: WwwRedirect,
    /// Compress the responses of the proxy.
    pub gzip: bool,
    /// A prefix added to the path of every request before it reaches the
    /// application (PRX-022).
    pub add_path_prefix: Option<String>,
    /// The secret GitHub signs a push webhook with that deploys this
    /// application when it names no GitHub account (GIT-014). Encrypted
    /// under `OXPLOY_DATA_KEY` where one is set.
    #[sea_orm(column_name = "manualWebhookSecretGithub")]
    pub manual_webhook_secret_github: Option<String>,
    /// The token GitLab sends in `X-Gitlab-Token` (GIT-014).
    #[sea_orm(column_name = "manualWebhookSecretGitlab")]
    pub manual_webhook_secret_gitlab: Option<String>,
    /// The secret Gitea signs a push webhook with (GIT-014).
    #[sea_orm(column_name = "manualWebhookSecretGitea")]
    pub manual_webhook_secret_gitea: Option<String>,
    /// The secret Bitbucket signs a push webhook with (GIT-014).
    #[sea_orm(column_name = "manualWebhookSecretBitbucket")]
    pub manual_webhook_secret_bitbucket: Option<String>,
    /// The password a service hook of Azure DevOps sends.
    #[sea_orm(column_name = "manualWebhookSecretAzure")]
    pub manual_webhook_secret_azure: Option<String>,
    /// The secret a Soft Serve server signs a push webhook with (GIT-021).
    #[sea_orm(column_name = "manualWebhookSecretSoftServe")]
    pub manual_webhook_secret_soft_serve: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::environment::Entity",
        from = "Column::EnvironmentId",
        to = "super::environment::Column::EnvironmentId"
    )]
    Environment,
    #[sea_orm(
        belongs_to = "super::registry::Entity",
        from = "Column::RegistryId",
        to = "super::registry::Column::RegistryId"
    )]
    Registry,
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
    #[sea_orm(
        belongs_to = "super::github::Entity",
        from = "Column::GithubId",
        to = "super::github::Column::GithubId"
    )]
    Github,
    #[sea_orm(
        belongs_to = "super::gitlab::Entity",
        from = "Column::GitlabId",
        to = "super::gitlab::Column::GitlabId"
    )]
    Gitlab,
    #[sea_orm(
        belongs_to = "super::gitea::Entity",
        from = "Column::GiteaId",
        to = "super::gitea::Column::GiteaId"
    )]
    Gitea,
    #[sea_orm(
        belongs_to = "super::bitbucket::Entity",
        from = "Column::BitbucketId",
        to = "super::bitbucket::Column::BitbucketId"
    )]
    Bitbucket,
}

impl ActiveModelBehavior for ActiveModel {}
