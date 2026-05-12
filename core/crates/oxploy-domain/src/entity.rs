//! Domain entity structs — pure data aggregates composing IDs, types, and config.
//!
//! These types represent the core business entities of the platform.
//! They contain no I/O and no framework dependencies — only data and
//! validation logic.

#![allow(missing_docs)]

use serde::{Deserialize, Serialize};

use crate::id::{
    ApplicationId, ProjectId, EnvironmentId, ServerId, RegistryId, GithubId, GitlabId, GiteaId,
    BitbucketId, ComposeId, DeploymentId, PreviewDeploymentId, SshKeyId, OrganizationId, DomainId,
    CertificateId, DatabaseId, RedisId, NotificationId, BackupId, DestinationId, ScheduleId,
    GitProviderId, UserId, AuditLogId, RollbackId,
};
use crate::types::{
    SourceType, BuildType, ApplicationStatus, ComposeStatus, ComposeType, ComposeSourceType,
    DeploymentStatus, ServerStatus, ServerType, DomainType, CertificateType, RegistryType,
    DatabaseType, NotificationType, BackupStatus, BackupType, ServiceType, ScheduleType, ShellType,
    GitProviderType, AuditAction, AuditResourceType,
};

// ---------------------------------------------------------------------------
// Application
// ---------------------------------------------------------------------------

/// A deployable application service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Application {
    pub id: ApplicationId,
    pub name: String,
    pub app_name: String,
    pub description: Option<String>,
    pub project_id: ProjectId,
    pub environment_id: EnvironmentId,
    pub server_id: Option<ServerId>,
    pub build_server_id: Option<ServerId>,

    // Source
    pub source_type: SourceType,
    pub repository: Option<String>,
    pub owner: Option<String>,
    pub branch: Option<String>,
    pub docker_image: Option<String>,

    // Build
    pub build_type: BuildType,
    pub build_path: Option<String>,
    pub dockerfile: Option<String>,
    pub docker_build_stage: Option<String>,
    pub build_args: Option<String>,
    pub build_secrets: Option<String>,
    pub command: Option<String>,
    pub args: Option<String>,

    // Runtime
    pub replicas: i32,
    pub status: ApplicationStatus,
    pub internal_port: Option<i32>,

    // Registry
    pub registry_id: Option<RegistryId>,
    pub registry_url: Option<String>,

    // Git provider links
    pub github_id: Option<GithubId>,
    pub gitlab_id: Option<GitlabId>,
    pub gitea_id: Option<GiteaId>,
    pub bitbucket_id: Option<BitbucketId>,

    // Preview
    pub is_preview_deployments_active: Option<bool>,
    pub rollback_active: Option<bool>,

    // Submodules / cache
    pub enable_submodules: Option<bool>,
    pub clean_cache: Option<bool>,

    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Compose
// ---------------------------------------------------------------------------

/// A Docker Compose-based service deployment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposeProject {
    pub id: ComposeId,
    pub name: String,
    pub description: Option<String>,
    pub project_id: ProjectId,
    pub environment_id: EnvironmentId,
    pub server_id: Option<ServerId>,
    pub status: ComposeStatus,
    pub compose_type: ComposeType,
    pub source_type: ComposeSourceType,
    pub repository: Option<String>,
    pub owner: Option<String>,
    pub branch: Option<String>,
    pub compose_content: Option<String>,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Deployment
// ---------------------------------------------------------------------------

/// A single deployment execution record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    pub id: DeploymentId,
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: DeploymentStatus,
    pub log_path: String,
    pub application_id: Option<ApplicationId>,
    pub compose_id: Option<ComposeId>,
    pub server_id: Option<ServerId>,
    pub is_preview: bool,
    pub preview_deployment_id: Option<PreviewDeploymentId>,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// A remote server for deploying services.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Server {
    pub id: ServerId,
    pub name: String,
    pub description: Option<String>,
    pub ip_address: String,
    pub port: u16,
    pub username: String,
    pub ssh_key_id: Option<SshKeyId>,
    pub status: ServerStatus,
    pub server_type: ServerType,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Project / Environment
// ---------------------------------------------------------------------------

/// A project containing environments and services.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub description: Option<String>,
    pub organization_id: OrganizationId,
    pub created_at: String,
    pub updated_at: String,
}

/// An environment within a project (e.g., production, staging).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Environment {
    pub id: EnvironmentId,
    pub name: String,
    pub description: Option<String>,
    pub project_id: ProjectId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Domain
// ---------------------------------------------------------------------------

/// A domain routing configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Domain {
    pub id: DomainId,
    pub host: String,
    pub https: bool,
    pub port: Option<i32>,
    pub path: Option<String>,
    pub service_name: Option<String>,
    pub domain_type: DomainType,
    pub certificate_type: CertificateType,
    pub custom_cert_resolver: Option<String>,
    pub application_id: Option<ApplicationId>,
    pub compose_id: Option<ComposeId>,
    pub preview_deployment_id: Option<PreviewDeploymentId>,
    pub strip_path: bool,
    pub internal_path: Option<String>,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Certificate
// ---------------------------------------------------------------------------

/// A TLS certificate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Certificate {
    pub id: CertificateId,
    pub name: String,
    pub certificate_type: CertificateType,
    pub custom_cert_resolver: Option<String>,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

/// A container image registry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Registry {
    pub id: RegistryId,
    pub name: String,
    pub image_prefix: Option<String>,
    pub username: String,
    pub registry_url: String,
    pub registry_type: RegistryType,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Database / Redis services
// ---------------------------------------------------------------------------

/// A managed database service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseService {
    pub id: DatabaseId,
    pub name: String,
    pub database_type: DatabaseType,
    pub image: Option<String>,
    pub internal_port: Option<i32>,
    pub environment_id: EnvironmentId,
    pub server_id: Option<ServerId>,
    pub status: ApplicationStatus,
    pub created_at: String,
}

/// A managed Redis service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedisService {
    pub id: RedisId,
    pub name: String,
    pub image: Option<String>,
    pub internal_port: Option<i32>,
    pub environment_id: EnvironmentId,
    pub server_id: Option<ServerId>,
    pub status: ApplicationStatus,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Notification
// ---------------------------------------------------------------------------

/// A notification channel configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Notification {
    pub id: NotificationId,
    pub name: String,
    pub notification_type: NotificationType,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Backup
// ---------------------------------------------------------------------------

/// A backup record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Backup {
    pub id: BackupId,
    pub status: BackupStatus,
    pub backup_type: BackupType,
    pub service_type: Option<ServiceType>,
    pub service_id: Option<String>,
    pub destination_id: Option<DestinationId>,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Schedule
// ---------------------------------------------------------------------------

/// A cron schedule for automated tasks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Schedule {
    pub id: ScheduleId,
    pub name: String,
    pub cron_expression: String,
    pub schedule_type: ScheduleType,
    pub service_id: Option<String>,
    pub shell_type: ShellType,
    pub command: Option<String>,
    pub enabled: bool,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Git Provider
// ---------------------------------------------------------------------------

/// A Git hosting provider integration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitProvider {
    pub id: GitProviderId,
    pub name: String,
    pub provider_type: GitProviderType,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// User / Organization
// ---------------------------------------------------------------------------

/// A platform user.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    pub email: String,
    pub first_name: String,
    pub last_name: String,
    pub role: String,
    pub is_admin: bool,
    pub two_factor_enabled: Option<bool>,
    pub created_at: String,
}

/// An organization (tenant).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Organization {
    pub id: OrganizationId,
    pub name: String,
    pub owner_id: UserId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// SSH Key
// ---------------------------------------------------------------------------

/// An SSH key pair for server access.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SshKey {
    pub id: SshKeyId,
    pub name: String,
    pub description: Option<String>,
    pub public_key: String,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Audit Log
// ---------------------------------------------------------------------------

/// An audit log entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditLog {
    pub id: AuditLogId,
    pub user_id: Option<UserId>,
    pub action: AuditAction,
    pub resource_type: AuditResourceType,
    pub resource_id: Option<String>,
    pub details: Option<String>,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Rollback
// ---------------------------------------------------------------------------

/// A rollback snapshot for a deployment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rollback {
    pub id: RollbackId,
    pub application_id: Option<ApplicationId>,
    pub compose_id: Option<ComposeId>,
    pub deployment_id: Option<DeploymentId>,
    pub registry_id: Option<RegistryId>,
    pub image_tag: Option<String>,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Preview Deployment
// ---------------------------------------------------------------------------

/// A preview deployment (pull-request based).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewDeployment {
    pub id: PreviewDeploymentId,
    pub application_id: ApplicationId,
    pub branch: Option<String>,
    pub commit_sha: Option<String>,
    pub status: DeploymentStatus,
    pub domain_id: Option<DomainId>,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn application_constructs_with_required_fields() {
        let app = Application {
            id: ApplicationId::new(),
            name: "my-app".into(),
            app_name: "my-app".into(),
            description: None,
            project_id: ProjectId::new(),
            environment_id: EnvironmentId::new(),
            server_id: None,
            build_server_id: None,
            source_type: SourceType::Git,
            repository: Some("https://github.com/example/app".into()),
            owner: Some("example".into()),
            branch: Some("main".into()),
            docker_image: None,
            build_type: BuildType::Nixpacks,
            build_path: None,
            dockerfile: None,
            docker_build_stage: None,
            build_args: None,
            build_secrets: None,
            command: None,
            args: None,
            replicas: 1,
            status: ApplicationStatus::Idle,
            internal_port: None,
            registry_id: None,
            registry_url: None,
            github_id: None,
            gitlab_id: None,
            gitea_id: None,
            bitbucket_id: None,
            is_preview_deployments_active: None,
            rollback_active: None,
            enable_submodules: None,
            clean_cache: None,
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        assert_eq!(app.replicas, 1);
        assert_eq!(app.source_type, SourceType::Git);
    }

    #[test]
    fn server_constructs() {
        let srv = Server {
            id: ServerId::new(),
            name: "prod-1".into(),
            description: None,
            ip_address: "10.0.0.1".into(),
            port: 22,
            username: "root".into(),
            ssh_key_id: None,
            status: ServerStatus::Active,
            server_type: ServerType::Deploy,
            organization_id: OrganizationId::new(),
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        assert_eq!(srv.port, 22);
    }

    #[test]
    fn deployment_status_roundtrip() {
        let d = Deployment {
            id: DeploymentId::new(),
            title: Some("Deploy #1".into()),
            description: None,
            status: DeploymentStatus::Running,
            log_path: "/var/log/app.log".into(),
            application_id: Some(ApplicationId::new()),
            compose_id: None,
            server_id: None,
            is_preview: false,
            preview_deployment_id: None,
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        assert_eq!(d.status, DeploymentStatus::Running);
    }

    #[test]
    fn domain_https_flag() {
        let dom = Domain {
            id: DomainId::new(),
            host: "example.com".into(),
            https: true,
            port: Some(443),
            path: Some("/".into()),
            service_name: None,
            domain_type: DomainType::Application,
            certificate_type: CertificateType::Letsencrypt,
            custom_cert_resolver: None,
            application_id: Some(ApplicationId::new()),
            compose_id: None,
            preview_deployment_id: None,
            strip_path: false,
            internal_path: None,
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        assert!(dom.https);
    }
}
