//! Core domain type enumerations.
//!
//! This module contains all the status, type, and category enums used across
//! the Oxploy platform, modeled after Dokploy's domain types.
//!
//! Note: `BuildType` lives in its own module ([`crate::build_type`]) with
//! dispatch logic, and is re-exported here for convenience.

use serde::{Deserialize, Serialize};

// Re-export BuildType from its dedicated module.
pub use crate::build_type::BuildType;

// ---------------------------------------------------------------------------
// Application / Compose Status
// ---------------------------------------------------------------------------

/// Status of an application or compose deployment lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ApplicationStatus {
    /// The service is idle / not currently deploying.
    Idle,
    /// A deployment is in progress.
    Running,
    /// The last deployment completed successfully.
    Done,
    /// The last deployment failed.
    Error,
    /// Some containers run and others do not, or a running container is
    /// unhealthy (RUN-032).
    Degraded,
    /// Nothing runs, and it was not the user who stopped it (RUN-032).
    Exited,
    /// A container is being restarted after a crash (RUN-032).
    Restarting,
    /// Paused by the user on the standalone runtime; nothing serves until it
    /// is unpaused (RUN-036).
    Paused,
}

/// Type of compose file orchestration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ComposeType {
    /// Standard `docker-compose` deployment.
    DockerCompose,
    /// Docker Swarm stack deployment.
    Stack,
}

/// Status of a compose deployment lifecycle (reuses `ApplicationStatus` conceptually).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ComposeStatus {
    /// The compose service is idle.
    Idle,
    /// A compose deployment is in progress.
    Running,
    /// The last compose deployment completed.
    Done,
    /// The last compose deployment failed.
    Error,
}

// ---------------------------------------------------------------------------
// Deployment Status
// ---------------------------------------------------------------------------

/// Status of an individual deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DeploymentStatus {
    /// The deployment is currently running.
    Running,
    /// The deployment completed successfully.
    Done,
    /// The deployment failed.
    Error,
    /// The deployment was cancelled.
    Cancelled,
}

// ---------------------------------------------------------------------------
// Server Status & Type
// ---------------------------------------------------------------------------

/// Whether a remote server is reachable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ServerStatus {
    /// The server is reachable and healthy.
    Active,
    /// The server is unreachable or disabled.
    Inactive,
}

/// The role of a remote server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ServerType {
    /// A deploy target server.
    Deploy,
    /// A dedicated build server.
    Build,
}

/// Container runtime target for a server (D-07).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeTarget {
    /// Docker Swarm services (default).
    #[default]
    Swarm,
    /// Plain standalone Docker containers (no Swarm).
    Standalone,
}

impl RuntimeTarget {
    /// Canonical lowercase string representation stored in the database.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Swarm => "swarm",
            Self::Standalone => "standalone",
        }
    }

    /// Parse a runtime target string, returning `None` for unknown values.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "swarm" => Some(Self::Swarm),
            "standalone" => Some(Self::Standalone),
            _ => None,
        }
    }
}

impl std::fmt::Display for RuntimeTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for RuntimeTarget {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| {
            format!("invalid runtime_target '{s}': expected 'swarm' or 'standalone'")
        })
    }
}

// ---------------------------------------------------------------------------
// Source Types (Application)
// ---------------------------------------------------------------------------

/// Where the application source code comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SourceType {
    /// Pre-built Docker image.
    Docker,
    /// Generic Git repository.
    Git,
    /// GitHub repository.
    Github,
    /// GitLab repository.
    Gitlab,
    /// Bitbucket repository.
    Bitbucket,
    /// Azure DevOps repository.
    Azure,
    /// Gitea repository.
    Gitea,
    /// Drop-based deployment (file upload).
    Drop,
    /// Inline Dockerfile content (no Git repository).
    Dockerfile,
}

/// Where the compose file source comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ComposeSourceType {
    /// Generic Git repository.
    Git,
    /// GitHub repository.
    Github,
    /// GitLab repository.
    Gitlab,
    /// Bitbucket repository.
    Bitbucket,
    /// Azure DevOps repository.
    Azure,
    /// Gitea repository.
    Gitea,
    /// Raw compose file content.
    Raw,
}

// ---------------------------------------------------------------------------
// Trigger Types
// ---------------------------------------------------------------------------

/// What event triggers a deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TriggerType {
    /// Deploy on push to the configured branch.
    Push,
    /// Deploy on tag creation.
    Tag,
}

// ---------------------------------------------------------------------------
// Certificate Types
// ---------------------------------------------------------------------------

/// How a TLS certificate is obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CertificateType {
    /// Let's Encrypt automatic certificate.
    Letsencrypt,
    /// No TLS (plain HTTP).
    None,
    /// Custom user-provided certificate.
    Custom,
}

// ---------------------------------------------------------------------------
// Domain Types
// ---------------------------------------------------------------------------

/// What kind of entity a domain is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DomainType {
    /// Domain belongs to a compose service.
    Compose,
    /// Domain belongs to an application.
    Application,
    /// Domain belongs to a preview deployment.
    Preview,
}

// ---------------------------------------------------------------------------
// Mount Types
// ---------------------------------------------------------------------------

/// How a volume / mount is attached to a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MountType {
    /// Bind mount from the host filesystem.
    Bind,
    /// Docker named volume.
    Volume,
    /// In-memory file mount (config file injected into container).
    File,
}

// ---------------------------------------------------------------------------
// Service Types (used for mounts)
// ---------------------------------------------------------------------------

/// The kind of service a mount belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ServiceType {
    /// An application service.
    Application,
    /// A PostgreSQL database service.
    Postgres,
    /// A MySQL database service.
    Mysql,
    /// A MariaDB database service.
    Mariadb,
    /// A MongoDB database service.
    Mongo,
    /// A Redis cache service.
    Redis,
    /// A compose service.
    Compose,
    /// A LibSQL database service.
    Libsql,
}

// ---------------------------------------------------------------------------
// Port Configuration
// ---------------------------------------------------------------------------

/// Network protocol for a published port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProtocolType {
    /// TCP protocol.
    Tcp,
    /// UDP protocol.
    Udp,
}

/// How a port is published in Swarm mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PublishModeType {
    /// Ingress routing mesh.
    Ingress,
    /// Direct host port mapping.
    Host,
}

// ---------------------------------------------------------------------------
// Schedule Types
// ---------------------------------------------------------------------------

/// Shell used to execute scheduled commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ShellType {
    /// Bourne Again Shell.
    Bash,
    /// POSIX shell.
    Sh,
}

/// What kind of service a schedule targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ScheduleType {
    /// Application schedule.
    Application,
    /// Compose schedule.
    Compose,
    /// Remote server schedule.
    Server,
    /// Local-server (control plane) schedule.
    LocalServer,
}

// ---------------------------------------------------------------------------
// Git Provider Types
// ---------------------------------------------------------------------------

/// Supported Git hosting providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GitProviderType {
    /// GitHub.
    Github,
    /// GitLab.
    Gitlab,
    /// Bitbucket.
    Bitbucket,
    /// Azure DevOps.
    Azure,
    /// Gitea.
    Gitea,
}

// ---------------------------------------------------------------------------
// Member / Organization Roles
// ---------------------------------------------------------------------------

/// Role of an organization member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MemberRole {
    /// Full owner of the organization.
    Owner,
    /// Administrator with most permissions.
    Admin,
    /// Regular member with limited permissions.
    Member,
}

// ---------------------------------------------------------------------------
// Audit Log Types
// ---------------------------------------------------------------------------

/// Actions that can be recorded in the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AuditAction {
    /// A resource was created.
    Create,
    /// A resource was updated.
    Update,
    /// A resource was deleted.
    Delete,
    /// A deployment was triggered.
    Deploy,
    /// A deployment was cancelled.
    Cancel,
    /// A previous deployment was re-deployed.
    Redeploy,
    /// A user logged in.
    Login,
    /// A user logged out.
    Logout,
    /// A backup was restored.
    Restore,
    /// A schedule was run.
    Run,
    /// A service was started.
    Start,
    /// A service was stopped.
    Stop,
    /// A service was reloaded.
    Reload,
    /// A service was rebuilt.
    Rebuild,
    /// A resource was moved.
    Move,
}

/// Resource types that can appear in audit logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AuditResourceType {
    /// A project.
    Project,
    /// A service.
    Service,
    /// An environment.
    Environment,
    /// A deployment.
    Deployment,
    /// A user.
    User,
    /// A custom role.
    CustomRole,
    /// A domain.
    Domain,
    /// A certificate.
    Certificate,
    /// A container registry.
    Registry,
    /// A remote server.
    Server,
    /// An SSH key.
    SshKey,
    /// A Git provider.
    GitProvider,
    /// A backup destination.
    Destination,
    /// A notification.
    Notification,
    /// Platform settings.
    Settings,
    /// A session.
    Session,
    /// A published port.
    Port,
    /// A redirect rule.
    Redirect,
    /// A security (basic auth) entry.
    Security,
    /// A cron schedule.
    Schedule,
    /// A backup.
    Backup,
    /// A volume backup.
    VolumeBackup,
    /// A Docker resource.
    Docker,
    /// A Swarm resource.
    Swarm,
    /// A preview deployment.
    PreviewDeployment,
    /// An organization.
    Organization,
    /// A cluster.
    Cluster,
    /// A volume mount.
    Mount,
    /// An application.
    Application,
    /// A compose service.
    Compose,
}

// ---------------------------------------------------------------------------
// Webhook Event Types
// ---------------------------------------------------------------------------

/// Types of webhook events from Git providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WebhookEventType {
    /// A push to a branch.
    Push,
    /// A tag creation.
    Tag,
    /// A pull request event.
    PullRequest,
}

// ---------------------------------------------------------------------------
// Notification Types
// ---------------------------------------------------------------------------

/// Notification delivery channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NotificationType {
    /// Slack webhook notification.
    Slack,
    /// Telegram notification.
    Telegram,
    /// Discord webhook notification.
    Discord,
    /// Email notification.
    Email,
    /// Resend email notification.
    Resend,
    /// Gotify notification.
    Gotify,
    /// Ntfy notification.
    Ntfy,
    /// Mattermost notification.
    Mattermost,
    /// Pushover notification.
    Pushover,
    /// Custom webhook notification.
    Custom,
    /// Lark (Feishu) notification.
    Lark,
    /// Microsoft Teams notification.
    Teams,
}

/// Deployment state transitions that trigger notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NotificationEvent {
    /// Deployment started.
    DeploymentStarted,
    /// Deployment completed successfully.
    DeploymentCompleted,
    /// Deployment failed.
    DeploymentFailed,
}

// ---------------------------------------------------------------------------
// Backup Types
// ---------------------------------------------------------------------------

/// Status of a backup operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BackupStatus {
    /// Backup is in progress.
    Running,
    /// Backup completed successfully.
    Completed,
    /// Backup failed.
    Failed,
    /// Backup was cancelled.
    Cancelled,
}

// ---------------------------------------------------------------------------
// Database Service Types
// ---------------------------------------------------------------------------

/// Supported managed database types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DatabaseType {
    /// PostgreSQL database.
    Postgres,
    /// MariaDB database.
    Mariadb,
    /// MySQL database.
    Mysql,
    /// MongoDB database.
    Mongo,
    /// Built-in web server.
    #[serde(rename = "web-server")]
    WebServer,
    /// LibSQL database.
    Libsql,
}

/// Backup target type — whether backing up a database or a compose stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BackupType {
    /// Backup a database service.
    Database,
    /// Backup a compose stack.
    Compose,
}

/// File patch operation type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PatchType {
    /// Create a new file.
    Create,
    /// Update an existing file.
    Update,
    /// Delete a file.
    Delete,
}

/// Container registry hosting type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum RegistryType {
    /// Self-hosted registry (e.g. self-hosted Docker registry).
    #[serde(rename = "selfHosted")]
    SelfHosted,
    /// Cloud-hosted registry (e.g. Docker Hub, GHCR).
    Cloud,
}

/// LibSQL/sqld node role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SqldNode {
    /// Primary writer node.
    Primary,
    /// Read replica node.
    Replica,
}

// ---------------------------------------------------------------------------
// Deploy Pipeline
// ---------------------------------------------------------------------------

/// Phase of a deployment pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DeployPhase {
    /// Queued and waiting for a worker slot.
    Queued,
    /// Cloning the git repository.
    Cloning,
    /// Building the container image.
    Building,
    /// Pushing the image to the registry.
    Pushing,
    /// Deploying as a Docker/Swarm service.
    Deploying,
    /// Setting up Traefik routing.
    Routing,
    /// Deployment completed successfully.
    Done,
    /// Deployment failed.
    Failed,
}

/// Log severity level for deploy log entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LogLevel {
    /// Informational progress message.
    Info,
    /// Warning message (non-fatal issue).
    Warn,
    /// Error message (fatal issue).
    Error,
}

/// A structured log entry emitted during a deployment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeployLogEntry {
    /// Timestamp (ISO 8601).
    pub timestamp: String,
    /// Current deploy phase.
    pub phase: DeployPhase,
    /// Log severity.
    pub level: LogLevel,
    /// Human-readable message.
    pub message: String,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Roundtrip helper: serialize then deserialize, assert equality.
    fn roundtrip<T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(
        val: &T,
    ) {
        let json = serde_json::to_string(val).unwrap();
        let back: T = serde_json::from_str(&json).unwrap();
        assert_eq!(val, &back, "serde roundtrip failed for {json}");
    }

    #[test]
    fn application_status_roundtrip() {
        roundtrip(&ApplicationStatus::Idle);
        roundtrip(&ApplicationStatus::Running);
        roundtrip(&ApplicationStatus::Done);
        roundtrip(&ApplicationStatus::Error);
    }

    #[test]
    fn deployment_status_roundtrip() {
        roundtrip(&DeploymentStatus::Running);
        roundtrip(&DeploymentStatus::Done);
        roundtrip(&DeploymentStatus::Error);
        roundtrip(&DeploymentStatus::Cancelled);
    }

    #[test]
    fn server_type_roundtrip() {
        roundtrip(&ServerType::Deploy);
        roundtrip(&ServerType::Build);
    }

    #[test]
    fn source_type_roundtrip() {
        roundtrip(&SourceType::Github);
        roundtrip(&SourceType::Gitlab);
        roundtrip(&SourceType::Bitbucket);
        roundtrip(&SourceType::Gitea);
        roundtrip(&SourceType::Docker);
        roundtrip(&SourceType::Git);
    }

    #[test]
    fn notification_type_roundtrip() {
        roundtrip(&NotificationType::Slack);
        roundtrip(&NotificationType::Discord);
        roundtrip(&NotificationType::Telegram);
        roundtrip(&NotificationType::Email);
    }

    #[test]
    fn database_type_roundtrip() {
        roundtrip(&DatabaseType::Postgres);
        roundtrip(&DatabaseType::Mysql);
        roundtrip(&DatabaseType::Mongo);
        assert_eq!(serde_json::to_string(&DatabaseType::WebServer).unwrap(), "\"web-server\"");
    }

    #[test]
    fn registry_type_roundtrip() {
        assert_eq!(serde_json::to_string(&RegistryType::SelfHosted).unwrap(), "\"selfHosted\"");
        roundtrip(&RegistryType::Cloud);
    }

    #[test]
    fn deploy_phase_roundtrip() {
        roundtrip(&DeployPhase::Cloning);
        roundtrip(&DeployPhase::Building);
        roundtrip(&DeployPhase::Deploying);
        roundtrip(&DeployPhase::Done);
        roundtrip(&DeployPhase::Failed);
    }

    #[test]
    fn deploy_log_entry_roundtrip() {
        let entry = DeployLogEntry {
            timestamp: "2026-01-01T00:00:00Z".to_string(),
            phase: DeployPhase::Building,
            level: LogLevel::Info,
            message: "Building image".to_string(),
        };
        roundtrip(&entry);
    }

    #[test]
    fn member_role_roundtrip() {
        roundtrip(&MemberRole::Owner);
        roundtrip(&MemberRole::Admin);
        roundtrip(&MemberRole::Member);
    }

    #[test]
    fn backup_status_roundtrip() {
        roundtrip(&BackupStatus::Running);
        roundtrip(&BackupStatus::Completed);
        roundtrip(&BackupStatus::Failed);
    }
}
