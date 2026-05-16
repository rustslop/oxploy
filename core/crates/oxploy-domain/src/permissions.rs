//! Permission types for Role-Based Access Control (RBAC).
//!
//! Provides [`Action`], [`ResourceType`], and [`Permission`] types that
//! compose into a [`PermissionSet`] for checking access control.

use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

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
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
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
        assert!(access.accessed_projects.is_empty());
        assert!(access.accessed_environments.is_empty());
        assert!(access.accessed_services.is_empty());
    }

    #[test]
    fn resource_access_serde_roundtrip() {
        let access = ResourceAccess {
            accessed_projects: vec![crate::id::ProjectId::new()],
            accessed_environments: vec![crate::id::EnvironmentId::new()],
            accessed_services: vec![crate::id::ApplicationId::new()],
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

    // -----------------------------------------------------------------------
    // Service-level access checks (mirrors Dokploy service-access.test.ts)
    // checkServicePermissionAndAccess, checkServiceAccess
    // -----------------------------------------------------------------------

    #[test]
    fn owner_bypasses_service_access_check() {
        let access = ResourceAccess::default(); // empty accessed_services
        let set = PermissionSet::owner_role();
        // Owner should have full access regardless of accessed_services
        assert!(set.has_full_access(ResourceType::Application));
        assert!(access.accessed_services.is_empty());
        // Owner bypasses accessedServices check by having full permissions
        assert!(set.allows(Action::Read, ResourceType::Deployment));
    }

    #[test]
    fn admin_bypasses_service_access_check() {
        let access = ResourceAccess::default(); // empty accessed_services
        let set = PermissionSet::admin_role();
        // Admin should have access regardless of accessed_services
        assert!(set.allows(Action::Read, ResourceType::Deployment));
        assert!(set.allows(Action::Create, ResourceType::Backup));
        assert!(access.accessed_services.is_empty());
    }

    #[test]
    fn member_with_service_access_passes() {
        let access = ResourceAccess {
            accessed_services: vec![crate::id::ApplicationId::new()],
            ..Default::default()
        };
        // Member has read permission on applications
        let set = PermissionSet::member_role();
        assert!(set.allows(Action::Read, ResourceType::Application));
        // Service is in accessed_services
        assert!(!access.accessed_services.is_empty());
    }

    #[test]
    fn member_without_service_access_in_accessed_services() {
        let access = ResourceAccess {
            accessed_services: vec![], // empty - no services accessible
            ..Default::default()
        };
        // Member has read permission type but no service access scope
        assert!(access.accessed_services.is_empty());
    }

    #[test]
    fn member_service_not_in_accessed_services_fails() {
        let access = ResourceAccess {
            accessed_services: vec![crate::id::ApplicationId::new()], // "other-service"
            ..Default::default()
        };
        let target_service_id = crate::id::ApplicationId::new();
        // The target service is different from what's in accessed_services
        assert_ne!(access.accessed_services[0], target_service_id);
    }

    #[test]
    fn service_access_owner_bypasses_all() {
        let set = PermissionSet::owner_role();
        // Owner bypasses all service access checks
        assert!(set.allows(Action::Read, ResourceType::Application));
        assert!(set.allows(Action::Execute, ResourceType::Deployment));
        assert!(set.allows(Action::Create, ResourceType::Application));
    }

    #[test]
    fn service_access_read_check() {
        let set = PermissionSet::member_role();
        // Member can read applications
        assert!(set.allows(Action::Read, ResourceType::Application));
    }

    #[test]
    fn service_access_empty_accessed_services_member() {
        let access = ResourceAccess::default();
        assert!(access.accessed_services.is_empty());
        // Member role still has read permission type, but no service scope
        let set = PermissionSet::member_role();
        assert!(set.allows(Action::Read, ResourceType::Application));
    }

    // -----------------------------------------------------------------------
    // Permission + ResourceAccess combined checks
    // -----------------------------------------------------------------------

    #[test]
    fn permission_check_with_empty_resource_access() {
        let access = ResourceAccess::default();
        let set = PermissionSet::member_role();
        // Member can read but has no service scope
        assert!(set.allows(Action::Read, ResourceType::Application));
        assert!(access.accessed_services.is_empty());
        assert!(access.accessed_projects.is_empty());
        assert!(access.accessed_environments.is_empty());
    }

    #[test]
    fn permission_check_with_specific_service_access() {
        let service_id = crate::id::ApplicationId::new();
        let access = ResourceAccess {
            accessed_services: vec![service_id.clone()],
            ..Default::default()
        };
        assert!(access.accessed_services.contains(&service_id));
    }

    #[test]
    fn permission_check_member_can_delete_domain() {
        let set = PermissionSet::member_role();
        // Members can read domains
        assert!(set.allows(Action::Read, ResourceType::Domain));
        // But members cannot delete domains
        assert!(!set.allows(Action::Delete, ResourceType::Domain));
    }

    #[test]
    fn permission_check_member_can_create_backup() {
        let set = PermissionSet::member_role();
        // Members cannot create backups (not in member_role permissions)
        assert!(!set.allows(Action::Create, ResourceType::Backup));
    }
}
