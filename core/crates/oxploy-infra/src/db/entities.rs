//! SeaORM entity definitions for OXploy database tables.
//!
//! Entities are mapped directly to the Dokploy-compatible PostgreSQL schema.
//! Each entity uses ULID-based text primary keys matching [`oxploy_domain::id`] types.
//!
//! NOTE: Cross-entity `Related` trait implementations and `Relation` enums are
//! intentionally omitted here. In a single-file entity layout, cross-references
//! require the full module hierarchy (one file per entity). Relations should be
//! defined when the query/service layer is built, using the per-entity module
//! structure under `entities/`.

use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

// ===========================================================================
// User
// ===========================================================================

/// Database entity for the `user` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "user")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// First name.
    #[sea_orm(column_name = "firstName")]
    pub first_name: String,
    /// Last name.
    #[sea_orm(column_name = "lastName")]
    pub last_name: String,
    /// Whether the user has completed registration.
    #[sea_orm(column_name = "isRegistered")]
    pub is_registered: bool,
    /// Account expiration date (ISO text).
    #[sea_orm(column_name = "expirationDate")]
    pub expiration_date: String,
    /// Creation timestamp (ISO text).
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// Whether two-factor authentication is enabled.
    #[sea_orm(column_name = "twoFactorEnabled")]
    pub two_factor_enabled: Option<bool>,
    /// Email address (unique).
    pub email: String,
    /// Whether the email has been verified.
    #[sea_orm(column_name = "emailVerified")]
    pub email_verified: bool,
    /// Avatar image URL.
    pub image: Option<String>,
    /// Whether the user is banned.
    pub banned: Option<bool>,
    /// Reason for the ban.
    #[sea_orm(column_name = "banReason")]
    pub ban_reason: Option<String>,
    /// When the ban expires.
    #[sea_orm(column_name = "banExpires")]
    pub ban_expires: Option<DateTime>,
    /// Last update timestamp.
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: DateTime,
    /// User role.
    pub role: String,
    /// Whether paid features are enabled.
    #[sea_orm(column_name = "enablePaidFeatures")]
    pub enable_paid_features: bool,
    /// Whether impersonation is allowed.
    #[sea_orm(column_name = "allowImpersonation")]
    pub allow_impersonation: bool,
    /// Whether enterprise features are enabled.
    #[sea_orm(column_name = "enableEnterpriseFeatures")]
    pub enable_enterprise_features: bool,
    /// Enterprise license key.
    #[sea_orm(column_name = "licenseKey")]
    pub license_key: Option<String>,
    /// Whether the enterprise license is valid.
    #[sea_orm(column_name = "isValidEnterpriseLicense")]
    pub is_valid_enterprise_license: bool,
    /// Stripe customer ID.
    #[sea_orm(column_name = "stripeCustomerId")]
    pub stripe_customer_id: Option<String>,
    /// Stripe subscription ID.
    #[sea_orm(column_name = "stripeSubscriptionId")]
    pub stripe_subscription_id: Option<String>,
    /// Number of servers.
    #[sea_orm(column_name = "serversQuantity")]
    pub servers_quantity: i32,
    /// Whether to send invoice notifications.
    #[sea_orm(column_name = "sendInvoiceNotifications")]
    pub send_invoice_notifications: bool,
    /// Whether the user is on enterprise cloud.
    #[sea_orm(column_name = "isEnterpriseCloud")]
    pub is_enterprise_cloud: bool,
    /// Trusted origins.
    #[sea_orm(column_name = "trustedOrigins")]
    pub trusted_origins: Option<Json>,
    /// Bookmarked template IDs.
    #[sea_orm(column_name = "bookmarkedTemplates")]
    pub bookmarked_templates: Option<Json>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Session
// ===========================================================================

/// Database entity for the `session` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "session")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// When the session expires.
    #[sea_orm(column_name = "expiresAt")]
    pub expires_at: DateTime,
    /// Session token (unique).
    pub token: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTime,
    /// Last update timestamp.
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: DateTime,
    /// Client IP address.
    #[sea_orm(column_name = "ipAddress")]
    pub ip_address: Option<String>,
    /// Client user-agent.
    #[sea_orm(column_name = "userAgent")]
    pub user_agent: Option<String>,
    /// FK -> user.id.
    #[sea_orm(column_name = "userId")]
    pub user_id: String,
    /// User who initiated impersonation.
    #[sea_orm(column_name = "impersonatedBy")]
    pub impersonated_by: Option<String>,
    /// Currently active organization.
    #[sea_orm(column_name = "activeOrganizationId")]
    pub active_organization_id: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Account
// ===========================================================================

/// Database entity for the `account` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "account")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Account ID.
    #[sea_orm(column_name = "account_id")]
    pub account_id: String,
    /// Provider ID (e.g. "github", "google").
    #[sea_orm(column_name = "provider_id")]
    pub provider_id: String,
    /// FK -> user.id.
    #[sea_orm(column_name = "user_id")]
    pub user_id: String,
    /// OAuth access token.
    #[sea_orm(column_name = "accessToken")]
    pub access_token: Option<String>,
    /// OAuth refresh token.
    #[sea_orm(column_name = "refreshToken")]
    pub refresh_token: Option<String>,
    /// OIDC ID token.
    #[sea_orm(column_name = "idToken")]
    pub id_token: Option<String>,
    /// Access token expiration.
    #[sea_orm(column_name = "accessTokenExpiresAt")]
    pub access_token_expires_at: Option<DateTime>,
    /// Refresh token expiration.
    #[sea_orm(column_name = "refreshTokenExpiresAt")]
    pub refresh_token_expires_at: Option<DateTime>,
    /// OAuth scope.
    pub scope: Option<String>,
    /// Hashed password.
    pub password: Option<String>,
    /// Whether 2FA is enabled.
    #[sea_orm(column_name = "is2FAEnabled")]
    pub is_2fa_enabled: bool,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTime,
    /// Last update timestamp.
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: DateTime,
    /// Password reset token.
    #[sea_orm(column_name = "resetPasswordToken")]
    pub reset_password_token: Option<String>,
    /// Password reset expiration.
    #[sea_orm(column_name = "resetPasswordExpiresAt")]
    pub reset_password_expires_at: Option<String>,
    /// Email confirmation token.
    #[sea_orm(column_name = "confirmationToken")]
    pub confirmation_token: Option<String>,
    /// Confirmation expiration.
    #[sea_orm(column_name = "confirmationExpiresAt")]
    pub confirmation_expires_at: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Organization
// ===========================================================================

/// Database entity for the `organization` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "organization")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Organization display name.
    pub name: String,
    /// URL slug (unique).
    pub slug: Option<String>,
    /// Logo URL.
    pub logo: Option<String>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTime,
    /// Arbitrary metadata.
    pub metadata: Option<String>,
    /// FK -> user.id (owner).
    #[sea_orm(column_name = "ownerId")]
    pub owner_id: String,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Member
// ===========================================================================

/// Database entity for the `member` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "member")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// FK -> user.id.
    #[sea_orm(column_name = "userId")]
    pub user_id: String,
    /// Member role: owner, member, admin.
    pub role: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTime,
    /// Team ID.
    #[sea_orm(column_name = "teamId")]
    pub team_id: Option<String>,
    /// Whether this is the default membership.
    #[sea_orm(column_name = "isDefault")]
    pub is_default: bool,
    /// Can create projects.
    #[sea_orm(column_name = "canCreateProjects")]
    pub can_create_projects: bool,
    /// Can access SSH keys.
    #[sea_orm(column_name = "canAccessToSSHKeys")]
    pub can_access_to_ssh_keys: bool,
    /// Can create services.
    #[sea_orm(column_name = "canCreateServices")]
    pub can_create_services: bool,
    /// Can delete projects.
    #[sea_orm(column_name = "canDeleteProjects")]
    pub can_delete_projects: bool,
    /// Can delete services.
    #[sea_orm(column_name = "canDeleteServices")]
    pub can_delete_services: bool,
    /// Can access Docker.
    #[sea_orm(column_name = "canAccessToDocker")]
    pub can_access_to_docker: bool,
    /// Can access API.
    #[sea_orm(column_name = "canAccessToAPI")]
    pub can_access_to_api: bool,
    /// Can access Git providers.
    #[sea_orm(column_name = "canAccessToGitProviders")]
    pub can_access_to_git_providers: bool,
    /// Can access Traefik files.
    #[sea_orm(column_name = "canAccessToTraefikFiles")]
    pub can_access_to_traefik_files: bool,
    /// Can delete environments.
    #[sea_orm(column_name = "canDeleteEnvironments")]
    pub can_delete_environments: bool,
    /// Can create environments.
    #[sea_orm(column_name = "canCreateEnvironments")]
    pub can_create_environments: bool,
    /// Accessed project IDs.
    #[sea_orm(column_name = "accessedProjects")]
    pub accessed_projects: Json,
    /// Accessed environment IDs.
    #[sea_orm(column_name = "accessedEnvironments")]
    pub accessed_environments: Json,
    /// Accessed service IDs.
    #[sea_orm(column_name = "accessedServices")]
    pub accessed_services: Json,
    /// Accessed Git provider IDs.
    #[sea_orm(column_name = "accessedGitProviders")]
    pub accessed_git_providers: Json,
    /// Accessed server IDs.
    #[sea_orm(column_name = "accessedServers")]
    pub accessed_servers: Json,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Invitation
// ===========================================================================

/// Database entity for the `invitation` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "invitation")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// Invitee email.
    pub email: String,
    /// Role: owner, member, admin.
    pub role: Option<String>,
    /// Invitation status.
    pub status: String,
    /// When the invitation expires.
    #[sea_orm(column_name = "expiresAt")]
    pub expires_at: DateTime,
    /// FK -> user.id (inviter).
    #[sea_orm(column_name = "inviterId")]
    pub inviter_id: String,
    /// Team ID.
    #[sea_orm(column_name = "teamId")]
    pub team_id: Option<String>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTime,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Organization Role
// ===========================================================================

/// Database entity for the `organization_role` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "organization_role")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// Role name.
    pub role: String,
    /// Permission JSON.
    pub permission: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTime,
    /// Last update timestamp.
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: DateTime,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Application
// ===========================================================================

/// Database entity for the `application` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "application")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "applicationId")]
    pub application_id: String,
    /// Application display name.
    pub name: String,
    /// Generated unique app name (Docker label).
    #[sea_orm(column_name = "appName")]
    pub app_name: String,
    /// Description.
    pub description: Option<String>,
    /// Environment variables.
    pub env: Option<String>,
    /// Preview environment variables.
    #[sea_orm(column_name = "previewEnv")]
    pub preview_env: Option<String>,
    /// File paths that trigger redeploy.
    #[sea_orm(column_name = "watchPaths")]
    pub watch_paths: Option<Json>,
    /// Preview build args.
    #[sea_orm(column_name = "previewBuildArgs")]
    pub preview_build_args: Option<String>,
    /// Preview build secrets.
    #[sea_orm(column_name = "previewBuildSecrets")]
    pub preview_build_secrets: Option<String>,
    /// Preview labels.
    #[sea_orm(column_name = "previewLabels")]
    pub preview_labels: Option<Json>,
    /// Preview wildcard domain.
    #[sea_orm(column_name = "previewWildcard")]
    pub preview_wildcard: Option<String>,
    /// Preview port.
    #[sea_orm(column_name = "previewPort")]
    pub preview_port: Option<i32>,
    /// Preview HTTPS.
    #[sea_orm(column_name = "previewHttps")]
    pub preview_https: bool,
    /// Preview path.
    #[sea_orm(column_name = "previewPath")]
    pub preview_path: String,
    /// Preview certificate type.
    #[sea_orm(column_name = "previewCertificateType")]
    pub preview_certificate_type: String,
    /// Custom cert resolver for previews.
    #[sea_orm(column_name = "previewCustomCertResolver")]
    pub preview_custom_cert_resolver: Option<String>,
    /// Maximum concurrent previews.
    #[sea_orm(column_name = "previewLimit")]
    pub preview_limit: i32,
    /// Whether preview deployments are active.
    #[sea_orm(column_name = "isPreviewDeploymentsActive")]
    pub is_preview_deployments_active: Option<bool>,
    /// Preview requires collaborator permissions.
    #[sea_orm(column_name = "previewRequireCollaboratorPermissions")]
    pub preview_require_collaborator_permissions: Option<bool>,
    /// Rollback is active.
    #[sea_orm(column_name = "rollbackActive")]
    pub rollback_active: Option<bool>,
    /// Docker build args.
    #[sea_orm(column_name = "buildArgs")]
    pub build_args: Option<String>,
    /// Docker build secrets.
    #[sea_orm(column_name = "buildSecrets")]
    pub build_secrets: Option<String>,
    /// Memory reservation.
    #[sea_orm(column_name = "memoryReservation")]
    pub memory_reservation: Option<String>,
    /// Memory limit.
    #[sea_orm(column_name = "memoryLimit")]
    pub memory_limit: Option<String>,
    /// CPU reservation.
    #[sea_orm(column_name = "cpuReservation")]
    pub cpu_reservation: Option<String>,
    /// CPU limit.
    #[sea_orm(column_name = "cpuLimit")]
    pub cpu_limit: Option<String>,
    /// Page title.
    pub title: Option<String>,
    /// Whether the application is enabled.
    pub enabled: Option<bool>,
    /// Page subtitle.
    pub subtitle: Option<String>,
    /// Custom Docker command.
    pub command: Option<String>,
    /// Docker run arguments.
    pub args: Option<Json>,
    /// Icon URL.
    pub icon: Option<String>,
    /// Refresh token.
    #[sea_orm(column_name = "refreshToken")]
    pub refresh_token: Option<String>,
    /// Source type (github, docker, git, etc.).
    #[sea_orm(column_name = "sourceType")]
    pub source_type: String,
    /// Whether to clean cache before build.
    #[sea_orm(column_name = "cleanCache")]
    pub clean_cache: Option<bool>,
    /// Repository name.
    pub repository: Option<String>,
    /// Repository owner.
    pub owner: Option<String>,
    /// Default branch.
    pub branch: Option<String>,
    /// Build path within repo.
    #[sea_orm(column_name = "buildPath")]
    pub build_path: String,
    /// Trigger type (push or tag).
    #[sea_orm(column_name = "triggerType")]
    pub trigger_type: Option<String>,
    /// Whether auto-deploy is enabled.
    #[sea_orm(column_name = "autoDeploy")]
    pub auto_deploy: Option<bool>,
    /// GitLab project ID.
    #[sea_orm(column_name = "gitlabProjectId")]
    pub gitlab_project_id: Option<i32>,
    /// GitLab repository.
    #[sea_orm(column_name = "gitlabRepository")]
    pub gitlab_repository: Option<String>,
    /// GitLab owner.
    #[sea_orm(column_name = "gitlabOwner")]
    pub gitlab_owner: Option<String>,
    /// GitLab branch.
    #[sea_orm(column_name = "gitlabBranch")]
    pub gitlab_branch: Option<String>,
    /// GitLab build path.
    #[sea_orm(column_name = "gitlabBuildPath")]
    pub gitlab_build_path: String,
    /// GitLab path namespace.
    #[sea_orm(column_name = "gitlabPathNamespace")]
    pub gitlab_path_namespace: Option<String>,
    /// Gitea repository.
    #[sea_orm(column_name = "giteaRepository")]
    pub gitea_repository: Option<String>,
    /// Gitea owner.
    #[sea_orm(column_name = "giteaOwner")]
    pub gitea_owner: Option<String>,
    /// Gitea branch.
    #[sea_orm(column_name = "giteaBranch")]
    pub gitea_branch: Option<String>,
    /// Gitea build path.
    #[sea_orm(column_name = "giteaBuildPath")]
    pub gitea_build_path: String,
    /// Bitbucket repository.
    #[sea_orm(column_name = "bitbucketRepository")]
    pub bitbucket_repository: Option<String>,
    /// Bitbucket repository slug.
    #[sea_orm(column_name = "bitbucketRepositorySlug")]
    pub bitbucket_repository_slug: Option<String>,
    /// Bitbucket owner.
    #[sea_orm(column_name = "bitbucketOwner")]
    pub bitbucket_owner: Option<String>,
    /// Bitbucket branch.
    #[sea_orm(column_name = "bitbucketBranch")]
    pub bitbucket_branch: Option<String>,
    /// Bitbucket build path.
    #[sea_orm(column_name = "bitbucketBuildPath")]
    pub bitbucket_build_path: String,
    /// Registry username.
    pub username: Option<String>,
    /// Registry password.
    pub password: Option<String>,
    /// Custom Docker image.
    #[sea_orm(column_name = "dockerImage")]
    pub docker_image: Option<String>,
    /// Custom registry URL.
    #[sea_orm(column_name = "registryUrl")]
    pub registry_url: Option<String>,
    /// Custom Git URL.
    #[sea_orm(column_name = "customGitUrl")]
    pub custom_git_url: Option<String>,
    /// Custom Git branch.
    #[sea_orm(column_name = "customGitBranch")]
    pub custom_git_branch: Option<String>,
    /// Custom Git build path.
    #[sea_orm(column_name = "customGitBuildPath")]
    pub custom_git_build_path: Option<String>,
    /// FK -> ssh_key.sshKeyId for custom git.
    #[sea_orm(column_name = "customGitSSHKeyId")]
    pub custom_git_ssh_key_id: Option<String>,
    /// Whether submodules are enabled.
    #[sea_orm(column_name = "enableSubmodules")]
    pub enable_submodules: bool,
    /// Dockerfile name.
    pub dockerfile: String,
    /// Docker build context path.
    #[sea_orm(column_name = "dockerContextPath")]
    pub docker_context_path: Option<String>,
    /// Docker build stage.
    #[sea_orm(column_name = "dockerBuildStage")]
    pub docker_build_stage: Option<String>,
    /// Drop build path.
    #[sea_orm(column_name = "dropBuildPath")]
    pub drop_build_path: Option<String>,
    /// Swarm health check config.
    #[sea_orm(column_name = "healthCheckSwarm")]
    pub health_check_swarm: Option<Json>,
    /// Swarm restart policy config.
    #[sea_orm(column_name = "restartPolicySwarm")]
    pub restart_policy_swarm: Option<Json>,
    /// Swarm placement config.
    #[sea_orm(column_name = "placementSwarm")]
    pub placement_swarm: Option<Json>,
    /// Swarm update config.
    #[sea_orm(column_name = "updateConfigSwarm")]
    pub update_config_swarm: Option<Json>,
    /// Swarm rollback config.
    #[sea_orm(column_name = "rollbackConfigSwarm")]
    pub rollback_config_swarm: Option<Json>,
    /// Swarm service mode config.
    #[sea_orm(column_name = "modeSwarm")]
    pub mode_swarm: Option<Json>,
    /// Swarm labels config.
    #[sea_orm(column_name = "labelsSwarm")]
    pub labels_swarm: Option<Json>,
    /// Swarm networks config.
    #[sea_orm(column_name = "networkSwarm")]
    pub network_swarm: Option<Json>,
    /// Swarm stop grace period.
    #[sea_orm(column_name = "stopGracePeriodSwarm")]
    pub stop_grace_period_swarm: Option<i64>,
    /// Swarm endpoint spec.
    #[sea_orm(column_name = "endpointSpecSwarm")]
    pub endpoint_spec_swarm: Option<Json>,
    /// Swarm ulimits.
    #[sea_orm(column_name = "ulimitsSwarm")]
    pub ulimits_swarm: Option<Json>,
    /// Number of replicas.
    pub replicas: i32,
    /// Application status.
    #[sea_orm(column_name = "applicationStatus")]
    pub application_status: String,
    /// Build type.
    #[sea_orm(column_name = "buildType")]
    pub build_type: String,
    /// Railpack version.
    #[sea_orm(column_name = "railpackVersion")]
    pub railpack_version: Option<String>,
    /// Heroku buildpacks version.
    #[sea_orm(column_name = "herokuVersion")]
    pub heroku_version: Option<String>,
    /// Publish directory for static builds.
    #[sea_orm(column_name = "publishDirectory")]
    pub publish_directory: Option<String>,
    /// Whether this is a SPA for static builds.
    #[sea_orm(column_name = "isStaticSpa")]
    pub is_static_spa: Option<bool>,
    /// Whether to create an env file.
    #[sea_orm(column_name = "createEnvFile")]
    pub create_env_file: bool,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// FK -> registry.registryId.
    #[sea_orm(column_name = "registryId")]
    pub registry_id: Option<String>,
    /// FK -> registry.registryId for rollback.
    #[sea_orm(column_name = "rollbackRegistryId")]
    pub rollback_registry_id: Option<String>,
    /// FK -> environment.environmentId.
    #[sea_orm(column_name = "environmentId")]
    pub environment_id: String,
    /// FK -> github.githubId.
    #[sea_orm(column_name = "githubId")]
    pub github_id: Option<String>,
    /// FK -> gitlab.gitlabId.
    #[sea_orm(column_name = "gitlabId")]
    pub gitlab_id: Option<String>,
    /// FK -> gitea.giteaId.
    #[sea_orm(column_name = "giteaId")]
    pub gitea_id: Option<String>,
    /// FK -> bitbucket.bitbucketId.
    #[sea_orm(column_name = "bitbucketId")]
    pub bitbucket_id: Option<String>,
    /// FK -> server.serverId (deploy target).
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    /// FK -> server.serverId (build server).
    #[sea_orm(column_name = "buildServerId")]
    pub build_server_id: Option<String>,
    /// FK -> registry.registryId (build registry).
    #[sea_orm(column_name = "buildRegistryId")]
    pub build_registry_id: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Compose
// ===========================================================================

/// Database entity for the `compose` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "compose")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "composeId")]
    pub compose_id: String,
    /// Compose display name.
    pub name: String,
    /// Generated unique app name.
    #[sea_orm(column_name = "appName")]
    pub app_name: String,
    /// Description.
    pub description: Option<String>,
    /// Environment variables.
    pub env: Option<String>,
    /// Compose file content.
    #[sea_orm(column_name = "composeFile")]
    pub compose_file: String,
    /// Refresh token.
    #[sea_orm(column_name = "refreshToken")]
    pub refresh_token: Option<String>,
    /// Source type (github, git, raw, etc.).
    #[sea_orm(column_name = "sourceType")]
    pub source_type: String,
    /// Compose type (docker-compose or stack).
    #[sea_orm(column_name = "composeType")]
    pub compose_type: String,
    /// Repository name.
    pub repository: Option<String>,
    /// Repository owner.
    pub owner: Option<String>,
    /// Default branch.
    pub branch: Option<String>,
    /// Whether auto-deploy is enabled.
    #[sea_orm(column_name = "autoDeploy")]
    pub auto_deploy: Option<bool>,
    /// GitLab project ID.
    #[sea_orm(column_name = "gitlabProjectId")]
    pub gitlab_project_id: Option<i32>,
    /// GitLab repository.
    #[sea_orm(column_name = "gitlabRepository")]
    pub gitlab_repository: Option<String>,
    /// GitLab owner.
    #[sea_orm(column_name = "gitlabOwner")]
    pub gitlab_owner: Option<String>,
    /// GitLab branch.
    #[sea_orm(column_name = "gitlabBranch")]
    pub gitlab_branch: Option<String>,
    /// GitLab path namespace.
    #[sea_orm(column_name = "gitlabPathNamespace")]
    pub gitlab_path_namespace: Option<String>,
    /// Bitbucket repository.
    #[sea_orm(column_name = "bitbucketRepository")]
    pub bitbucket_repository: Option<String>,
    /// Bitbucket repository slug.
    #[sea_orm(column_name = "bitbucketRepositorySlug")]
    pub bitbucket_repository_slug: Option<String>,
    /// Bitbucket owner.
    #[sea_orm(column_name = "bitbucketOwner")]
    pub bitbucket_owner: Option<String>,
    /// Bitbucket branch.
    #[sea_orm(column_name = "bitbucketBranch")]
    pub bitbucket_branch: Option<String>,
    /// Gitea repository.
    #[sea_orm(column_name = "giteaRepository")]
    pub gitea_repository: Option<String>,
    /// Gitea owner.
    #[sea_orm(column_name = "giteaOwner")]
    pub gitea_owner: Option<String>,
    /// Gitea branch.
    #[sea_orm(column_name = "giteaBranch")]
    pub gitea_branch: Option<String>,
    /// Custom Git URL.
    #[sea_orm(column_name = "customGitUrl")]
    pub custom_git_url: Option<String>,
    /// Custom Git branch.
    #[sea_orm(column_name = "customGitBranch")]
    pub custom_git_branch: Option<String>,
    /// FK -> ssh_key.sshKeyId for custom git.
    #[sea_orm(column_name = "customGitSSHKeyId")]
    pub custom_git_ssh_key_id: Option<String>,
    /// Custom command.
    pub command: String,
    /// Whether submodules are enabled.
    #[sea_orm(column_name = "enableSubmodules")]
    pub enable_submodules: bool,
    /// Path to the compose file.
    #[sea_orm(column_name = "composePath")]
    pub compose_path: String,
    /// Service name suffix.
    pub suffix: String,
    /// Whether to randomize project name.
    pub randomize: bool,
    /// Whether to use isolated deployments.
    #[sea_orm(column_name = "isolatedDeployment")]
    pub isolated_deployment: bool,
    /// Whether to use isolated deployments volume.
    #[sea_orm(column_name = "isolatedDeploymentsVolume")]
    pub isolated_deployments_volume: bool,
    /// Trigger type.
    #[sea_orm(column_name = "triggerType")]
    pub trigger_type: Option<String>,
    /// Compose status.
    #[sea_orm(column_name = "composeStatus")]
    pub compose_status: String,
    /// FK -> environment.environmentId.
    #[sea_orm(column_name = "environmentId")]
    pub environment_id: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// Watch paths.
    #[sea_orm(column_name = "watchPaths")]
    pub watch_paths: Option<Json>,
    /// FK -> github.githubId.
    #[sea_orm(column_name = "githubId")]
    pub github_id: Option<String>,
    /// FK -> gitlab.gitlabId.
    #[sea_orm(column_name = "gitlabId")]
    pub gitlab_id: Option<String>,
    /// FK -> bitbucket.bitbucketId.
    #[sea_orm(column_name = "bitbucketId")]
    pub bitbucket_id: Option<String>,
    /// FK -> gitea.giteaId.
    #[sea_orm(column_name = "giteaId")]
    pub gitea_id: Option<String>,
    /// FK -> server.serverId.
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Deployment
// ===========================================================================

/// Database entity for the `deployment` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "deployment")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "deploymentId")]
    pub deployment_id: String,
    /// Deployment title.
    pub title: String,
    /// Description.
    pub description: Option<String>,
    /// Deployment status.
    pub status: String,
    /// Path to the build log.
    #[sea_orm(column_name = "logPath")]
    pub log_path: String,
    /// Process ID.
    pub pid: Option<String>,
    /// FK -> application.applicationId.
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    /// FK -> compose.composeId.
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    /// FK -> server.serverId.
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    /// Whether this is a preview deployment.
    #[sea_orm(column_name = "isPreviewDeployment")]
    pub is_preview_deployment: Option<bool>,
    /// FK -> preview_deployments.previewDeploymentId.
    #[sea_orm(column_name = "previewDeploymentId")]
    pub preview_deployment_id: Option<String>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// When the deployment started.
    #[sea_orm(column_name = "startedAt")]
    pub started_at: Option<String>,
    /// When the deployment finished.
    #[sea_orm(column_name = "finishedAt")]
    pub finished_at: Option<String>,
    /// Error message.
    #[sea_orm(column_name = "errorMessage")]
    pub error_message: Option<String>,
    /// FK -> schedule.scheduleId.
    #[sea_orm(column_name = "scheduleId")]
    pub schedule_id: Option<String>,
    /// FK -> backup.backupId.
    #[sea_orm(column_name = "backupId")]
    pub backup_id: Option<String>,
    /// FK -> rollback.rollbackId.
    #[sea_orm(column_name = "rollbackId")]
    pub rollback_id: Option<String>,
    /// FK -> volume_backup.volumeBackupId.
    #[sea_orm(column_name = "volumeBackupId")]
    pub volume_backup_id: Option<String>,
    /// FK -> server.serverId (build server).
    #[sea_orm(column_name = "buildServerId")]
    pub build_server_id: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Server
// ===========================================================================

/// Database entity for the `server` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "server")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "serverId")]
    pub server_id: String,
    /// Server display name.
    pub name: String,
    /// Description.
    pub description: Option<String>,
    /// IP address.
    #[sea_orm(column_name = "ipAddress")]
    pub ip_address: String,
    /// SSH port.
    pub port: i32,
    /// SSH username.
    pub username: String,
    /// Generated unique app name.
    #[sea_orm(column_name = "appName")]
    pub app_name: String,
    /// Whether Docker cleanup is enabled.
    #[sea_orm(column_name = "enableDockerCleanup")]
    pub enable_docker_cleanup: bool,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// Server status (active / inactive).
    #[sea_orm(column_name = "serverStatus")]
    pub server_status: String,
    /// Server type (deploy / build).
    #[sea_orm(column_name = "serverType")]
    pub server_type: String,
    /// Custom command.
    pub command: String,
    /// FK -> ssh_key.sshKeyId.
    #[sea_orm(column_name = "sshKeyId")]
    pub ssh_key_id: Option<String>,
    /// Metrics monitoring configuration.
    #[sea_orm(column_name = "metricsConfig")]
    pub metrics_config: Option<Json>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Project
// ===========================================================================

/// Database entity for the `project` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "project")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "projectId")]
    pub project_id: String,
    /// Project display name.
    pub name: String,
    /// Description.
    pub description: Option<String>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// Environment variables.
    pub env: String,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Environment
// ===========================================================================

/// Database entity for the `environment` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "environment")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "environmentId")]
    pub environment_id: String,
    /// Environment display name.
    pub name: String,
    /// Description.
    pub description: Option<String>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// Environment variables.
    pub env: String,
    /// FK -> project.projectId.
    #[sea_orm(column_name = "projectId")]
    pub project_id: String,
    /// Whether this is the default environment.
    #[sea_orm(column_name = "isDefault")]
    pub is_default: bool,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Domain (routing domain)
// ===========================================================================

/// Database entity for the `domain` table (Traefik routing domains).
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "domain")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "domainId")]
    pub domain_id: String,
    /// Hostname.
    pub host: String,
    /// Whether HTTPS is enabled.
    pub https: bool,
    /// Target port.
    pub port: Option<i32>,
    /// Custom entrypoint.
    #[sea_orm(column_name = "customEntrypoint")]
    pub custom_entrypoint: Option<String>,
    /// Path prefix.
    pub path: String,
    /// Docker service name (for compose).
    #[sea_orm(column_name = "serviceName")]
    pub service_name: Option<String>,
    /// Domain type (application, compose, preview).
    #[sea_orm(column_name = "domainType")]
    pub domain_type: Option<String>,
    /// Unique config key (serial).
    #[sea_orm(column_name = "uniqueConfigKey")]
    pub unique_config_key: Option<i32>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// FK -> compose.composeId.
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    /// Custom certificate resolver.
    #[sea_orm(column_name = "customCertResolver")]
    pub custom_cert_resolver: Option<String>,
    /// FK -> application.applicationId.
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    /// FK -> preview_deployments.previewDeploymentId.
    #[sea_orm(column_name = "previewDeploymentId")]
    pub preview_deployment_id: Option<String>,
    /// Certificate type (letsencrypt, none, custom).
    #[sea_orm(column_name = "certificateType")]
    pub certificate_type: String,
    /// Internal path.
    #[sea_orm(column_name = "internalPath")]
    pub internal_path: String,
    /// Whether to strip the path prefix.
    #[sea_orm(column_name = "stripPath")]
    pub strip_path: bool,
    /// Traefik middleware names.
    pub middlewares: Option<Json>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Port
// ===========================================================================

/// Database entity for the `port` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "port")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "portId")]
    pub port_id: String,
    /// Published port on the host.
    #[sea_orm(column_name = "publishedPort")]
    pub published_port: i32,
    /// Publish mode (ingress / host).
    #[sea_orm(column_name = "publishMode")]
    pub publish_mode: String,
    /// Target port in the container.
    #[sea_orm(column_name = "targetPort")]
    pub target_port: i32,
    /// Protocol (tcp / udp).
    pub protocol: String,
    /// FK -> application.applicationId.
    #[sea_orm(column_name = "applicationId")]
    pub application_id: String,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Redirect
// ===========================================================================

/// Database entity for the `redirect` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "redirect")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "redirectId")]
    pub redirect_id: String,
    /// Regex pattern.
    pub regex: String,
    /// Replacement string.
    pub replacement: String,
    /// Whether this is a permanent redirect.
    pub permanent: bool,
    /// Unique config key (serial).
    #[sea_orm(column_name = "uniqueConfigKey")]
    pub unique_config_key: Option<i32>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// FK -> application.applicationId.
    #[sea_orm(column_name = "applicationId")]
    pub application_id: String,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Certificate
// ===========================================================================

/// Database entity for the `certificate` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "certificate")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "certificateId")]
    pub certificate_id: String,
    /// Certificate display name.
    pub name: String,
    /// PEM-encoded certificate data.
    #[sea_orm(column_name = "certificateData")]
    pub certificate_data: String,
    /// PEM-encoded private key.
    #[sea_orm(column_name = "privateKey")]
    pub private_key: String,
    /// Auto-generated certificate path (unique).
    #[sea_orm(column_name = "certificatePath")]
    pub certificate_path: String,
    /// Whether auto-renew is enabled.
    #[sea_orm(column_name = "autoRenew")]
    pub auto_renew: Option<bool>,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// FK -> server.serverId.
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Mount
// ===========================================================================

/// Database entity for the `mount` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "mount")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "mountId")]
    pub mount_id: String,
    /// Mount type (bind / volume / file).
    #[sea_orm(column_type = "Text")]
    pub r#type: String,
    /// Host path (for bind mounts).
    #[sea_orm(column_name = "hostPath")]
    pub host_path: Option<String>,
    /// Volume name (for named volumes).
    #[sea_orm(column_name = "volumeName")]
    pub volume_name: Option<String>,
    /// File path (for file mounts).
    #[sea_orm(column_name = "filePath")]
    pub file_path: Option<String>,
    /// File content (for file mounts).
    pub content: Option<String>,
    /// Service type (application, postgres, redis, etc.).
    #[sea_orm(column_name = "serviceType")]
    pub service_type: String,
    /// Mount path inside the container.
    #[sea_orm(column_name = "mountPath")]
    pub mount_path: String,
    /// FK -> application.applicationId.
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    /// FK -> compose.composeId.
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    /// FK -> libsql.libsqlId.
    #[sea_orm(column_name = "libsqlId")]
    pub libsql_id: Option<String>,
    /// FK -> mariadb.mariadbId.
    #[sea_orm(column_name = "mariadbId")]
    pub mariadb_id: Option<String>,
    /// FK -> mongo.mongoId.
    #[sea_orm(column_name = "mongoId")]
    pub mongo_id: Option<String>,
    /// FK -> mysql.mysqlId.
    #[sea_orm(column_name = "mysqlId")]
    pub mysql_id: Option<String>,
    /// FK -> postgres.postgresId.
    #[sea_orm(column_name = "postgresId")]
    pub postgres_id: Option<String>,
    /// FK -> redis.redisId.
    #[sea_orm(column_name = "redisId")]
    pub redis_id: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Destination (S3 backup destination)
// ===========================================================================

/// Database entity for the `destination` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "destination")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "destinationId")]
    pub destination_id: String,
    /// Destination display name.
    pub name: String,
    /// Storage provider.
    pub provider: Option<String>,
    /// S3 access key.
    #[sea_orm(column_name = "accessKey")]
    pub access_key: String,
    /// S3 secret access key.
    #[sea_orm(column_name = "secretAccessKey")]
    pub secret_access_key: String,
    /// S3 bucket name.
    pub bucket: String,
    /// S3 region.
    pub region: String,
    /// S3 endpoint.
    pub endpoint: String,
    /// Additional CLI flags.
    #[sea_orm(column_name = "additionalFlags")]
    pub additional_flags: Option<Json>,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTime,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Registry
// ===========================================================================

/// Database entity for the `registry` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "registry")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "registryId")]
    pub registry_id: String,
    /// Registry display name.
    #[sea_orm(column_name = "registryName")]
    pub registry_name: String,
    /// Image prefix.
    #[sea_orm(column_name = "imagePrefix")]
    pub image_prefix: Option<String>,
    /// Registry username.
    pub username: String,
    /// Registry password.
    pub password: String,
    /// Registry URL.
    #[sea_orm(column_name = "registryUrl")]
    pub registry_url: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// Registry type (self_hosted / cloud).
    #[sea_orm(column_name = "registryType")]
    pub registry_type: String,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// SSH Key
// ===========================================================================

/// Database entity for the `ssh-key` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "ssh-key")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "sshKeyId")]
    pub ssh_key_id: String,
    /// Private key content.
    #[sea_orm(column_name = "privateKey")]
    pub private_key: String,
    /// Public key content.
    #[sea_orm(column_name = "publicKey")]
    pub public_key: String,
    /// SSH key display name.
    pub name: String,
    /// Description.
    pub description: Option<String>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// Last used timestamp.
    #[sea_orm(column_name = "lastUsedAt")]
    pub last_used_at: Option<String>,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Git Provider
// ===========================================================================

/// Database entity for the `git_provider` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "git_provider")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "gitProviderId")]
    pub git_provider_id: String,
    /// Provider display name.
    pub name: String,
    /// Provider type (github, gitlab, bitbucket, gitea).
    #[sea_orm(column_name = "providerType")]
    pub provider_type: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    /// FK -> user.id.
    #[sea_orm(column_name = "userId")]
    pub user_id: String,
    /// Whether shared with the organization.
    #[sea_orm(column_name = "sharedWithOrganization")]
    pub shared_with_organization: bool,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Notification
// ===========================================================================

/// Database entity for the `notification` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "notification")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "notificationId")]
    pub notification_id: String,
    /// Notification display name.
    pub name: String,
    /// Notify on app deploy.
    #[sea_orm(column_name = "appDeploy")]
    pub app_deploy: bool,
    /// Notify on app build error.
    #[sea_orm(column_name = "appBuildError")]
    pub app_build_error: bool,
    /// Notify on database backup.
    #[sea_orm(column_name = "databaseBackup")]
    pub database_backup: bool,
    /// Notify on volume backup.
    #[sea_orm(column_name = "volumeBackup")]
    pub volume_backup: bool,
    /// Notify on dokploy restart.
    #[sea_orm(column_name = "dokployRestart")]
    pub dokploy_restart: bool,
    /// Notify on dokploy backup.
    #[sea_orm(column_name = "dokployBackup")]
    pub dokploy_backup: bool,
    /// Notify on docker cleanup.
    #[sea_orm(column_name = "dockerCleanup")]
    pub docker_cleanup: bool,
    /// Notify on server threshold.
    #[sea_orm(column_name = "serverThreshold")]
    pub server_threshold: bool,
    /// Notification type.
    #[sea_orm(column_name = "notificationType")]
    pub notification_type: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// FK -> slack.slackId.
    #[sea_orm(column_name = "slackId")]
    pub slack_id: Option<String>,
    /// FK -> telegram.telegramId.
    #[sea_orm(column_name = "telegramId")]
    pub telegram_id: Option<String>,
    /// FK -> discord.discordId.
    #[sea_orm(column_name = "discordId")]
    pub discord_id: Option<String>,
    /// FK -> email.emailId.
    #[sea_orm(column_name = "emailId")]
    pub email_id: Option<String>,
    /// FK -> resend.resendId.
    #[sea_orm(column_name = "resendId")]
    pub resend_id: Option<String>,
    /// FK -> gotify.gotifyId.
    #[sea_orm(column_name = "gotifyId")]
    pub gotify_id: Option<String>,
    /// FK -> ntfy.ntfyId.
    #[sea_orm(column_name = "ntfyId")]
    pub ntfy_id: Option<String>,
    /// FK -> mattermost.mattermostId.
    #[sea_orm(column_name = "mattermostId")]
    pub mattermost_id: Option<String>,
    /// FK -> custom.customId.
    #[sea_orm(column_name = "customId")]
    pub custom_id: Option<String>,
    /// FK -> lark.larkId.
    #[sea_orm(column_name = "larkId")]
    pub lark_id: Option<String>,
    /// FK -> pushover.pushoverId.
    #[sea_orm(column_name = "pushoverId")]
    pub pushover_id: Option<String>,
    /// FK -> teams.teamsId.
    #[sea_orm(column_name = "teamsId")]
    pub teams_id: Option<String>,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Backup
// ===========================================================================

/// Database entity for the `backup` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "backup")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "backupId")]
    pub backup_id: String,
    /// Generated unique app name.
    #[sea_orm(column_name = "appName")]
    pub app_name: String,
    /// Cron schedule.
    pub schedule: String,
    /// Whether the backup is enabled.
    pub enabled: Option<bool>,
    /// Database name.
    pub database: String,
    /// Backup prefix.
    pub prefix: String,
    /// Service name.
    #[sea_orm(column_name = "serviceName")]
    pub service_name: Option<String>,
    /// FK -> destination.destinationId.
    #[sea_orm(column_name = "destinationId")]
    pub destination_id: String,
    /// Number of backups to keep.
    #[sea_orm(column_name = "keepLatestCount")]
    pub keep_latest_count: Option<i32>,
    /// Backup type (database / compose).
    #[sea_orm(column_name = "backupType")]
    pub backup_type: String,
    /// Database type.
    #[sea_orm(column_name = "databaseType")]
    pub database_type: String,
    /// FK -> compose.composeId.
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    /// FK -> postgres.postgresId.
    #[sea_orm(column_name = "postgresId")]
    pub postgres_id: Option<String>,
    /// FK -> mariadb.mariadbId.
    #[sea_orm(column_name = "mariadbId")]
    pub mariadb_id: Option<String>,
    /// FK -> mysql.mysqlId.
    #[sea_orm(column_name = "mysqlId")]
    pub mysql_id: Option<String>,
    /// FK -> mongo.mongoId.
    #[sea_orm(column_name = "mongoId")]
    pub mongo_id: Option<String>,
    /// FK -> libsql.libsqlId.
    #[sea_orm(column_name = "libsqlId")]
    pub libsql_id: Option<String>,
    /// FK -> user.id.
    #[sea_orm(column_name = "userId")]
    pub user_id: Option<String>,
    /// Backup metadata.
    pub metadata: Option<Json>,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Schedule
// ===========================================================================

/// Database entity for the `schedule` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "schedule")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false, column_name = "scheduleId")]
    pub schedule_id: String,
    /// Schedule display name.
    pub name: String,
    /// Description.
    pub description: Option<String>,
    /// Cron expression.
    #[sea_orm(column_name = "cronExpression")]
    pub cron_expression: String,
    /// Generated unique app name.
    #[sea_orm(column_name = "appName")]
    pub app_name: String,
    /// Docker service name.
    #[sea_orm(column_name = "serviceName")]
    pub service_name: Option<String>,
    /// Shell type (bash / sh).
    #[sea_orm(column_name = "shellType")]
    pub shell_type: String,
    /// Schedule type (application / compose / server / dokploy-server).
    #[sea_orm(column_name = "scheduleType")]
    pub schedule_type: String,
    /// Command to execute.
    pub command: String,
    /// Script content.
    pub script: Option<String>,
    /// FK -> application.applicationId.
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    /// FK -> compose.composeId.
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    /// FK -> server.serverId.
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    /// FK -> user.id.
    #[sea_orm(column_name = "userId")]
    pub user_id: Option<String>,
    /// Whether the schedule is enabled.
    pub enabled: bool,
    /// Timezone.
    pub timezone: Option<String>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
}

impl ActiveModelBehavior for ActiveModel {}

// ===========================================================================
// Audit Log
// ===========================================================================

/// Database entity for the `audit_log` table.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "audit_log")]
pub struct Model {
    /// Primary key (ULID text).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// FK -> organization.id.
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: Option<String>,
    /// FK -> user.id.
    #[sea_orm(column_name = "userId")]
    pub user_id: Option<String>,
    /// Email of the acting user.
    #[sea_orm(column_name = "userEmail")]
    pub user_email: String,
    /// Role of the acting user.
    #[sea_orm(column_name = "userRole")]
    pub user_role: String,
    /// Action performed.
    pub action: String,
    /// Resource type.
    #[sea_orm(column_name = "resourceType")]
    pub resource_type: String,
    /// Resource ID.
    #[sea_orm(column_name = "resourceId")]
    pub resource_id: Option<String>,
    /// Resource display name.
    #[sea_orm(column_name = "resourceName")]
    pub resource_name: Option<String>,
    /// Additional metadata.
    pub metadata: Option<String>,
    /// Creation timestamp.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTime,
}

impl ActiveModelBehavior for ActiveModel {}
