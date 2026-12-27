//! Maps to: dokploy/packages/server/src/db/schema/compose.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::{ApplicationStatus, ComposeType, SourceTypeCompose, TriggerType};

/// Compose service model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "compose")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "composeId")]
    pub compose_id: String,
    pub name: String,
    #[sea_orm(unique)]
    pub app_name: String,
    pub description: Option<String>,
    pub env: Option<String>,
    pub magic_values: Option<Json>,
    pub compose_file: String,
    pub refresh_token: Option<String>,
    pub source_type: SourceTypeCompose,
    pub compose_type: ComposeType,
    pub repository: Option<String>,
    pub owner: Option<String>,
    pub branch: Option<String>,
    pub auto_deploy: Option<bool>,
    pub gitlab_project_id: Option<i32>,
    pub gitlab_repository: Option<String>,
    pub gitlab_owner: Option<String>,
    pub gitlab_branch: Option<String>,
    pub gitlab_path_namespace: Option<String>,
    pub bitbucket_repository: Option<String>,
    pub bitbucket_repository_slug: Option<String>,
    pub bitbucket_owner: Option<String>,
    pub bitbucket_branch: Option<String>,
    pub azure_project: Option<String>,
    pub azure_repository: Option<String>,
    pub azure_branch: Option<String>,
    pub gitea_repository: Option<String>,
    pub gitea_owner: Option<String>,
    pub gitea_branch: Option<String>,
    pub custom_git_url: Option<String>,
    pub custom_git_branch: Option<String>,
    pub custom_git_ssh_key_id: Option<String>,
    pub command: String,
    pub enable_submodules: bool,
    pub compose_path: String,
    pub suffix: String,
    pub randomize: bool,
    pub isolated_deployment: bool,
    pub isolated_deployments_volume: bool,
    pub trigger_type: Option<TriggerType>,
    pub compose_status: ApplicationStatus,
    #[sea_orm(column_name = "environmentId")]
    pub environment_id: String,
    pub created_at: String,
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: String,
    pub watch_paths: Option<Vec<String>>,
    #[sea_orm(column_name = "githubId")]
    pub github_id: Option<String>,
    #[sea_orm(column_name = "gitlabId")]
    pub gitlab_id: Option<String>,
    #[sea_orm(column_name = "bitbucketId")]
    pub bitbucket_id: Option<String>,
    #[sea_orm(column_name = "azureDevopsId")]
    pub azure_devops_id: Option<String>,
    #[sea_orm(column_name = "giteaId")]
    pub gitea_id: Option<String>,
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    /// Target managed Docker network for this compose stack (RUN-024).
    #[sea_orm(column_name = "networkId")]
    pub network_id: Option<String>,
    /// Per-service network attach config (upstream `serviceNetworks`:
    /// `[{ serviceName, networkIds, detachDefaultNetwork }]`).
    #[sea_orm(column_name = "serviceNetworks")]
    pub service_networks: Option<Json>,
    /// Icon shown in the UI (upstream 0176).
    pub icon: Option<String>,
    /// Generate a `.env` file on deploy (upstream 0180).
    #[sea_orm(column_name = "createEnvFile")]
    pub create_env_file: bool,
    /// Compose command of its own that builds the images before the stack
    /// starts (CMP-012; Coolify `docker_compose_custom_build_command`). Empty
    /// means the start command builds.
    #[sea_orm(column_name = "buildCommand")]
    pub build_command: String,
    /// Deploy the compose file exactly as it was given: no domain labels, no
    /// networks, no suffix, and the proxy is the user's job (CMP-013).
    #[sea_orm(column_name = "rawMode")]
    pub raw_mode: bool,
    /// The compose files that are applied after the compose file, in order
    /// (CMP-017): each one overrides the one before it, as `docker compose -f
    /// a -f b` does. A path is relative to the compose code directory. `None`
    /// and `[]` both mean that there is none.
    #[sea_orm(column_name = "composeFiles")]
    pub compose_files: Option<Json>,
    /// Start nothing on a deploy where no service changed since the last one
    /// (CMP-018), and only the services that did.
    #[sea_orm(column_name = "onlyIfChanged")]
    pub only_if_changed: bool,
    /// The hash of every service the last deploy started, and of what lies
    /// outside `services` (CMP-018). `None` until a deploy with
    /// `only_if_changed` succeeded, and after the stack was stopped: the next
    /// deploy is then a full one.
    #[sea_orm(column_name = "serviceHashes")]
    pub service_hashes: Option<Json>,
}

impl Model {
    /// The compose files applied after the compose file, in order (CMP-017).
    /// Anything that is not a list of strings reads as no file.
    #[must_use]
    pub fn extra_compose_files(&self) -> Vec<String> {
        match &self.compose_files {
            Some(serde_json::Value::Array(items)) => {
                items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect()
            }
            _ => Vec::new(),
        }
    }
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
        belongs_to = "super::bitbucket::Entity",
        from = "Column::BitbucketId",
        to = "super::bitbucket::Column::BitbucketId"
    )]
    Bitbucket,
    #[sea_orm(
        belongs_to = "super::gitea::Entity",
        from = "Column::GiteaId",
        to = "super::gitea::Column::GiteaId"
    )]
    Gitea,
}

impl ActiveModelBehavior for ActiveModel {}
