//! SeaORM enum definitions matching Dokploy's 24 PostgreSQL enums.

#![allow(missing_docs)]

use std::fmt;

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
    /// Some containers run and others do not, or a running one is unhealthy;
    /// written by the status poller (RUN-032).
    #[sea_orm(string_value = "degraded")]
    Degraded,
    /// Nothing runs and the user did not stop it (RUN-032).
    #[sea_orm(string_value = "exited")]
    Exited,
    /// A container is being restarted after a crash (RUN-032).
    #[sea_orm(string_value = "restarting")]
    Restarting,
    /// Paused by the user on the standalone runtime: nothing serves until it
    /// is unpaused (RUN-036).
    #[sea_orm(string_value = "paused")]
    Paused,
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
    #[sea_orm(string_value = "azure")]
    Azure,
    #[sea_orm(string_value = "gitea")]
    Gitea,
    #[sea_orm(string_value = "drop")]
    Drop,
    #[sea_orm(string_value = "dockerfile")]
    Dockerfile,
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
    #[sea_orm(string_value = "azure")]
    Azure,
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
    #[sea_orm(string_value = "clickhouse")]
    Clickhouse,
    #[sea_orm(string_value = "sqlite")]
    Sqlite,
    #[sea_orm(string_value = "postgis")]
    Postgis,
    #[sea_orm(string_value = "timescaledb")]
    Timescaledb,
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
    #[sea_orm(string_value = "azure")]
    Azure,
    #[sea_orm(string_value = "gitea")]
    Gitea,
}

/// Kind of a row in the `job` table: which payload it carries, and so which
/// worker runs it (decision D-06).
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "job_kind")]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// An application deployment: `oxploy_jobs::job::DeployJob`.
    #[sea_orm(string_value = "deploy")]
    Deploy,
    /// A compose deployment: `oxploy_jobs::job::ComposeDeployJob`.
    #[sea_orm(string_value = "compose_deploy")]
    ComposeDeploy,
    /// A database container deployment: `oxploy_jobs::job::DatabaseDeployJob`.
    #[sea_orm(string_value = "database_deploy")]
    DatabaseDeploy,
    /// A database or compose backup: `oxploy_jobs::job::BackupJob`.
    #[sea_orm(string_value = "backup")]
    Backup,
    /// A database restore: `oxploy_jobs::job::RestoreJob`.
    #[sea_orm(string_value = "restore")]
    Restore,
    /// A compose volume restore: `oxploy_jobs::job::VolumeRestoreJob`.
    #[sea_orm(string_value = "volume_restore")]
    VolumeRestore,
    /// A restore of the web server's own files: `oxploy_jobs::job::WebServerRestoreJob`.
    #[sea_orm(string_value = "web_server_restore")]
    WebServerRestore,
    /// Docker resource cleanup on a server: `oxploy_jobs::job::CleanupJob`.
    #[sea_orm(string_value = "cleanup")]
    Cleanup,
    /// A clone of a resource, or a move of one to another server:
    /// `oxploy_jobs::job::ResourceTransferJob`.
    #[sea_orm(string_value = "resource_transfer")]
    ResourceTransfer,
    /// A run of a `build` resource: `oxploy_jobs::job::BuildJob`.
    #[sea_orm(string_value = "build")]
    Build,
    /// A dump imported into a database: `oxploy_jobs::job::DatabaseImportJob`.
    #[sea_orm(string_value = "database_import")]
    DatabaseImport,
    /// A controlled upgrade of the proxy image of a server:
    /// `oxploy_jobs::proxy_ops::ProxyUpgradeJob` (PRX-011).
    #[sea_orm(string_value = "proxy_upgrade")]
    ProxyUpgrade,
    /// Every route of a server written again from the database:
    /// `oxploy_jobs::proxy_reconcile::ProxyReconcileJob` (PRX-020).
    #[sea_orm(string_value = "proxy_reconcile")]
    ProxyReconcile,
    /// Packages updated on a server: `oxploy_jobs::server_patching::ServerUpdateJob`
    /// (SRV-010).
    #[sea_orm(string_value = "server_update")]
    ServerUpdate,
    /// A server rebooted: `oxploy_jobs::server_patching::ServerRebootJob`
    /// (SRV-012).
    #[sea_orm(string_value = "server_reboot")]
    ServerReboot,
    /// A server created at a cloud provider and made one of Oxploy's:
    /// `oxploy_jobs::cloud_provision::CloudProvisionJob` (CLD-002).
    #[sea_orm(string_value = "cloud_provision")]
    CloudProvision,
    /// A server moved to another Oxploy instance:
    /// `oxploy_jobs::server_transfer::ServerTransferJob` (SRV-022).
    #[sea_orm(string_value = "server_transfer")]
    ServerTransfer,
    /// A procedure run: ordered stages of parallel actions (AUT-001, P20.S01):
    /// `oxploy_jobs::automation::ProcedureJob`.
    #[sea_orm(string_value = "automation_procedure")]
    AutomationProcedure,
    /// A scripted action run in an isolated container (AUT-003, P20.S02):
    /// `oxploy_jobs::automation::ActionJob`.
    #[sea_orm(string_value = "automation_action")]
    AutomationAction,
    /// A repo resource clone/pull and script run (AUT-009, P20.S06):
    /// `oxploy_jobs::automation::RepoJob`.
    #[sea_orm(string_value = "automation_repo")]
    AutomationRepo,
    /// A resource sync preview/apply (AUT-005..007, P20.S05):
    /// `oxploy_jobs::automation_sync::SyncJob`.
    #[sea_orm(string_value = "automation_sync")]
    AutomationSync,
}

impl JobKind {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deploy => "deploy",
            Self::ComposeDeploy => "compose_deploy",
            Self::DatabaseDeploy => "database_deploy",
            Self::Backup => "backup",
            Self::Restore => "restore",
            Self::VolumeRestore => "volume_restore",
            Self::WebServerRestore => "web_server_restore",
            Self::Cleanup => "cleanup",
            Self::ResourceTransfer => "resource_transfer",
            Self::Build => "build",
            Self::DatabaseImport => "database_import",
            Self::ProxyUpgrade => "proxy_upgrade",
            Self::ProxyReconcile => "proxy_reconcile",
            Self::ServerUpdate => "server_update",
            Self::ServerReboot => "server_reboot",
            Self::CloudProvision => "cloud_provision",
            Self::ServerTransfer => "server_transfer",
            Self::AutomationProcedure => "automation_procedure",
            Self::AutomationAction => "automation_action",
            Self::AutomationRepo => "automation_repo",
            Self::AutomationSync => "automation_sync",
        }
    }
}

/// Which older deployments of an application a new one cancels (JOB-008).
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "cancel_superseded")]
#[serde(rename_all = "snake_case")]
pub enum CancelSuperseded {
    /// A new deployment cancels nothing; older ones run in order.
    #[sea_orm(string_value = "never")]
    Never,
    /// It cancels the ones still waiting for a worker.
    #[sea_orm(string_value = "queued_only")]
    QueuedOnly,
    /// It cancels the ones waiting and asks a running one to stop.
    #[sea_orm(string_value = "queued_and_running")]
    QueuedAndRunning,
}

impl fmt::Display for CancelSuperseded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl CancelSuperseded {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::QueuedOnly => "queued_only",
            Self::QueuedAndRunning => "queued_and_running",
        }
    }
}

/// Where the `www.` variant of an application's hosts goes (PRX-015): both are
/// served, the bare host goes to `www.`, or `www.` goes to the bare host.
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "www_redirect")]
#[serde(rename_all = "snake_case")]
pub enum WwwRedirect {
    /// Both the bare host and its `www.` variant are served.
    #[sea_orm(string_value = "none")]
    None,
    /// A bare host is redirected to `www.` before it.
    #[sea_orm(string_value = "www")]
    Www,
    /// A `www.` host is redirected to the bare host.
    #[sea_orm(string_value = "non_www")]
    NonWww,
}

impl fmt::Display for WwwRedirect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl WwwRedirect {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Www => "www",
            Self::NonWww => "non_www",
        }
    }
}

/// Application container health check probe type (RUN-021).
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "health_check_type")]
#[serde(rename_all = "snake_case")]
pub enum HealthCheckType {
    /// HTTP probe against a local path/port with status code and optional body check.
    #[sea_orm(string_value = "http")]
    Http,
    /// Shell command executed inside the container (`CMD-SHELL`).
    #[sea_orm(string_value = "cmd")]
    Cmd,
}

impl HealthCheckType {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Cmd => "cmd",
        }
    }
}

impl fmt::Display for HealthCheckType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Status of a row in the `job` table (decision D-06).
///
/// The queue's transition function is the only writer of this column. It
/// refuses every move that is not in its table, so a finished job is never
/// reopened and a job that is not queued is never claimed.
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "job_status")]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Waiting for a worker. `run_after` may still be in the future.
    #[sea_orm(string_value = "queued")]
    Queued,
    /// Claimed: `locked_by` names the worker, which refreshes `heartbeat_at` while it runs.
    #[sea_orm(string_value = "running")]
    Running,
    /// Asked to stop while running. Its worker stops it and moves it to `Cancelled`.
    #[sea_orm(string_value = "cancel_requested")]
    CancelRequested,
    /// Finished without an error.
    #[sea_orm(string_value = "done")]
    Done,
    /// Finished with an error, kept in `error`.
    #[sea_orm(string_value = "failed")]
    Failed,
    /// Stopped before it finished, or cancelled before it started.
    #[sea_orm(string_value = "cancelled")]
    Cancelled,
    /// Its worker stopped heartbeating: the process died or lost the database.
    #[sea_orm(string_value = "interrupted")]
    Interrupted,
}

impl JobStatus {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::CancelRequested => "cancel_requested",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }
}

impl fmt::Display for JobStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What kind of principal started a job (JOB-017, P02.S08).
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "job_actor")]
#[serde(rename_all = "snake_case")]
pub enum JobActor {
    /// A user with a session.
    #[sea_orm(string_value = "user")]
    User,
    /// A user through an API key; `actor_id` is still the user.
    #[sea_orm(string_value = "api_key")]
    ApiKey,
    /// The public deploy-by-token route of an application; `actor_id` is the application.
    #[sea_orm(string_value = "deploy_token")]
    DeployToken,
    /// A Git provider webhook; `actor_id` is the provider.
    #[sea_orm(string_value = "webhook")]
    Webhook,
    /// A cron schedule; `actor_id` is the schedule.
    #[sea_orm(string_value = "schedule")]
    Schedule,
    /// The server itself: boot, a cron of its own, or a path that names no one.
    #[sea_orm(string_value = "system")]
    System,
}

impl JobActor {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::ApiKey => "api_key",
            Self::DeployToken => "deploy_token",
            Self::Webhook => "webhook",
            Self::Schedule => "schedule",
            Self::System => "system",
        }
    }
}

impl fmt::Display for JobActor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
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
    /// A database whose row is in `engine_database`: KeyDB, Dragonfly, ClickHouse, SQLite,
    /// Valkey, PostGIS, TimescaleDB and RustFS, told apart by its row, which names its engine
    /// (P07.S08, P07.S11).
    #[sea_orm(string_value = "engine_database")]
    EngineDatabase,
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

/// What a builder is (BLD-022, P05.S14).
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "builder_type")]
#[serde(rename_all = "snake_case")]
pub enum BuilderTypeEnum {
    /// A server Oxploy reaches over SSH.
    #[sea_orm(string_value = "server")]
    Server,
    /// An EC2 instance that exists for one run of a build.
    #[sea_orm(string_value = "aws")]
    Aws,
}

/// What became of a cloud instance a builder started (BLD-022, P05.S14).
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "cloud_instance_status")]
#[serde(rename_all = "snake_case")]
pub enum CloudInstanceStatus {
    /// Asked for, and the provider has not answered yet.
    #[sea_orm(string_value = "starting")]
    Starting,
    /// Started, and the run that asked for it has not ended.
    #[sea_orm(string_value = "up")]
    Up,
    /// The run ended, and the provider has not confirmed the termination.
    #[sea_orm(string_value = "terminating")]
    Terminating,
    /// Terminated, or gone before it was asked to.
    #[sea_orm(string_value = "terminated")]
    Terminated,
}

impl BuilderTypeEnum {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Aws => "aws",
        }
    }
}

impl fmt::Display for BuilderTypeEnum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl CloudInstanceStatus {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Up => "up",
            Self::Terminating => "terminating",
            Self::Terminated => "terminated",
        }
    }
}

impl fmt::Display for CloudInstanceStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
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
    #[sea_orm(string_value = "local-server")]
    LocalServer,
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

/// How Oxploy took a webhook delivery (GIT-019).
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "webhook_delivery_status")]
#[serde(rename_all = "snake_case")]
pub enum WebhookDeliveryStatus {
    /// Carried out: Oxploy answered with a success.
    #[sea_orm(string_value = "success")]
    Success,
    /// Not trusted: no configured secret signed it, or none is configured to check it.
    #[sea_orm(string_value = "rejected")]
    Rejected,
    /// Could not be read: no event header, or a body that is not what the host sends.
    #[sea_orm(string_value = "invalid")]
    Invalid,
    /// An error on the side of Oxploy while it was carried out.
    #[sea_orm(string_value = "failed")]
    Failed,
}

impl WebhookDeliveryStatus {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Rejected => "rejected",
            Self::Invalid => "invalid",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for WebhookDeliveryStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a webhook delivery did (GIT-019). Nothing at all for one that was
/// not carried out.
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "webhook_delivery_outcome")]
#[serde(rename_all = "snake_case")]
pub enum WebhookDeliveryOutcome {
    /// Deploys or previews were queued for it.
    #[sea_orm(string_value = "triggered")]
    Triggered,
    /// Its commit message asks to skip, or no changed file is in the watch paths.
    #[sea_orm(string_value = "skipped")]
    Skipped,
    /// Nothing is deployed from it: another event, or no application for what it names.
    #[sea_orm(string_value = "ignored")]
    Ignored,
    /// The previews of a pull request it closed were taken down.
    #[sea_orm(string_value = "closed")]
    Closed,
    /// A ping, which was answered and nothing more.
    #[sea_orm(string_value = "pong")]
    Pong,
    /// It was not carried out.
    #[sea_orm(string_value = "none")]
    None,
}

impl WebhookDeliveryOutcome {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Triggered => "triggered",
            Self::Skipped => "skipped",
            Self::Ignored => "ignored",
            Self::Closed => "closed",
            Self::Pong => "pong",
            Self::None => "none",
        }
    }
}

impl fmt::Display for WebhookDeliveryOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where the run of the command of a schedule is (OBS-022): running, ended
/// without an error, or failed.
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
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "schedule_execution_status")]
#[serde(rename_all = "snake_case")]
pub enum ScheduleExecutionStatus {
    /// The command is running. A run the panel was killed during is left here.
    #[sea_orm(string_value = "running")]
    Running,
    /// The command ended with the exit code 0.
    #[sea_orm(string_value = "success")]
    Success,
    /// The command ended with another exit code, could not run, or has nothing to run.
    #[sea_orm(string_value = "failed")]
    Failed,
}

impl ScheduleExecutionStatus {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Success => "success",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for ScheduleExecutionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
