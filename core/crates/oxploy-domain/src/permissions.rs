//! Permission types for Role-Based Access Control (RBAC).
//!
//! Provides [`Action`], [`ResourceType`], and [`Permission`] types that
//! compose into a [`PermissionSet`] for checking access control.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::DomainError;

// ---------------------------------------------------------------------------
// Action
// ---------------------------------------------------------------------------

/// Actions that can be performed on a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Action {
    /// Create a new resource.
    Create,
    /// Read / view a resource.
    Read,
    /// Update an existing resource.
    Update,
    /// Delete a resource.
    Delete,
    /// Execute / trigger an operation (e.g., deploy, rebuild).
    Execute,
    /// Admin-level action (manage settings, users, etc.).
    Admin,
}

impl Action {
    /// All possible actions.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[Self::Create, Self::Read, Self::Update, Self::Delete, Self::Execute, Self::Admin]
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create => write!(f, "create"),
            Self::Read => write!(f, "read"),
            Self::Update => write!(f, "update"),
            Self::Delete => write!(f, "delete"),
            Self::Execute => write!(f, "execute"),
            Self::Admin => write!(f, "admin"),
        }
    }
}

impl FromStr for Action {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "create" => Ok(Self::Create),
            "read" => Ok(Self::Read),
            "update" => Ok(Self::Update),
            "delete" => Ok(Self::Delete),
            "execute" => Ok(Self::Execute),
            "admin" => Ok(Self::Admin),
            _ => Err(DomainError::PermissionDenied {
                action: format!("unknown action: {s}"),
                resource_type: "action".to_owned(),
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// ResourceType
// ---------------------------------------------------------------------------

/// Types of resources that permissions can be applied to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ResourceType {
    /// Application service.
    Application,
    /// Compose service.
    Compose,
    /// Project.
    Project,
    /// Environment.
    Environment,
    /// Deployment.
    Deployment,
    /// Remote server.
    Server,
    /// Domain.
    Domain,
    /// Certificate.
    Certificate,
    /// SSH key.
    SshKey,
    /// Container registry.
    Registry,
    /// Git provider.
    GitProvider,
    /// Backup destination.
    Destination,
    /// Notification.
    Notification,
    /// Volume mount.
    Mount,
    /// Published port.
    Port,
    /// Redirect rule.
    Redirect,
    /// Basic auth security entry.
    Security,
    /// Cron schedule.
    Schedule,
    /// Backup.
    Backup,
    /// Volume backup.
    VolumeBackup,
    /// User.
    User,
    /// Organization.
    Organization,
    /// Member / invitation.
    Member,
    /// API key.
    ApiKey,
    /// Platform settings.
    Settings,
    /// Docker resource.
    Docker,
    /// Preview deployment.
    PreviewDeployment,
    /// Database service (Postgres, MySQL, MariaDB, Mongo, LibSQL).
    Database,
    /// Redis service.
    Redis,
    /// Audit log.
    AuditLog,
    /// Custom role.
    CustomRole,
    /// Automation: procedures, scripted actions, schedules, syncs, repos and webhooks (P20).
    Automation,
}

impl ResourceType {
    /// All possible resource types.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::Application,
            Self::Compose,
            Self::Project,
            Self::Environment,
            Self::Deployment,
            Self::Server,
            Self::Domain,
            Self::Certificate,
            Self::SshKey,
            Self::Registry,
            Self::GitProvider,
            Self::Destination,
            Self::Notification,
            Self::Mount,
            Self::Port,
            Self::Redirect,
            Self::Security,
            Self::Schedule,
            Self::Backup,
            Self::VolumeBackup,
            Self::User,
            Self::Organization,
            Self::Member,
            Self::ApiKey,
            Self::Settings,
            Self::Docker,
            Self::PreviewDeployment,
            Self::Database,
            Self::Redis,
            Self::AuditLog,
            Self::CustomRole,
            Self::Automation,
        ]
    }
}

impl fmt::Display for ResourceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Application => write!(f, "application"),
            Self::Compose => write!(f, "compose"),
            Self::Project => write!(f, "project"),
            Self::Environment => write!(f, "environment"),
            Self::Deployment => write!(f, "deployment"),
            Self::Server => write!(f, "server"),
            Self::Domain => write!(f, "domain"),
            Self::Certificate => write!(f, "certificate"),
            Self::SshKey => write!(f, "ssh_key"),
            Self::Registry => write!(f, "registry"),
            Self::GitProvider => write!(f, "git_provider"),
            Self::Destination => write!(f, "destination"),
            Self::Notification => write!(f, "notification"),
            Self::Mount => write!(f, "mount"),
            Self::Port => write!(f, "port"),
            Self::Redirect => write!(f, "redirect"),
            Self::Security => write!(f, "security"),
            Self::Schedule => write!(f, "schedule"),
            Self::Backup => write!(f, "backup"),
            Self::VolumeBackup => write!(f, "volume_backup"),
            Self::User => write!(f, "user"),
            Self::Organization => write!(f, "organization"),
            Self::Member => write!(f, "member"),
            Self::ApiKey => write!(f, "api_key"),
            Self::Settings => write!(f, "settings"),
            Self::Docker => write!(f, "docker"),
            Self::PreviewDeployment => write!(f, "preview_deployment"),
            Self::Database => write!(f, "database"),
            Self::Redis => write!(f, "redis"),
            Self::AuditLog => write!(f, "audit_log"),
            Self::CustomRole => write!(f, "custom_role"),
            Self::Automation => write!(f, "automation"),
        }
    }
}

impl FromStr for ResourceType {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "application" => Ok(Self::Application),
            "compose" => Ok(Self::Compose),
            "project" => Ok(Self::Project),
            "environment" => Ok(Self::Environment),
            "deployment" => Ok(Self::Deployment),
            "server" => Ok(Self::Server),
            "domain" => Ok(Self::Domain),
            "certificate" => Ok(Self::Certificate),
            "ssh_key" => Ok(Self::SshKey),
            "registry" => Ok(Self::Registry),
            "git_provider" => Ok(Self::GitProvider),
            "destination" => Ok(Self::Destination),
            "notification" => Ok(Self::Notification),
            "mount" => Ok(Self::Mount),
            "port" => Ok(Self::Port),
            "redirect" => Ok(Self::Redirect),
            "security" => Ok(Self::Security),
            "schedule" => Ok(Self::Schedule),
            "backup" => Ok(Self::Backup),
            "volume_backup" => Ok(Self::VolumeBackup),
            "user" => Ok(Self::User),
            "organization" => Ok(Self::Organization),
            "member" => Ok(Self::Member),
            "api_key" => Ok(Self::ApiKey),
            "settings" => Ok(Self::Settings),
            "docker" => Ok(Self::Docker),
            "preview_deployment" => Ok(Self::PreviewDeployment),
            "database" => Ok(Self::Database),
            "redis" => Ok(Self::Redis),
            "audit_log" => Ok(Self::AuditLog),
            "custom_role" => Ok(Self::CustomRole),
            "automation" => Ok(Self::Automation),
            _ => Err(DomainError::PermissionDenied {
                action: "parse".to_owned(),
                resource_type: format!("unknown resource type: {s}"),
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// Permission
// ---------------------------------------------------------------------------

/// A single permission granting an action on a resource type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Permission {
    /// The action being permitted.
    pub action: Action,
    /// The resource type the action applies to.
    pub resource_type: ResourceType,
}

impl Permission {
    /// Create a new permission.
    #[must_use]
    pub const fn new(action: Action, resource_type: ResourceType) -> Self {
        Self { action, resource_type }
    }

    /// Check if this permission allows the given action on the given resource.
    #[must_use]
    pub fn allows(&self, action: Action, resource_type: ResourceType) -> bool {
        self.action == action && self.resource_type == resource_type
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.resource_type, self.action)
    }
}

impl FromStr for Permission {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (resource_str, action_str) =
            s.split_once(':').ok_or_else(|| DomainError::PermissionDenied {
                action: "parse".to_owned(),
                resource_type: format!("invalid permission format: {s}"),
            })?;

        let resource_type = ResourceType::from_str(resource_str)?;
        let action = Action::from_str(action_str)?;
        Ok(Self { action, resource_type })
    }
}

// ---------------------------------------------------------------------------
// PermissionSet
// ---------------------------------------------------------------------------

/// A collection of permissions with efficient lookup.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PermissionSet {
    /// The set of granted permissions.
    permissions: HashSet<Permission>,
}

impl PermissionSet {
    /// Create an empty permission set.
    #[must_use]
    pub fn new() -> Self {
        Self { permissions: HashSet::new() }
    }

    /// Create a permission set from an iterator of permissions.
    pub fn from_permissions<I>(iter: I) -> Self
    where
        I: IntoIterator<Item = Permission>,
    {
        Self { permissions: HashSet::from_iter(iter) }
    }

    /// Add a permission to the set.
    pub fn insert(&mut self, permission: Permission) -> bool {
        self.permissions.insert(permission)
    }

    /// Remove a permission from the set.
    pub fn remove(&mut self, permission: &Permission) -> bool {
        self.permissions.remove(permission)
    }

    /// Check if a specific action is allowed on a resource type.
    #[must_use]
    pub fn allows(&self, action: Action, resource_type: ResourceType) -> bool {
        self.permissions.iter().any(|p| p.allows(action, resource_type))
    }

    /// Check if all the given actions are allowed on the given resource type.
    #[must_use]
    pub fn allows_all(&self, actions: &[Action], resource_type: ResourceType) -> bool {
        actions.iter().all(|&action| self.allows(action, resource_type))
    }

    /// Check if any of the given actions is allowed on the given resource type.
    #[must_use]
    pub fn allows_any(&self, actions: &[Action], resource_type: ResourceType) -> bool {
        actions.iter().any(|&action| self.allows(action, resource_type))
    }

    /// Check if all actions are allowed for a resource type (full access).
    #[must_use]
    pub fn has_full_access(&self, resource_type: ResourceType) -> bool {
        Action::all().iter().all(|&action| self.allows(action, resource_type))
    }

    /// Get the number of permissions in the set.
    #[must_use]
    pub fn len(&self) -> usize {
        self.permissions.len()
    }

    /// Check if the set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.permissions.is_empty()
    }

    /// Get an iterator over the permissions.
    pub fn iter(&self) -> impl Iterator<Item = &Permission> {
        self.permissions.iter()
    }

    /// Merge another permission set into this one.
    pub fn merge(&mut self, other: &Self) {
        self.permissions.extend(other.permissions.iter().copied());
    }

    /// Return the intersection of two permission sets.
    ///
    /// Used when scoping an API token to ensure its effective permissions
    /// never exceed its owner's rights (IAM-012).
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        Self { permissions: self.permissions.intersection(&other.permissions).copied().collect() }
    }

    /// Create a permission set that grants all actions on all resources.
    /// Useful for super-admin / owner roles.
    #[must_use]
    pub fn super_admin() -> Self {
        let mut set = Self::new();
        for &resource_type in ResourceType::all() {
            for &action in Action::all() {
                set.insert(Permission::new(action, resource_type));
            }
        }
        set
    }

    /// Create a permission set with read-only access to all resources.
    #[must_use]
    pub fn read_only() -> Self {
        let mut set = Self::new();
        for &resource_type in ResourceType::all() {
            set.insert(Permission::new(Action::Read, resource_type));
        }
        set
    }
}

impl Default for PermissionSet {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Pre-defined role permission sets
// ---------------------------------------------------------------------------

impl PermissionSet {
    /// Permissions for an organization owner (full access).
    #[must_use]
    pub fn owner_role() -> Self {
        Self::super_admin()
    }

    /// Permissions for an organization admin.
    #[must_use]
    pub fn admin_role() -> Self {
        let mut set = Self::new();
        let all_resources = ResourceType::all();

        for &resource in all_resources {
            // Admins can do everything except manage users/organizations
            if resource != ResourceType::User && resource != ResourceType::Organization {
                for &action in Action::all() {
                    set.insert(Permission::new(action, resource));
                }
            } else {
                // Admins can read but not manage users/orgs
                set.insert(Permission::new(Action::Read, resource));
            }
        }

        set
    }

    /// Permissions for a regular member.
    #[must_use]
    pub fn member_role() -> Self {
        let mut set = Self::new();

        // Members can read most things
        for &resource in ResourceType::all() {
            set.insert(Permission::new(Action::Read, resource));
        }

        // Members can create/update applications, compose, and schedules
        for &resource in &[ResourceType::Application, ResourceType::Compose, ResourceType::Schedule]
        {
            set.insert(Permission::new(Action::Create, resource));
            set.insert(Permission::new(Action::Update, resource));
            set.insert(Permission::new(Action::Execute, resource));
        }

        set
    }
}

// ---------------------------------------------------------------------------
// Enterprise resource gating
// ---------------------------------------------------------------------------

/// Resources that are gated behind enterprise features.
///
/// For static roles (`owner`/`admin`/`member`), these permission checks are
/// bypassed. Only enforced when using custom roles with a valid enterprise
/// license.
pub const ENTERPRISE_ONLY_RESOURCES: &[ResourceType] = &[
    ResourceType::VolumeBackup,
    ResourceType::Deployment,
    ResourceType::Server,
    ResourceType::Registry,
    ResourceType::Certificate,
    ResourceType::Backup,
    ResourceType::SshKey,
    ResourceType::AuditLog,
    ResourceType::CustomRole,
];

/// Check if a resource requires an enterprise license for custom roles.
#[must_use]
pub const fn is_enterprise_resource(resource: ResourceType) -> bool {
    matches!(
        resource,
        ResourceType::VolumeBackup
            | ResourceType::Deployment
            | ResourceType::Server
            | ResourceType::Registry
            | ResourceType::Certificate
            | ResourceType::Backup
            | ResourceType::SshKey
            | ResourceType::AuditLog
            | ResourceType::CustomRole
    )
}

/// Check if a permission check should be enforced.
///
/// Returns `true` when access should be **granted**:
/// - The role is a built-in role (`owner`/`admin`/`member`) — always bypass
///   enterprise gating.
/// - The resource is **not** enterprise-gated.
/// - The user has a valid enterprise license.
///
/// Returns `false` when the permission should be **denied** (custom role
/// accessing an enterprise resource without a license).
#[must_use]
pub fn should_enforce_permission(
    role: &str,
    resource: ResourceType,
    has_enterprise_license: bool,
) -> bool {
    // Built-in roles always have access
    if matches!(role, "owner" | "admin" | "member") {
        return true;
    }
    // Non-enterprise resources are always enforced
    if !is_enterprise_resource(resource) {
        return true;
    }
    // Enterprise resources require license
    has_enterprise_license
}

// ---------------------------------------------------------------------------
// AccessTier — environment/project access tiers (IAM-031)
// ---------------------------------------------------------------------------

/// Access tier for an environment or project scope.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AccessTier {
    /// Read-only access (view resources, logs, status).
    Read,
    /// Read + trigger deployments and execute actions.
    Deploy,
    /// Read + deploy + create/update resources.
    Write,
    /// Full access including delete and administrative operations.
    Admin,
}

impl AccessTier {
    /// Whether this tier permits the given [`Action`].
    #[must_use]
    pub const fn allows(&self, action: Action) -> bool {
        match self {
            Self::Read => matches!(action, Action::Read),
            Self::Deploy => matches!(action, Action::Read | Action::Execute),
            Self::Write => {
                matches!(action, Action::Read | Action::Create | Action::Update | Action::Execute)
            }
            Self::Admin => true,
        }
    }
}

impl fmt::Display for AccessTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read => write!(f, "read"),
            Self::Deploy => write!(f, "deploy"),
            Self::Write => write!(f, "write"),
            Self::Admin => write!(f, "admin"),
        }
    }
}

impl FromStr for AccessTier {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "read" => Ok(Self::Read),
            "deploy" => Ok(Self::Deploy),
            "write" => Ok(Self::Write),
            "admin" => Ok(Self::Admin),
            _ => Err(DomainError::PermissionDenied {
                action: format!("unknown access tier: {s}"),
                resource_type: "environment".to_owned(),
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// ResourceAccess — fine-grained scoping of permissions to specific entities
// ---------------------------------------------------------------------------

/// Tracks which specific projects, environments, and services a user can access.
///
/// Used alongside [`PermissionSet`] to enforce scope-limited access — a member
/// may have `Read` permission on `Application`, but only for the services listed
/// in `accessed_services`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResourceAccess {
    /// Projects the principal can access.
    #[serde(default)]
    pub accessed_projects: Vec<crate::id::ProjectId>,
    /// Environments the principal can access.
    #[serde(default)]
    pub accessed_environments: Vec<crate::id::EnvironmentId>,
    /// Services (applications/compose) the principal can access.
    #[serde(default)]
    pub accessed_services: Vec<crate::id::ApplicationId>,
    /// Servers the principal can access (`None` = unrestricted).
    #[serde(default)]
    pub accessed_servers: Option<Vec<String>>,
    /// Git providers the principal can access (`None` = unrestricted).
    #[serde(default)]
    pub accessed_git_providers: Option<Vec<String>>,
    /// Per-environment access tier overrides (`environment_id -> AccessTier`).
    #[serde(default)]
    pub environment_access_tiers: BTreeMap<String, AccessTier>,
    /// When `true`, `accessed_projects` is not restricted (DB column was `NULL`).
    #[serde(default)]
    pub projects_unrestricted: bool,
    /// When `true`, `accessed_environments` is not restricted (DB column was `NULL`).
    #[serde(default)]
    pub environments_unrestricted: bool,
    /// When `true`, `accessed_services` is not restricted (DB column was `NULL`).
    #[serde(default)]
    pub services_unrestricted: bool,
}

impl ResourceAccess {
    /// Whether the principal can access the given project ID.
    #[must_use]
    pub fn allows_project(&self, project_id: &str) -> bool {
        self.projects_unrestricted
            || self.accessed_projects.iter().any(|id| id.to_string() == project_id)
    }

    /// Whether the principal can access the given environment ID.
    #[must_use]
    pub fn allows_environment(&self, environment_id: &str) -> bool {
        self.environments_unrestricted
            || self.accessed_environments.iter().any(|id| id.to_string() == environment_id)
            || self.environment_access_tiers.contains_key(environment_id)
    }

    /// Whether the principal can perform `action` in `environment_id`.
    #[must_use]
    pub fn allows_environment_action(&self, environment_id: &str, action: Action) -> bool {
        if let Some(tier) = self.environment_access_tiers.get(environment_id) {
            return tier.allows(action);
        }
        self.allows_environment(environment_id)
    }

    /// Whether the principal can access the given service (application/compose) ID.
    #[must_use]
    pub fn allows_service(&self, service_id: &str) -> bool {
        self.services_unrestricted
            || self.accessed_services.iter().any(|id| id.to_string() == service_id)
    }

    /// Whether the principal can access the given server ID.
    #[must_use]
    pub fn allows_server(&self, server_id: &str) -> bool {
        self.accessed_servers.as_ref().is_none_or(|ids| ids.iter().any(|id| id == server_id))
    }

    /// Whether the principal can access the given git provider ID.
    #[must_use]
    pub fn allows_git_provider(&self, provider_id: &str) -> bool {
        self.accessed_git_providers
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == provider_id))
    }
}

// ---------------------------------------------------------------------------
// API Token Scopes (IAM-012)
// ---------------------------------------------------------------------------

/// Capability scope attached to an API token (IAM-012, P14.S04).
///
/// Effective token permissions are always intersected with the owning user's
/// live RBAC permissions so a token can never exceed its owner's rights.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
pub enum TokenScope {
    /// Read non-sensitive resources, metadata, and status. Secrets are masked.
    #[serde(rename = "read")]
    Read,
    /// Read resources including unmasked environment variables and secrets.
    #[serde(rename = "read:sensitive")]
    ReadSensitive,
    /// Create, update, delete, and execute operational resources.
    #[serde(rename = "write")]
    Write,
    /// Trigger deployments and lifecycle operations (start/stop/restart/rollback)
    /// without reading environment secrets or modifying resource definitions.
    #[serde(rename = "deploy")]
    Deploy,
    /// Full access up to the owning user's role and permissions.
    #[serde(rename = "root")]
    Root,
}

impl TokenScope {
    /// Every valid token scope in canonical order.
    pub const ALL: [Self; 5] =
        [Self::Read, Self::ReadSensitive, Self::Write, Self::Deploy, Self::Root];

    /// Canonical wire spelling of this scope.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::ReadSensitive => "read:sensitive",
            Self::Write => "write",
            Self::Deploy => "deploy",
            Self::Root => "root",
        }
    }

    /// Maximum permission set that this single scope grants before intersection
    /// with the owning user's live permissions.
    #[must_use]
    pub fn permission_set(self) -> PermissionSet {
        match self {
            Self::Read | Self::ReadSensitive => PermissionSet::read_only(),
            Self::Deploy => {
                let mut set = PermissionSet::new();
                for resource in [
                    ResourceType::Application,
                    ResourceType::Compose,
                    ResourceType::Database,
                    ResourceType::Redis,
                    ResourceType::Deployment,
                    ResourceType::PreviewDeployment,
                ] {
                    set.insert(Permission::new(Action::Read, resource));
                    set.insert(Permission::new(Action::Execute, resource));
                }
                for resource in
                    [ResourceType::Project, ResourceType::Environment, ResourceType::Server]
                {
                    set.insert(Permission::new(Action::Read, resource));
                }
                set
            }
            Self::Write => {
                let mut set = PermissionSet::read_only();
                for &resource in ResourceType::all() {
                    let admin_managed = matches!(
                        resource,
                        ResourceType::User
                            | ResourceType::Organization
                            | ResourceType::Member
                            | ResourceType::ApiKey
                            | ResourceType::CustomRole
                            | ResourceType::AuditLog
                    );
                    if !admin_managed {
                        for action in
                            [Action::Create, Action::Update, Action::Delete, Action::Execute]
                        {
                            set.insert(Permission::new(action, resource));
                        }
                    }
                }
                set
            }
            Self::Root => PermissionSet::super_admin(),
        }
    }
}

impl fmt::Display for TokenScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TokenScope {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "read" => Ok(Self::Read),
            "read:sensitive" => Ok(Self::ReadSensitive),
            "write" => Ok(Self::Write),
            "deploy" => Ok(Self::Deploy),
            "root" => Ok(Self::Root),
            other => Err(DomainError::PermissionDenied {
                action: format!("unknown token scope: {other}"),
                resource_type: "api_key".to_owned(),
            }),
        }
    }
}

/// Canonical, non-empty set of [`TokenScope`] values assigned to an API key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenScopes(Vec<TokenScope>);

impl TokenScopes {
    /// Construct a canonicalized, deduplicated scope set.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::PermissionDenied`] if `scopes` is empty.
    pub fn new(scopes: impl IntoIterator<Item = TokenScope>) -> Result<Self, DomainError> {
        let mut unique: Vec<TokenScope> = scopes.into_iter().collect();
        unique.sort();
        unique.dedup();
        if unique.is_empty() {
            return Err(DomainError::PermissionDenied {
                action: "token must specify at least one scope".to_owned(),
                resource_type: "api_key".to_owned(),
            });
        }
        Ok(Self(unique))
    }

    /// Full-access `root` token scope (used for legacy pre-scope tokens).
    #[must_use]
    pub fn root() -> Self {
        Self(vec![TokenScope::Root])
    }

    /// Least-privilege `read` token scope (default for newly created tokens
    /// when no explicit scope list is provided).
    #[must_use]
    pub fn read_only() -> Self {
        Self(vec![TokenScope::Read])
    }

    /// Parse a stored JSON array of scope strings into [`TokenScopes`].
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::PermissionDenied`] if the value is not a
    /// non-empty array of valid scope names.
    pub fn parse_json(value: &serde_json::Value) -> Result<Self, DomainError> {
        let arr = value.as_array().ok_or_else(|| DomainError::PermissionDenied {
            action: "invalid token scopes: expected JSON array".to_owned(),
            resource_type: "api_key".to_owned(),
        })?;
        let mut scopes = Vec::with_capacity(arr.len());
        for entry in arr {
            let raw = entry.as_str().ok_or_else(|| DomainError::PermissionDenied {
                action: "invalid token scope entry: expected string".to_owned(),
                resource_type: "api_key".to_owned(),
            })?;
            scopes.push(TokenScope::from_str(raw)?);
        }
        Self::new(scopes)
    }

    /// Borrow the canonical slice of scopes.
    #[must_use]
    pub fn as_slice(&self) -> &[TokenScope] {
        &self.0
    }

    /// Consume into the underlying `Vec<TokenScope>`.
    #[must_use]
    pub fn into_vec(self) -> Vec<TokenScope> {
        self.0
    }

    /// Whether this set contains `scope`.
    #[must_use]
    pub fn contains(&self, scope: TokenScope) -> bool {
        self.0.contains(&scope)
    }

    /// Whether this token carries the `root` scope.
    #[must_use]
    pub fn has_root(&self) -> bool {
        self.contains(TokenScope::Root)
    }

    /// Whether responses may include unmasked secrets and environment values.
    #[must_use]
    pub fn can_read_sensitive(&self) -> bool {
        self.has_root() || self.contains(TokenScope::ReadSensitive)
    }

    /// Whether this token permits general read operations.
    #[must_use]
    pub fn allows_read(&self) -> bool {
        !self.0.is_empty()
    }

    /// Whether this token may call environment-variable read endpoints at all
    /// (masked without `read:sensitive`, unmasked with `read:sensitive` or
    /// `root`). A `deploy`-only token cannot read environment endpoints.
    #[must_use]
    pub fn allows_env_read(&self) -> bool {
        self.has_root()
            || self.contains(TokenScope::ReadSensitive)
            || self.contains(TokenScope::Read)
            || self.contains(TokenScope::Write)
    }

    /// Whether this token permits resource write operations (create/update/delete).
    #[must_use]
    pub fn allows_write(&self) -> bool {
        self.has_root() || self.contains(TokenScope::Write)
    }

    /// Whether this token permits deployment and container lifecycle execution.
    #[must_use]
    pub fn allows_deploy(&self) -> bool {
        self.has_root() || self.contains(TokenScope::Write) || self.contains(TokenScope::Deploy)
    }

    /// Union of permissions permitted by all scopes in this set.
    #[must_use]
    pub fn permission_set(&self) -> PermissionSet {
        let mut combined = PermissionSet::new();
        for &scope in &self.0 {
            combined.merge(&scope.permission_set());
        }
        combined
    }

    /// Intersect an owner's permission set with this token's scopes so the
    /// token never exceeds its owner's rights.
    #[must_use]
    pub fn intersect_permissions(&self, owner: &PermissionSet) -> PermissionSet {
        owner.intersect(&self.permission_set())
    }
}

// ---------------------------------------------------------------------------
// Secret masking helpers (IAM-012)
// ---------------------------------------------------------------------------

/// Placeholder replacing secret values when a token lacks `read:sensitive`.
pub const SECRET_MASK: &str = "********";

/// ASCII URL-safe placeholder replacing secret credentials in connection URLs
/// when a token lacks `read:sensitive`.
pub const URL_SECRET_MASK: &str = "REDACTED";

/// Mask the value side of a single `KEY=VALUE` environment line.
///
/// Blank lines, `#` comments, and lines without `=` are returned unchanged.
/// Empty values (`KEY=`) stay empty; non-empty values become `KEY=********`.
#[must_use]
pub fn mask_env_line(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return line.to_owned();
    }
    match line.split_once('=') {
        Some((key, val)) if !val.is_empty() => format!("{key}={SECRET_MASK}"),
        _ => line.to_owned(),
    }
}

/// Mask every `KEY=VALUE` line in a newline-delimited `.env` text block.
#[must_use]
pub fn mask_env_text(env: &str) -> String {
    if env.is_empty() {
        return String::new();
    }
    let had_trailing_newline = env.ends_with('\n');
    let mut masked = env.lines().map(mask_env_line).collect::<Vec<_>>().join("\n");
    if had_trailing_newline {
        masked.push('\n');
    }
    masked
}

/// Mask every `KEY=VALUE` entry in a slice of environment lines.
#[must_use]
pub fn mask_env_lines(lines: &[String]) -> Vec<String> {
    lines.iter().map(|line| mask_env_line(line)).collect()
}

// ---------------------------------------------------------------------------
// API IP allow-list validation & matching (IAM-029)
// ---------------------------------------------------------------------------

/// Maximum number of IP/CIDR entries allowed in the API IP allow-list.
pub const MAX_API_ALLOWED_IPS: usize = 256;

/// Returns `true` when `entry` is a valid IPv4/IPv6 address or CIDR network
/// (`address/prefix`).
#[must_use]
pub fn is_valid_ip_or_cidr(entry: &str) -> bool {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return false;
    }
    match trimmed.split_once('/') {
        None => trimmed.parse::<std::net::IpAddr>().is_ok(),
        Some((addr_str, prefix_str)) => {
            let Ok(addr) = addr_str.parse::<std::net::IpAddr>() else {
                return false;
            };
            let max_bits: u8 = match addr {
                std::net::IpAddr::V4(_) => 32,
                std::net::IpAddr::V6(_) => 128,
            };
            !prefix_str.is_empty()
                && prefix_str.chars().all(|c| c.is_ascii_digit())
                && prefix_str.parse::<u8>().is_ok_and(|bits| bits <= max_bits)
        }
    }
}

/// Validate and normalize a list of IP/CIDR allow-list entries.
///
/// Trims whitespace, deduplicates preserving order, enforces
/// [`MAX_API_ALLOWED_IPS`], and rejects empty or malformed entries.
///
/// # Errors
///
/// Returns an error message naming the offending entry if validation fails.
pub fn validate_ip_allowlist(entries: &[String]) -> Result<Vec<String>, String> {
    if entries.len() > MAX_API_ALLOWED_IPS {
        return Err(format!("allow-list may contain at most {MAX_API_ALLOWED_IPS} entries"));
    }
    let mut normalized = Vec::with_capacity(entries.len());
    for raw in entries {
        let trimmed = raw.trim();
        if !is_valid_ip_or_cidr(trimmed) {
            return Err(format!(
                "invalid IP address or CIDR range: {raw:?} (expected IPv4, IPv6, or address/prefix)"
            ));
        }
        let owned = trimmed.to_owned();
        if !normalized.contains(&owned) {
            normalized.push(owned);
        }
    }
    Ok(normalized)
}

/// Returns `true` when `ip` is permitted by `allow_list`.
///
/// - An empty `allow_list` permits every address.
/// - `"0.0.0.0"` acts as a wildcard permitting every address (Coolify
///   convention).
/// - Single IP entries match exact canonical addresses (IPv4-mapped IPv6
///   addresses like `::ffff:127.0.0.1` are canonicalized to `127.0.0.1`).
/// - CIDR entries (`address/prefix`) match any address sharing the first
///   `prefix` bits.
/// - Malformed entries never match (fail-closed).
#[must_use]
pub fn is_ip_in_allowlist(allow_list: &[String], ip: std::net::IpAddr) -> bool {
    if allow_list.is_empty() {
        return true;
    }
    let ip = ip.to_canonical();
    allow_list.iter().any(|entry| {
        let trimmed = entry.trim();
        if trimmed == "0.0.0.0" {
            return true;
        }
        match trimmed.split_once('/') {
            Some((addr_str, prefix_str)) => {
                let (Ok(network), Ok(prefix)) =
                    (addr_str.parse::<std::net::IpAddr>(), prefix_str.parse::<u32>())
                else {
                    return false;
                };
                ip_in_cidr(ip, network.to_canonical(), prefix)
            }
            None => trimmed
                .parse::<std::net::IpAddr>()
                .is_ok_and(|allowed| ip == allowed.to_canonical()),
        }
    })
}

fn ip_in_cidr(ip: std::net::IpAddr, network: std::net::IpAddr, prefix: u32) -> bool {
    match (ip, network) {
        (std::net::IpAddr::V4(ip), std::net::IpAddr::V4(network)) if prefix <= 32 => {
            prefix == 0 || (u32::from(ip) >> (32 - prefix)) == (u32::from(network) >> (32 - prefix))
        }
        (std::net::IpAddr::V6(ip), std::net::IpAddr::V6(network)) if prefix <= 128 => {
            prefix == 0
                || (u128::from(ip) >> (128 - prefix)) == (u128::from(network) >> (128 - prefix))
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_action_display() {
        assert_eq!(Action::Create.to_string(), "create");
        assert_eq!(Action::Read.to_string(), "read");
    }

    #[test]
    fn test_action_from_str() {
        assert_eq!(Action::from_str("create").unwrap(), Action::Create);
        assert_eq!(Action::from_str("execute").unwrap(), Action::Execute);
        assert!(Action::from_str("invalid").is_err());
    }

    #[test]
    fn test_resource_type_display() {
        assert_eq!(ResourceType::Application.to_string(), "application");
        assert_eq!(ResourceType::SshKey.to_string(), "ssh_key");
    }

    #[test]
    fn test_permission_display() {
        let p = Permission::new(Action::Create, ResourceType::Application);
        assert_eq!(p.to_string(), "application:create");
    }

    #[test]
    fn test_permission_from_str() {
        let p = Permission::from_str("application:create").unwrap();
        assert_eq!(p.action, Action::Create);
        assert_eq!(p.resource_type, ResourceType::Application);
    }

    #[test]
    fn test_permission_allows() {
        let p = Permission::new(Action::Create, ResourceType::Application);
        assert!(p.allows(Action::Create, ResourceType::Application));
        assert!(!p.allows(Action::Delete, ResourceType::Application));
        assert!(!p.allows(Action::Create, ResourceType::Server));
    }

    #[test]
    fn test_permission_set_allows() {
        let set = PermissionSet::from_permissions([
            Permission::new(Action::Create, ResourceType::Application),
            Permission::new(Action::Read, ResourceType::Application),
        ]);

        assert!(set.allows(Action::Create, ResourceType::Application));
        assert!(set.allows(Action::Read, ResourceType::Application));
        assert!(!set.allows(Action::Delete, ResourceType::Application));
    }

    #[test]
    fn test_permission_set_allows_all() {
        let set = PermissionSet::from_permissions([
            Permission::new(Action::Create, ResourceType::Application),
            Permission::new(Action::Read, ResourceType::Application),
            Permission::new(Action::Update, ResourceType::Application),
        ]);

        assert!(set.allows_all(
            &[Action::Create, Action::Read, Action::Update],
            ResourceType::Application
        ));
        assert!(!set.allows_all(&[Action::Create, Action::Delete], ResourceType::Application));
    }

    #[test]
    fn test_super_admin() {
        let set = PermissionSet::super_admin();
        assert!(set.has_full_access(ResourceType::Application));
        assert!(set.has_full_access(ResourceType::Server));
        assert!(set.has_full_access(ResourceType::User));
    }

    #[test]
    fn test_read_only() {
        let set = PermissionSet::read_only();
        assert!(set.allows(Action::Read, ResourceType::Application));
        assert!(!set.allows(Action::Create, ResourceType::Application));
        assert!(!set.allows(Action::Delete, ResourceType::Server));
    }

    #[test]
    fn test_merge() {
        let mut a = PermissionSet::from_permissions([Permission::new(
            Action::Create,
            ResourceType::Application,
        )]);
        let b = PermissionSet::from_permissions([Permission::new(
            Action::Delete,
            ResourceType::Application,
        )]);
        a.merge(&b);
        assert!(a.allows(Action::Create, ResourceType::Application));
        assert!(a.allows(Action::Delete, ResourceType::Application));
    }

    #[test]
    fn test_admin_role() {
        let set = PermissionSet::admin_role();
        assert!(set.has_full_access(ResourceType::Application));
        assert!(set.allows(Action::Read, ResourceType::User));
        assert!(!set.allows(Action::Delete, ResourceType::User));
    }

    #[test]
    fn test_member_role() {
        let set = PermissionSet::member_role();
        assert!(set.allows(Action::Read, ResourceType::Server));
        assert!(set.allows(Action::Create, ResourceType::Application));
        assert!(!set.allows(Action::Create, ResourceType::Server));
    }

    #[test]
    fn test_permission_set_len() {
        let set = PermissionSet::new();
        assert_eq!(set.len(), 0);
        assert!(set.is_empty());
    }

    #[test]
    fn resource_access_default_is_empty() {
        let access = ResourceAccess::default();
        assert_eq!(access.accessed_projects, [] as [crate::id::ProjectId; 0]);
        assert_eq!(access.accessed_environments, [] as [crate::id::EnvironmentId; 0]);
        assert_eq!(access.accessed_services, [] as [crate::id::ApplicationId; 0]);
    }

    #[test]
    fn resource_access_serde_roundtrip() {
        let access = ResourceAccess {
            accessed_projects: vec![crate::id::ProjectId::new()],
            accessed_environments: vec![crate::id::EnvironmentId::new()],
            accessed_services: vec![crate::id::ApplicationId::new()],
            ..Default::default()
        };
        let json = serde_json::to_string(&access).unwrap();
        let back: ResourceAccess = serde_json::from_str(&json).unwrap();
        assert_eq!(back.accessed_projects.len(), 1);
        assert_eq!(back.accessed_environments.len(), 1);
        assert_eq!(back.accessed_services.len(), 1);
    }

    #[test]
    fn test_enterprise_resources_list() {
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::VolumeBackup));
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::Deployment));
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::Server));
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::Registry));
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::Certificate));
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::Backup));
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::SshKey));
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::AuditLog));
        assert!(ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::CustomRole));
        // Non-enterprise resources should NOT be in the list
        assert!(!ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::Application));
        assert!(!ENTERPRISE_ONLY_RESOURCES.contains(&ResourceType::Project));
    }

    #[test]
    fn test_is_enterprise_resource() {
        assert!(is_enterprise_resource(ResourceType::VolumeBackup));
        assert!(is_enterprise_resource(ResourceType::Deployment));
        assert!(is_enterprise_resource(ResourceType::Server));
        assert!(is_enterprise_resource(ResourceType::Registry));
        assert!(is_enterprise_resource(ResourceType::Certificate));
        assert!(is_enterprise_resource(ResourceType::Backup));
        assert!(is_enterprise_resource(ResourceType::SshKey));
        assert!(is_enterprise_resource(ResourceType::AuditLog));
        assert!(is_enterprise_resource(ResourceType::CustomRole));
        assert!(!is_enterprise_resource(ResourceType::Application));
        assert!(!is_enterprise_resource(ResourceType::Compose));
        assert!(!is_enterprise_resource(ResourceType::Project));
        assert!(!is_enterprise_resource(ResourceType::Environment));
        assert!(!is_enterprise_resource(ResourceType::Domain));
    }

    #[test]
    fn test_should_enforce_permission_builtin_roles() {
        // Built-in roles always pass, regardless of enterprise status
        for role in ["owner", "admin", "member"] {
            assert!(should_enforce_permission(role, ResourceType::VolumeBackup, false));
            assert!(should_enforce_permission(role, ResourceType::Deployment, true));
        }
    }

    #[test]
    fn test_should_enforce_permission_custom_role_no_license() {
        // Custom role without license: enterprise resources denied, non-enterprise allowed
        assert!(!should_enforce_permission("custom-dev", ResourceType::VolumeBackup, false));
        assert!(!should_enforce_permission("custom-dev", ResourceType::Deployment, false));
        assert!(!should_enforce_permission("custom-dev", ResourceType::CustomRole, false));
        assert!(should_enforce_permission("custom-dev", ResourceType::Application, false));
        assert!(should_enforce_permission("custom-dev", ResourceType::Compose, false));
    }

    #[test]
    fn test_should_enforce_permission_custom_role_with_license() {
        // Custom role with license: everything allowed
        assert!(should_enforce_permission("custom-dev", ResourceType::VolumeBackup, true));
        assert!(should_enforce_permission("custom-dev", ResourceType::Deployment, true));
        assert!(should_enforce_permission("custom-dev", ResourceType::CustomRole, true));
        assert!(should_enforce_permission("custom-dev", ResourceType::Application, true));
    }

    #[test]
    fn test_custom_role_resource_type_roundtrip() {
        assert_eq!(ResourceType::CustomRole.to_string(), "custom_role");
        assert_eq!(ResourceType::from_str("custom_role").unwrap(), ResourceType::CustomRole);
    }
}
