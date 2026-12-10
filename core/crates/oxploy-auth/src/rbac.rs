//! Role-Based Access Control (RBAC) for authorization checks.
//!
//! Provides the [`AuthContext`] struct that carries user identity and permissions
//! through request handling, along with functions for enforcing permission checks.

use oxploy_domain::groups::{Capability, CapabilityResource, CapabilitySet};
use oxploy_domain::id::{OrganizationId, UserId};
use oxploy_domain::permissions::{
    Action, PermissionSet, ResourceAccess, ResourceType, TokenScopes,
};

use crate::error::AuthError;

/// Organization member roles, from least to most privileged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberRole {
    /// Regular member with limited permissions.
    Member,
    /// Admin with broad but not complete permissions.
    Admin,
    /// Owner with full permissions.
    Owner,
}

impl MemberRole {
    /// Get the permission set associated with this role.
    #[must_use]
    pub fn permission_set(&self) -> PermissionSet {
        match self {
            Self::Owner => PermissionSet::owner_role(),
            Self::Admin => PermissionSet::admin_role(),
            Self::Member => PermissionSet::member_role(),
        }
    }

    /// Check if this role has at least the given level of access.
    #[must_use]
    pub const fn has_min_role(&self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Owner, _)
                | (Self::Admin, Self::Admin | Self::Member)
                | (Self::Member, Self::Member)
        )
    }
}

impl std::fmt::Display for MemberRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Member => write!(f, "member"),
            Self::Admin => write!(f, "admin"),
            Self::Owner => write!(f, "owner"),
        }
    }
}

impl std::str::FromStr for MemberRole {
    type Err = AuthError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "member" => Ok(Self::Member),
            "admin" => Ok(Self::Admin),
            "owner" => Ok(Self::Owner),
            _ => Err(AuthError::Internal(format!("unknown role: {s}"))),
        }
    }
}

/// Authentication and authorization context for the current request.
///
/// Carries the authenticated user's identity, their role within an
/// organization, and the resolved permissions for that role.
#[derive(Debug, Clone)]
pub struct AuthContext {
    /// The authenticated user's ID.
    pub user_id: UserId,
    /// The organization the user is acting within.
    pub organization_id: Option<OrganizationId>,
    /// The user's role within the current organization.
    pub member_role: MemberRole,
    /// The resolved permissions for this user's role.
    pub permissions: PermissionSet,
    /// Whether this is an API key authentication (vs session).
    pub is_api_key: bool,
    /// Fine-grained scope limiting which projects/environments/services
    /// the principal can access. `None` means no scope restriction.
    pub resource_access: Option<ResourceAccess>,
    /// Token capability scopes for API key authentication (`None` for browser
    /// sessions, IAM-012).
    pub token_scopes: Option<TokenScopes>,
    /// The owning user's live permissions prior to API token scope
    /// intersection (`None` when `permissions` has not been narrowed by a
    /// token scope).
    pub owner_permissions: Option<PermissionSet>,
    /// The capabilities the principal holds through their groups (IAM-033).
    /// Read on each request; owners and admins have every capability
    /// whatever it holds.
    pub capabilities: CapabilitySet,
    /// Whether the user is a platform admin (`user.role == "admin"`),
    /// instance-wide. Distinct from [`Self::member_role`]: an organization
    /// owner also resolves to `MemberRole::Owner` in their organization, so
    /// [`Self::is_admin`] alone cannot tell a platform admin from someone
    /// who merely owns an organization.
    pub is_platform_admin: bool,
}

impl AuthContext {
    /// Create a new auth context with the given user, role, and permissions.
    #[must_use]
    pub const fn new(user_id: UserId, member_role: MemberRole, permissions: PermissionSet) -> Self {
        Self {
            user_id,
            organization_id: None,
            member_role,
            permissions,
            is_api_key: false,
            resource_access: None,
            token_scopes: None,
            owner_permissions: None,
            capabilities: CapabilitySet::new(),
            is_platform_admin: false,
        }
    }

    /// Create a new auth context with organization context.
    #[must_use]
    pub const fn with_organization(
        user_id: UserId,
        organization_id: OrganizationId,
        member_role: MemberRole,
        permissions: PermissionSet,
    ) -> Self {
        Self {
            user_id,
            organization_id: Some(organization_id),
            member_role,
            permissions,
            is_api_key: false,
            resource_access: None,
            token_scopes: None,
            owner_permissions: None,
            capabilities: CapabilitySet::new(),
            is_platform_admin: false,
        }
    }

    /// Create an auth context for API key authentication.
    #[must_use]
    pub const fn api_key_context(user_id: UserId, permissions: PermissionSet) -> Self {
        Self {
            user_id,
            organization_id: None,
            member_role: MemberRole::Member,
            permissions,
            is_api_key: true,
            resource_access: None,
            token_scopes: None,
            owner_permissions: None,
            capabilities: CapabilitySet::new(),
            is_platform_admin: false,
        }
    }

    /// Create an auth context from a member role, automatically resolving permissions.
    #[must_use]
    pub fn from_role(user_id: UserId, member_role: MemberRole) -> Self {
        let permissions = member_role.permission_set();
        Self {
            user_id,
            organization_id: None,
            member_role,
            permissions,
            is_api_key: false,
            resource_access: None,
            token_scopes: None,
            owner_permissions: None,
            capabilities: CapabilitySet::new(),
            is_platform_admin: false,
        }
    }

    /// Narrow this context by an API token's [`TokenScopes`], intersecting
    /// `permissions` with the scope set while preserving `owner_permissions`
    /// so the token can never exceed its owner's rights (IAM-012).
    #[must_use]
    pub fn with_token_scopes(mut self, scopes: TokenScopes) -> Self {
        let owner = self.owner_permissions.take().unwrap_or(self.permissions);
        let effective = scopes.intersect_permissions(&owner);
        self.permissions = effective;
        self.owner_permissions = Some(owner);
        self.token_scopes = Some(scopes);
        self
    }

    /// Check if the effective principal (owner intersected with any token
    /// scopes) has a specific permission.
    #[must_use]
    pub fn has_permission(&self, action: Action, resource_type: ResourceType) -> bool {
        self.permissions.allows(action, resource_type)
    }

    /// Check if the owning user (before token-scope narrowing) has a specific
    /// permission.
    #[must_use]
    pub fn owner_has_permission(&self, action: Action, resource_type: ResourceType) -> bool {
        self.owner_permissions.as_ref().unwrap_or(&self.permissions).allows(action, resource_type)
    }

    /// Whether responses may include unmasked secrets and environment values.
    /// Always `true` for session auth; requires `read:sensitive` or `root`
    /// for API tokens.
    #[must_use]
    pub fn can_read_sensitive(&self) -> bool {
        self.token_scopes.as_ref().is_none_or(TokenScopes::can_read_sensitive)
    }

    /// Whether the credential is allowed to perform root/admin-only actions
    /// (always `true` for sessions; requires `root` scope for API tokens).
    #[must_use]
    pub fn token_allows_root(&self) -> bool {
        self.token_scopes.as_ref().is_none_or(TokenScopes::has_root)
    }

    /// Whether the credential is allowed to read resources (always `true` for
    /// sessions and any non-empty token scope set).
    #[must_use]
    pub fn token_allows_read(&self) -> bool {
        self.token_scopes.as_ref().is_none_or(TokenScopes::allows_read)
    }

    /// Whether the principal may use `capability` on `resource` (IAM-033).
    /// Owners and admins may always; a member needs a group that grants it.
    #[must_use]
    pub fn has_capability(&self, resource: CapabilityResource, capability: Capability) -> bool {
        self.is_admin() || self.capabilities.has(resource, capability)
    }

    /// Check if the user has admin or higher role.
    #[must_use]
    pub const fn is_admin(&self) -> bool {
        self.member_role.has_min_role(MemberRole::Admin)
    }

    /// Whether the user is a platform admin, instance-wide.
    ///
    /// Unlike [`Self::is_admin`], an organization owner does not qualify:
    /// owning an organization gives `MemberRole::Owner` in that
    /// organization, which is admin-level there but confers nothing in
    /// other organizations.
    #[must_use]
    pub const fn is_platform_admin(&self) -> bool {
        self.is_platform_admin
    }

    /// Check if the user is the owner.
    #[must_use]
    pub fn is_owner(&self) -> bool {
        self.member_role == MemberRole::Owner
    }
}

/// Require a specific permission for the given action and resource.
///
/// Returns `Ok(())` if the permission is granted, or an error if not.
///
/// # Errors
///
/// Returns [`AuthError::PermissionDenied`] if the permission is not granted.
pub fn require_permission(
    ctx: &AuthContext,
    action: Action,
    resource_type: ResourceType,
) -> Result<(), AuthError> {
    if ctx.has_permission(action, resource_type) {
        Ok(())
    } else {
        Err(AuthError::permission_denied(action.to_string(), resource_type.to_string()))
    }
}

/// Require that the authenticated user has admin-level access (and `root`
/// scope when authenticated via an API token).
///
/// Returns `Ok(())` if the user is an admin or owner and any API token carries
/// `root` scope.
///
/// # Errors
///
/// Returns [`AuthError::AdminRequired`] if the user is not an admin or the
/// token lacks `root` scope.
pub fn require_admin(ctx: &AuthContext) -> Result<(), AuthError> {
    if ctx.is_admin() && ctx.token_allows_root() { Ok(()) } else { Err(AuthError::AdminRequired) }
}

/// Require that the authenticated user is the organization owner (and `root`
/// scope when authenticated via an API token).
///
/// Returns `Ok(())` if the user is an owner and any API token carries `root`
/// scope.
///
/// # Errors
///
/// Returns [`AuthError::OwnerRequired`] if the user is not the owner or the
/// token lacks `root` scope.
pub fn require_owner(ctx: &AuthContext) -> Result<(), AuthError> {
    if ctx.is_owner() && ctx.token_allows_root() { Ok(()) } else { Err(AuthError::OwnerRequired) }
}

/// Check if any of the given permissions are satisfied.
///
/// Returns `Ok(())` if at least one permission is granted.
///
/// # Errors
///
/// Returns [`AuthError::PermissionDenied`] if none of the permissions are granted.
pub fn require_any_permission(
    ctx: &AuthContext,
    checks: &[(Action, ResourceType)],
) -> Result<(), AuthError> {
    let granted =
        checks.iter().any(|&(action, resource_type)| ctx.has_permission(action, resource_type));

    if granted {
        Ok(())
    } else if let Some(&(action, resource_type)) = checks.first() {
        Err(AuthError::permission_denied(action.to_string(), resource_type.to_string()))
    } else {
        Err(AuthError::PermissionDenied {
            action: "none".to_owned(),
            resource_type: "none".to_owned(),
        })
    }
}

/// Check that all given permissions are satisfied.
///
/// Returns `Ok(())` if all permissions are granted.
///
/// # Errors
///
/// Returns [`AuthError::PermissionDenied`] if any permission is not granted.
pub fn require_all_permissions(
    ctx: &AuthContext,
    checks: &[(Action, ResourceType)],
) -> Result<(), AuthError> {
    for &(action, resource_type) in checks {
        if !ctx.has_permission(action, resource_type) {
            return Err(AuthError::permission_denied(
                action.to_string(),
                resource_type.to_string(),
            ));
        }
    }
    Ok(())
}

/// Resolve the permission set for a user within an organization.
///
/// Given a user ID and an organization ID, returns the appropriate
/// [`PermissionSet`] for the user's role within that organization.
///
/// In practice, the caller loads the user's membership record from the
/// database to determine their `MemberRole`, then this function maps it to
/// the corresponding permission set. For users without an explicit
/// membership, `MemberRole::Member` is assumed.
#[must_use]
pub fn resolve_permissions(role: MemberRole) -> PermissionSet {
    role.permission_set()
}

/// Resource types that can be scope-limited via [`ResourceAccess`].
pub trait ScopedResource {
    /// Check if this resource instance falls within the given access scope.
    fn is_within_scope(&self, access: &ResourceAccess) -> bool;
}

/// Require a permission and verify the resource falls within the user's scope.
///
/// First checks the [`PermissionSet`] (role-based), then verifies the
/// resource ID is within the [`ResourceAccess`] scope (if present).
/// Owners bypass scope checks entirely.
///
/// # Errors
///
/// - [`AuthError::PermissionDenied`] if the role lacks the permission.
/// - [`AuthError::PermissionDenied`] if the resource is outside scope.
pub fn require_scoped_permission<T: ScopedResource>(
    ctx: &AuthContext,
    action: Action,
    resource_type: ResourceType,
    resource: &T,
) -> Result<(), AuthError> {
    require_permission(ctx, action, resource_type)?;

    if ctx.is_owner() {
        return Ok(());
    }

    if let Some(access) = &ctx.resource_access
        && !resource.is_within_scope(access)
    {
        return Err(AuthError::permission_denied(
            action.to_string(),
            format!("{resource_type} (out of scope)"),
        ));
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::str::FromStr;

    use super::*;

    #[test]
    fn test_member_role_hierarchy() {
        let owner = MemberRole::Owner;
        let admin = MemberRole::Admin;
        let member = MemberRole::Member;

        assert!(owner.has_min_role(MemberRole::Owner));
        assert!(owner.has_min_role(MemberRole::Admin));
        assert!(owner.has_min_role(MemberRole::Member));

        assert!(admin.has_min_role(MemberRole::Admin));
        assert!(admin.has_min_role(MemberRole::Member));
        assert!(!admin.has_min_role(MemberRole::Owner));

        assert!(member.has_min_role(MemberRole::Member));
        assert!(!member.has_min_role(MemberRole::Admin));
        assert!(!member.has_min_role(MemberRole::Owner));
    }

    #[test]
    fn test_member_role_from_str() {
        assert_eq!(MemberRole::from_str("owner").map_err(|e| e.to_string()), Ok(MemberRole::Owner));
        assert_eq!(MemberRole::from_str("admin").map_err(|e| e.to_string()), Ok(MemberRole::Admin));
        assert_eq!(
            MemberRole::from_str("member").map_err(|e| e.to_string()),
            Ok(MemberRole::Member)
        );
        assert!(MemberRole::from_str("unknown").is_err());
    }

    #[test]
    fn test_auth_context_owner() {
        let user_id = UserId::new();
        let ctx = AuthContext::from_role(user_id, MemberRole::Owner);

        assert!(ctx.is_owner());
        assert!(ctx.is_admin());
        assert!(ctx.has_permission(Action::Delete, ResourceType::User));
    }

    #[test]
    fn test_auth_context_admin() {
        let user_id = UserId::new();
        let ctx = AuthContext::from_role(user_id, MemberRole::Admin);

        assert!(!ctx.is_owner());
        assert!(ctx.is_admin());
        // Admin can read users but not delete them
        assert!(ctx.has_permission(Action::Read, ResourceType::User));
        assert!(!ctx.has_permission(Action::Delete, ResourceType::User));
    }

    #[test]
    fn test_auth_context_member() {
        let user_id = UserId::new();
        let ctx = AuthContext::from_role(user_id, MemberRole::Member);

        assert!(!ctx.is_owner());
        assert!(!ctx.is_admin());
        // Member can read applications and create/update them
        assert!(ctx.has_permission(Action::Read, ResourceType::Application));
        assert!(ctx.has_permission(Action::Create, ResourceType::Application));
        assert!(ctx.has_permission(Action::Update, ResourceType::Application));
        // Member cannot delete applications
        assert!(!ctx.has_permission(Action::Delete, ResourceType::Application));
    }

    #[test]
    fn test_require_permission_ok() {
        let ctx = AuthContext::from_role(UserId::new(), MemberRole::Owner);
        let result = require_permission(&ctx, Action::Create, ResourceType::Application);
        assert!(result.is_ok());
    }

    #[test]
    fn test_require_permission_denied() {
        let ctx = AuthContext::from_role(UserId::new(), MemberRole::Member);
        let result = require_permission(&ctx, Action::Delete, ResourceType::User);
        assert!(result.is_err());
        assert!(matches!(result.unwrap_err(), AuthError::PermissionDenied { .. }));
    }

    #[test]
    fn test_require_admin() {
        let owner_ctx = AuthContext::from_role(UserId::new(), MemberRole::Owner);
        let admin_ctx = AuthContext::from_role(UserId::new(), MemberRole::Admin);
        let member_ctx = AuthContext::from_role(UserId::new(), MemberRole::Member);

        assert!(require_admin(&owner_ctx).is_ok());
        assert!(require_admin(&admin_ctx).is_ok());
        assert!(require_admin(&member_ctx).is_err());
    }

    #[test]
    fn test_require_owner() {
        let owner_ctx = AuthContext::from_role(UserId::new(), MemberRole::Owner);
        let admin_ctx = AuthContext::from_role(UserId::new(), MemberRole::Admin);

        assert!(require_owner(&owner_ctx).is_ok());
        assert!(require_owner(&admin_ctx).is_err());
    }

    #[test]
    fn test_require_any_permission() {
        let ctx = AuthContext::from_role(UserId::new(), MemberRole::Member);

        // Member can read applications
        let result = require_any_permission(
            &ctx,
            &[(Action::Delete, ResourceType::User), (Action::Read, ResourceType::Application)],
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_require_all_permissions() {
        let ctx = AuthContext::from_role(UserId::new(), MemberRole::Owner);

        let result = require_all_permissions(
            &ctx,
            &[
                (Action::Create, ResourceType::Application),
                (Action::Delete, ResourceType::Application),
                (Action::Admin, ResourceType::Settings),
            ],
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_require_all_permissions_denied() {
        let ctx = AuthContext::from_role(UserId::new(), MemberRole::Member);

        let result = require_all_permissions(
            &ctx,
            &[(Action::Read, ResourceType::Application), (Action::Delete, ResourceType::User)],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_with_organization() {
        let user_id = UserId::new();
        let org_id = OrganizationId::new();
        let ctx = AuthContext::with_organization(
            user_id,
            org_id.clone(),
            MemberRole::Admin,
            PermissionSet::admin_role(),
        );

        assert_eq!(ctx.organization_id, Some(org_id));
        assert!(ctx.is_admin());
    }

    #[test]
    fn test_api_key_context() {
        let user_id = UserId::new();
        let perms = PermissionSet::member_role();
        let ctx = AuthContext::api_key_context(user_id, perms);

        assert!(ctx.is_api_key);
        assert_eq!(ctx.member_role, MemberRole::Member);
    }

    #[test]
    fn test_scoped_permission_allows_within_scope() {
        use oxploy_domain::id::ApplicationId;

        struct TestApp(ApplicationId);
        impl ScopedResource for TestApp {
            fn is_within_scope(&self, access: &ResourceAccess) -> bool {
                access.accessed_services.contains(&self.0)
            }
        }

        let app_id = ApplicationId::new();
        let mut ctx = AuthContext::from_role(UserId::new(), MemberRole::Member);
        ctx.resource_access =
            Some(ResourceAccess { accessed_services: vec![app_id.clone()], ..Default::default() });

        let result = require_scoped_permission(
            &ctx,
            Action::Read,
            ResourceType::Application,
            &TestApp(app_id),
        );
        assert!(result.is_ok());
    }

    #[test]
    fn test_scoped_permission_denies_outside_scope() {
        use oxploy_domain::id::ApplicationId;

        struct TestApp(ApplicationId);
        impl ScopedResource for TestApp {
            fn is_within_scope(&self, access: &ResourceAccess) -> bool {
                access.accessed_services.contains(&self.0)
            }
        }

        let mut ctx = AuthContext::from_role(UserId::new(), MemberRole::Member);
        ctx.resource_access = Some(ResourceAccess::default());

        let result = require_scoped_permission(
            &ctx,
            Action::Read,
            ResourceType::Application,
            &TestApp(ApplicationId::new()),
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_scoped_permission_owner_bypasses_scope() {
        use oxploy_domain::id::ApplicationId;

        #[allow(dead_code)]
        struct TestApp(ApplicationId);
        impl ScopedResource for TestApp {
            fn is_within_scope(&self, _access: &ResourceAccess) -> bool {
                false
            }
        }

        let mut ctx = AuthContext::from_role(UserId::new(), MemberRole::Owner);
        ctx.resource_access = Some(ResourceAccess::default());

        let result = require_scoped_permission(
            &ctx,
            Action::Read,
            ResourceType::Application,
            &TestApp(ApplicationId::new()),
        );
        assert!(result.is_ok());
    }
}
