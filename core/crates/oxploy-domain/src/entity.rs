//! Domain entity structs — pure data aggregates composing IDs, types, and config.
//!
//! These types represent the core business entities of the platform.
//! They contain no I/O and no framework dependencies — only data and
//! validation logic.

#![allow(missing_docs)]

use serde::{Deserialize, Serialize};

use crate::id::{
    ApplicationId, AuditLogId, BackupId, BitbucketId, CertificateId, ComposeId, DatabaseId,
    DeploymentId, DestinationId, DomainId, EnvironmentId, GitProviderId, GiteaId, GithubId,
    GitlabId, MemberId, MountId, NotificationId, OrganizationId, PatchId, PortId,
    PreviewDeploymentId, ProjectId, RedirectId, RedisId, RegistryId, RollbackId, ScheduleId,
    SecurityId, ServerId, SessionId, SshKeyId, SsoProviderId, TagId, UserId, VolumeBackupId,
    WebServerSettingsId,
};
use crate::types::{
    ApplicationStatus, AuditAction, AuditResourceType, BackupStatus, BackupType, BuildType,
    CertificateType, ComposeSourceType, ComposeStatus, ComposeType, DatabaseType, DeploymentStatus,
    DomainType, GitProviderType, MemberRole, MountType, NotificationType, PatchType, ProtocolType,
    PublishModeType, RegistryType, ScheduleType, ServerStatus, ServerType, ServiceType, ShellType,
    SourceType,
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
// Redirect
// ---------------------------------------------------------------------------

/// A URL redirect rule for an application.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Redirect {
    pub id: RedirectId,
    pub regex: String,
    pub replacement: String,
    pub permanent: bool,
    pub application_id: ApplicationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Security (Basic Auth)
// ---------------------------------------------------------------------------

/// A basic-auth credential for an application.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Security {
    pub id: SecurityId,
    pub username: String,
    pub password: String,
    pub application_id: ApplicationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Destination (Backup Storage)
// ---------------------------------------------------------------------------

/// An object-storage destination for backups.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Destination {
    pub id: DestinationId,
    pub name: String,
    pub provider: Option<String>,
    pub access_key: String,
    pub secret_access_key: String,
    pub bucket: String,
    pub region: String,
    pub endpoint: String,
    pub additional_flags: Option<Vec<String>>,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Mount
// ---------------------------------------------------------------------------

/// A volume/bind/file mount for a service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mount {
    pub id: MountId,
    pub mount_type: MountType,
    pub host_path: Option<String>,
    pub volume_name: Option<String>,
    pub file_path: Option<String>,
    pub content: Option<String>,
    pub service_type: ServiceType,
    pub mount_path: String,
    pub application_id: Option<ApplicationId>,
    pub compose_id: Option<ComposeId>,
    pub database_id: Option<DatabaseId>,
    pub redis_id: Option<RedisId>,
}

// ---------------------------------------------------------------------------
// Port
// ---------------------------------------------------------------------------

/// A published port mapping for an application.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Port {
    pub id: PortId,
    pub published_port: i32,
    pub publish_mode: PublishModeType,
    pub target_port: i32,
    pub protocol: ProtocolType,
    pub application_id: ApplicationId,
}

// ---------------------------------------------------------------------------
// Session (DB-persisted)
// ---------------------------------------------------------------------------

/// A persisted user session record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserSession {
    pub id: SessionId,
    pub user_id: UserId,
    pub token: String,
    pub expires_at: String,
    pub created_at: String,
    pub updated_at: String,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub impersonated_by: Option<UserId>,
    pub active_organization_id: Option<OrganizationId>,
}

// ---------------------------------------------------------------------------
// WebServerSettings
// ---------------------------------------------------------------------------

/// Platform-wide web server and Traefik configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebServerSettings {
    pub id: WebServerSettingsId,
    pub server_ip: Option<String>,
    pub certificate_type: CertificateType,
    pub https: bool,
    pub host: Option<String>,
    pub lets_encrypt_email: Option<String>,
    pub ssh_private_key: Option<String>,
    pub enable_docker_cleanup: bool,
    pub log_cleanup_cron: Option<String>,
    pub whitelabeling_config: Option<WhitelabelingConfig>,
    pub cleanup_cache_applications: bool,
    pub cleanup_cache_on_previews: bool,
    pub cleanup_cache_on_compose: bool,
    pub created_at: Option<String>,
    pub updated_at: String,
}

// ---------------------------------------------------------------------------
// WhitelabelingConfig
// ---------------------------------------------------------------------------

/// Whitelabeling / branding configuration stored as JSON in `web_server_settings`.
///
/// All fields are optional; `None` means "use the default". Mirrors the Dokploy
/// `whitelabelingConfig` JSON column in
/// `dokploy/packages/server/src/db/schema/web-server-settings.ts`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WhitelabelingConfig {
    /// Custom application name (replaces "Oxploy" across the UI).
    pub app_name: Option<String>,
    /// Application description / tagline shown on login and onboarding pages.
    pub app_description: Option<String>,
    /// URL to the main logo (sidebar, header). Recommended 128x128px.
    pub logo_url: Option<String>,
    /// URL to the favicon (browser tab icon). Supports .ico, .png, .svg.
    pub favicon_url: Option<String>,
    /// Custom CSS injected globally into the admin SPA.
    pub custom_css: Option<String>,
    /// URL to a separate logo for the login page (falls back to `logo_url`).
    pub login_logo_url: Option<String>,
    /// URL to a custom support page (replaces the sidebar "Support" link).
    pub support_url: Option<String>,
    /// URL to custom documentation (replaces the sidebar "Documentation" link).
    pub docs_url: Option<String>,
    /// Custom title for error pages.
    pub error_page_title: Option<String>,
    /// Custom description for error pages.
    pub error_page_description: Option<String>,
    /// Custom `<title>` text (browser tab title).
    pub meta_title: Option<String>,
    /// Custom footer text.
    pub footer_text: Option<String>,
}

impl WhitelabelingConfig {
    /// Returns a config with all fields set to `None` (i.e. defaults).
    ///
    /// Used by the reset endpoint to clear all customizations.
    #[must_use]
    pub fn cleared() -> Self {
        Self {
            app_name: None,
            app_description: None,
            logo_url: None,
            favicon_url: None,
            custom_css: None,
            login_logo_url: None,
            support_url: None,
            docs_url: None,
            error_page_title: None,
            error_page_description: None,
            meta_title: None,
            footer_text: None,
        }
    }

    /// Validate all URL fields start with `http://` or `https://`.
    ///
    /// Empty / `None` values are accepted. Returns the first invalid URL found.
    pub fn validate_urls(&self) -> Result<(), crate::error::DomainError> {
        use crate::validate::validate_safe_url;
        for (label, url) in [
            ("logo_url", &self.logo_url),
            ("favicon_url", &self.favicon_url),
            ("login_logo_url", &self.login_logo_url),
            ("support_url", &self.support_url),
            ("docs_url", &self.docs_url),
        ] {
            if let Some(u) = url {
                if !u.is_empty() {
                    validate_safe_url(u).map_err(|e| {
                        crate::error::DomainError::WhitelabelValidation(format!(
                            "{label}: {e}"
                        ))
                    })?;
                }
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// SSO Provider
// ---------------------------------------------------------------------------

/// A Single Sign-On provider configuration (OIDC or SAML).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SsoProvider {
    pub id: SsoProviderId,
    pub issuer: String,
    pub oidc_config: Option<String>,
    pub saml_config: Option<String>,
    pub provider_id: String,
    pub user_id: Option<UserId>,
    pub organization_id: Option<OrganizationId>,
    pub domain: String,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Tag
// ---------------------------------------------------------------------------

/// A label for organizing projects.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tag {
    pub id: TagId,
    pub name: String,
    pub color: Option<String>,
    pub organization_id: OrganizationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// Patch
// ---------------------------------------------------------------------------

/// A file patch applied during deployment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Patch {
    pub id: PatchId,
    pub patch_type: PatchType,
    pub file_path: String,
    pub enabled: bool,
    pub content: String,
    pub application_id: Option<ApplicationId>,
    pub compose_id: Option<ComposeId>,
    pub created_at: String,
    pub updated_at: Option<String>,
}

// ---------------------------------------------------------------------------
// VolumeBackup
// ---------------------------------------------------------------------------

/// A scheduled volume backup configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeBackup {
    pub id: VolumeBackupId,
    pub name: String,
    pub volume_name: String,
    pub prefix: String,
    pub service_type: ServiceType,
    pub app_name: String,
    pub service_name: Option<String>,
    pub turn_off: bool,
    pub cron_expression: String,
    pub keep_latest_count: Option<i32>,
    pub enabled: Option<bool>,
    pub application_id: Option<ApplicationId>,
    pub database_id: Option<DatabaseId>,
    pub redis_id: Option<RedisId>,
    pub compose_id: Option<ComposeId>,
    pub destination_id: DestinationId,
    pub created_at: String,
}

// ---------------------------------------------------------------------------
// OrganizationMember
// ---------------------------------------------------------------------------

/// An organization membership linking a user to an org with a role.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrganizationMember {
    pub id: MemberId,
    pub organization_id: OrganizationId,
    pub user_id: UserId,
    pub role: MemberRole,
    pub created_at: String,
    pub is_default: bool,
    pub can_create_projects: bool,
    pub can_access_to_ssh_keys: bool,
    pub can_create_services: bool,
    pub can_delete_projects: bool,
    pub can_delete_services: bool,
    pub can_access_to_docker: bool,
    pub can_access_to_api: bool,
    pub can_access_to_git_providers: bool,
    pub can_access_to_traefik_files: bool,
    pub can_delete_environments: bool,
    pub can_create_environments: bool,
    pub accessed_projects: Vec<ProjectId>,
    pub accessed_environments: Vec<EnvironmentId>,
    pub accessed_services: Vec<ApplicationId>,
    pub accessed_git_providers: Vec<GitProviderId>,
    pub accessed_servers: Vec<ServerId>,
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
