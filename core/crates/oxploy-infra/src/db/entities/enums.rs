//! SeaORM enum definitions matching Dokploy's 24 PostgreSQL enums.

#![allow(missing_docs, clippy::derive_partial_eq_without_eq, clippy::doc_markdown)]

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

/// Application status enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "application_status")]
pub enum ApplicationStatus {
    #[sea_orm(string_value = "idle")]
    Idle,
    #[sea_orm(string_value = "running")]
    Running,
    #[sea_orm(string_value = "done")]
    Done,
    #[sea_orm(string_value = "error")]
    Error,
}

/// Certificate type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "certificate_type")]
pub enum CertificateType {
    #[sea_orm(string_value = "letsencrypt")]
    Letsencrypt,
    #[sea_orm(string_value = "none")]
    None,
    #[sea_orm(string_value = "custom")]
    Custom,
}

/// Trigger type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "trigger_type")]
pub enum TriggerType {
    #[sea_orm(string_value = "push")]
    Push,
    #[sea_orm(string_value = "tag")]
    Tag,
}

/// SQLd node type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "sqld_node")]
pub enum SqldNode {
    #[sea_orm(string_value = "primary")]
    Primary,
    #[sea_orm(string_value = "replica")]
    Replica,
}

/// Source type enum (for applications).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "source_type")]
pub enum SourceType {
    #[sea_orm(string_value = "docker")]
    Docker,
    #[sea_orm(string_value = "git")]
    Git,
    #[sea_orm(string_value = "github")]
    Github,
    #[sea_orm(string_value = "gitlab")]
    Gitlab,
    #[sea_orm(string_value = "bitbucket")]
    Bitbucket,
    #[sea_orm(string_value = "gitea")]
    Gitea,
    #[sea_orm(string_value = "drop")]
    Drop,
}

/// Build type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "build_type")]
pub enum BuildType {
    #[sea_orm(string_value = "dockerfile")]
    Dockerfile,
    #[sea_orm(string_value = "heroku_buildpacks")]
    HerokuBuildpacks,
    #[sea_orm(string_value = "paketo_buildpacks")]
    PaketoBuildpacks,
    #[sea_orm(string_value = "nixpacks")]
    Nixpacks,
    #[sea_orm(string_value = "static")]
    Static,
    #[sea_orm(string_value = "railpack")]
    Railpack,
}

impl From<BuildType> for oxploy_domain::types::BuildType {
    fn from(bt: BuildType) -> Self {
        match bt {
            BuildType::Dockerfile => Self::Dockerfile,
            BuildType::HerokuBuildpacks => Self::HerokuBuildpacks,
            BuildType::PaketoBuildpacks => Self::PaketoBuildpacks,
            BuildType::Nixpacks => Self::Nixpacks,
            BuildType::Static => Self::Static,
            BuildType::Railpack => Self::Railpack,
        }
    }
}

/// Source type enum (for compose).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "source_type_compose")]
pub enum SourceTypeCompose {
    #[sea_orm(string_value = "git")]
    Git,
    #[sea_orm(string_value = "github")]
    Github,
    #[sea_orm(string_value = "gitlab")]
    Gitlab,
    #[sea_orm(string_value = "bitbucket")]
    Bitbucket,
    #[sea_orm(string_value = "gitea")]
    Gitea,
    #[sea_orm(string_value = "raw")]
    Raw,
}

/// Compose type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "compose_type")]
pub enum ComposeType {
    #[sea_orm(string_value = "docker-compose")]
    DockerCompose,
    #[sea_orm(string_value = "stack")]
    Stack,
}

/// Deployment status enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "deployment_status")]
pub enum DeploymentStatus {
    #[sea_orm(string_value = "running")]
    Running,
    #[sea_orm(string_value = "done")]
    Done,
    #[sea_orm(string_value = "error")]
    Error,
    #[sea_orm(string_value = "cancelled")]
    Cancelled,
}

/// Domain type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "domain_type")]
pub enum DomainType {
    #[sea_orm(string_value = "compose")]
    Compose,
    #[sea_orm(string_value = "application")]
    Application,
    #[sea_orm(string_value = "preview")]
    Preview,
}

/// Database type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "database_type")]
pub enum DatabaseType {
    #[sea_orm(string_value = "postgres")]
    Postgres,
    #[sea_orm(string_value = "mariadb")]
    Mariadb,
    #[sea_orm(string_value = "mysql")]
    Mysql,
    #[sea_orm(string_value = "mongo")]
    Mongo,
    #[sea_orm(string_value = "web-server")]
    WebServer,
    #[sea_orm(string_value = "libsql")]
    Libsql,
}

/// Backup type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "backup_type")]
pub enum BackupType {
    #[sea_orm(string_value = "database")]
    Database,
    #[sea_orm(string_value = "compose")]
    Compose,
}

/// Git provider type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "git_provider_type")]
pub enum GitProviderType {
    #[sea_orm(string_value = "github")]
    Github,
    #[sea_orm(string_value = "gitlab")]
    Gitlab,
    #[sea_orm(string_value = "bitbucket")]
    Bitbucket,
    #[sea_orm(string_value = "gitea")]
    Gitea,
}

/// Service type enum (for mounts, backups, etc.).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "service_type")]
pub enum ServiceType {
    #[sea_orm(string_value = "application")]
    Application,
    #[sea_orm(string_value = "postgres")]
    Postgres,
    #[sea_orm(string_value = "mysql")]
    Mysql,
    #[sea_orm(string_value = "mariadb")]
    Mariadb,
    #[sea_orm(string_value = "mongo")]
    Mongo,
    #[sea_orm(string_value = "redis")]
    Redis,
    #[sea_orm(string_value = "compose")]
    Compose,
    #[sea_orm(string_value = "libsql")]
    Libsql,
}

/// Mount type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "mount_type")]
pub enum MountType {
    #[sea_orm(string_value = "bind")]
    Bind,
    #[sea_orm(string_value = "volume")]
    Volume,
    #[sea_orm(string_value = "file")]
    File,
}

/// Protocol type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "protocol_type")]
pub enum ProtocolType {
    #[sea_orm(string_value = "tcp")]
    Tcp,
    #[sea_orm(string_value = "udp")]
    Udp,
}

/// Publish mode type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "publish_mode_type")]
pub enum PublishModeType {
    #[sea_orm(string_value = "ingress")]
    Ingress,
    #[sea_orm(string_value = "host")]
    Host,
}

/// Notification type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "notification_type")]
pub enum NotificationType {
    #[sea_orm(string_value = "slack")]
    Slack,
    #[sea_orm(string_value = "telegram")]
    Telegram,
    #[sea_orm(string_value = "discord")]
    Discord,
    #[sea_orm(string_value = "email")]
    Email,
    #[sea_orm(string_value = "resend")]
    Resend,
    #[sea_orm(string_value = "gotify")]
    Gotify,
    #[sea_orm(string_value = "ntfy")]
    Ntfy,
    #[sea_orm(string_value = "mattermost")]
    Mattermost,
    #[sea_orm(string_value = "pushover")]
    Pushover,
    #[sea_orm(string_value = "custom")]
    Custom,
    #[sea_orm(string_value = "lark")]
    Lark,
    #[sea_orm(string_value = "teams")]
    Teams,
}

/// Patch type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "patch_type")]
pub enum PatchType {
    #[sea_orm(string_value = "create")]
    Create,
    #[sea_orm(string_value = "update")]
    Update,
    #[sea_orm(string_value = "delete")]
    Delete,
}

/// Server status enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "server_status")]
pub enum ServerStatus {
    #[sea_orm(string_value = "active")]
    Active,
    #[sea_orm(string_value = "inactive")]
    Inactive,
}

/// Server type enum (deploy vs build).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "server_type")]
pub enum ServerTypeEnum {
    #[sea_orm(string_value = "deploy")]
    Deploy,
    #[sea_orm(string_value = "build")]
    Build,
}

/// Schedule type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "schedule_type")]
pub enum ScheduleType {
    #[sea_orm(string_value = "application")]
    Application,
    #[sea_orm(string_value = "compose")]
    Compose,
    #[sea_orm(string_value = "server")]
    Server,
    #[sea_orm(string_value = "dokploy-server")]
    DokployServer,
}

/// Shell type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "shell_type")]
pub enum ShellType {
    #[sea_orm(string_value = "bash")]
    Bash,
    #[sea_orm(string_value = "sh")]
    Sh,
}

/// Registry type enum.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "registry_type")]
pub enum RegistryType {
    #[sea_orm(string_value = "selfHosted")]
    SelfHosted,
    #[sea_orm(string_value = "cloud")]
    Cloud,
}

/// Network driver enum (Docker network driver).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "network_driver")]
pub enum NetworkDriver {
    #[sea_orm(string_value = "bridge")]
    Bridge,
    #[sea_orm(string_value = "overlay")]
    Overlay,
}

/// DNS provider type enum (automated certificate issuance).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "dns_provider_type")]
pub enum DnsProviderType {
    #[sea_orm(string_value = "cloudflare")]
    Cloudflare,
    #[sea_orm(string_value = "route53")]
    Route53,
    #[sea_orm(string_value = "porkbun")]
    Porkbun,
    #[sea_orm(string_value = "infomaniak")]
    Infomaniak,
}

/// Vault provider type enum (secrets-manager integrations).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    DeriveActiveEnum,
    sea_orm::EnumIter,
)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "vault_provider_type")]
pub enum VaultProviderType {
    #[sea_orm(string_value = "hashicorp")]
    Hashicorp,
    #[sea_orm(string_value = "infisical")]
    Infisical,
    #[sea_orm(string_value = "aws")]
    Aws,
    #[sea_orm(string_value = "doppler")]
    Doppler,
    #[sea_orm(string_value = "azure")]
    Azure,
    #[sea_orm(string_value = "scaleway")]
    Scaleway,
    #[sea_orm(string_value = "phase")]
    Phase,
}
