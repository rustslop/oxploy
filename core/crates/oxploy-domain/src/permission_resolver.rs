//! Permission resolver: combines a user's role with optional custom
//! permissions to answer "can this user perform this action on this
//! resource?".
//!
//! This is a pure, zero-I/O module that lives in `oxploy-domain` so it can
//! be tested without a database. The [`PermissionResolver`] struct is the
//! single entry-point for all authorization queries.

#![deny(unsafe_code)]

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::permissions::{Action, Permission, PermissionSet, ResourceType};

// ---------------------------------------------------------------------------
// ResolvedPermissionMap — serializable representation for the API
// ---------------------------------------------------------------------------

/// A serializable map of `"resource_type:action" -> bool` used in the API
/// response for `/users/me/permissions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedPermissionMap {
    /// The resolved role name (`"owner"`, `"admin"`, `"member"`).
    pub role: String,
    /// Whether custom permissions were applied on top of the role defaults.
    pub has_custom_permissions: bool,
    /// Total number of granted permission entries.
    pub granted_count: usize,
    /// Total number of possible permission entries.
    pub total_count: usize,
    /// Flat map from `"resource_type:action"` to `bool`.
    pub permissions: HashMap<String, bool>,
}

// ---------------------------------------------------------------------------
// PermissionResolver
// ---------------------------------------------------------------------------

/// Resolves authorization by combining a role's baseline permission set with
/// an optional set of custom permission grants/denials.
///
/// Resolution order:
/// 1. Start with the role's baseline [`PermissionSet`].
/// 2. If custom permissions are provided, **add** any grants (explicitly
///    allowed actions) that the role does not already include.
/// 3. If custom permissions include explicit denials (see [`CustomPermissionMode`]),
///    those take precedence and can *revoke* a role-default permission.
///
/// The resulting set is cached in `resolved` for fast `can()` lookups.
#[derive(Debug, Clone)]
pub struct PermissionResolver {
    /// The role name used to build the baseline set.
    role: String,
    /// The final, resolved permission set after merging custom permissions.
    resolved: PermissionSet,
}

impl PermissionResolver {
    /// Create a resolver from an explicit [`PermissionSet`].
    ///
    /// Use [`resolve_permissions`] for the role-based factory that also
    /// merges custom permissions.
    #[must_use]
    pub fn new(role: String, resolved: PermissionSet) -> Self {
        Self { role, resolved }
    }

    /// Check whether the resolved permissions allow `action` on `resource_type`.
    #[must_use]
    pub fn can(&self, action: Action, resource_type: ResourceType) -> bool {
        self.resolved.allows(action, resource_type)
    }

    /// The role name that was used to construct this resolver.
    #[must_use]
    pub fn role(&self) -> &str {
        &self.role
    }

    /// Borrow the underlying resolved [`PermissionSet`].
    #[must_use]
    pub fn permission_set(&self) -> &PermissionSet {
        &self.resolved
    }

    /// Convert the resolved permissions into a serializable map suitable for
    /// the `/users/me/permissions` API endpoint.
    #[must_use]
    pub fn to_map(&self) -> ResolvedPermissionMap {
        let mut permissions = HashMap::new();
        let mut granted_count = 0;

        for &resource_type in ResourceType::all() {
            for &action in Action::all() {
                let key = format!("{resource_type}:{action}");
                let allowed = self.resolved.allows(action, resource_type);
                if allowed {
                    granted_count += 1;
                }
                permissions.insert(key, allowed);
            }
        }

        let total_count = permissions.len();

        ResolvedPermissionMap {
            role: self.role.clone(),
            has_custom_permissions: false, // updated by caller if relevant
            granted_count,
            total_count,
            permissions,
        }
    }
}

// ---------------------------------------------------------------------------
// Custom permission mode
// ---------------------------------------------------------------------------

/// How a custom permission entry should be interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomPermissionMode {
    /// Grant this permission (add to the role baseline).
    Grant,
    /// Deny this permission (remove from the role baseline, even if the role
    /// normally allows it).
    Deny,
}

/// A single custom permission entry with its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomPermission {
    /// The action.
    pub action: Action,
    /// The resource type.
    pub resource_type: ResourceType,
    /// Whether this is a grant or a denial.
    pub mode: CustomPermissionMode,
}

impl CustomPermission {
    /// Create a new grant permission.
    #[must_use]
    pub const fn grant(action: Action, resource_type: ResourceType) -> Self {
        Self { action, resource_type, mode: CustomPermissionMode::Grant }
    }

    /// Create a new deny permission.
    #[must_use]
    pub const fn deny(action: Action, resource_type: ResourceType) -> Self {
        Self { action, resource_type, mode: CustomPermissionMode::Deny }
    }
}

// ---------------------------------------------------------------------------
// Role resolution helpers
// ---------------------------------------------------------------------------

/// Resolve a role name string to a [`PermissionSet`].
///
/// Recognized values: `"owner"`, `"admin"`, `"member"`. Anything else
/// falls back to the member permission set.
#[must_use]
fn role_permission_set(role: &str) -> PermissionSet {
    match role {
        "owner" => PermissionSet::owner_role(),
        "admin" => PermissionSet::admin_role(),
        _ => PermissionSet::member_role(),
    }
}

// ---------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------

/// Create a [`PermissionResolver`] by combining a role's baseline permissions
/// with optional custom permission overrides.
///
/// # Arguments
///
/// * `role` - The role name (`"owner"`, `"admin"`, `"member"`).
/// * `custom` - Optional slice of `(Action, ResourceType)` tuples that are
///   treated as **grants** added on top of the role baseline. For full control
///   (grant + deny), use [`resolve_permissions_with_mode`].
///
/// # Examples
///
/// ```
/// use oxploy_domain::permissions::{Action, ResourceType};
/// use oxploy_domain::permission_resolver::resolve_permissions;
///
/// // Owner can do everything.
/// let owner = resolve_permissions("owner", &[]);
/// assert!(owner.can(Action::Delete, ResourceType::Organization));
///
/// // Member cannot delete servers by default, but a custom grant allows it.
/// let member = resolve_permissions(
///     "member",
///     &[(Action::Delete, ResourceType::Server)],
/// );
/// assert!(member.can(Action::Delete, ResourceType::Server));
/// ```
#[must_use]
pub fn resolve_permissions(role: &str, custom: &[(Action, ResourceType)]) -> PermissionResolver {
    let baseline = role_permission_set(role);

    if custom.is_empty() {
        return PermissionResolver::new(role.to_owned(), baseline);
    }

    let mut resolved = baseline;
    for &(action, resource_type) in custom {
        resolved.insert(Permission::new(action, resource_type));
    }

    PermissionResolver::new(role.to_owned(), resolved)
}

/// Create a [`PermissionResolver`] with full grant/deny custom permissions.
///
/// This is the same as [`resolve_permissions`] but accepts
/// [`CustomPermission`] entries that can explicitly *deny* permissions that
/// the role would normally grant.
#[must_use]
pub fn resolve_permissions_with_mode(
    role: &str,
    custom: &[CustomPermission],
) -> PermissionResolver {
    let baseline = role_permission_set(role);

    if custom.is_empty() {
        return PermissionResolver::new(role.to_owned(), baseline);
    }

    let mut resolved = baseline;
    for entry in custom {
        match entry.mode {
            CustomPermissionMode::Grant => {
                resolved.insert(Permission::new(entry.action, entry.resource_type));
            }
            CustomPermissionMode::Deny => {
                resolved.remove(&Permission::new(entry.action, entry.resource_type));
            }
        }
    }

    PermissionResolver::new(role.to_owned(), resolved)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    // -- Role baseline tests ------------------------------------------------

    #[test]
    fn owner_can_do_everything() {
        let resolver = resolve_permissions("owner", &[]);
        for &resource_type in ResourceType::all() {
            for &action in Action::all() {
                assert!(
                    resolver.can(action, resource_type),
                    "owner should be able to {action} on {resource_type}"
                );
            }
        }
    }

    #[test]
    fn admin_cannot_delete_users_or_organizations() {
        let resolver = resolve_permissions("admin", &[]);
        assert!(!resolver.can(Action::Delete, ResourceType::User));
        assert!(!resolver.can(Action::Delete, ResourceType::Organization));
        assert!(!resolver.can(Action::Create, ResourceType::User));
        assert!(!resolver.can(Action::Admin, ResourceType::User));
        assert!(!resolver.can(Action::Admin, ResourceType::Organization));
    }

    #[test]
    fn admin_can_read_users() {
        let resolver = resolve_permissions("admin", &[]);
        assert!(resolver.can(Action::Read, ResourceType::User));
        assert!(resolver.can(Action::Read, ResourceType::Organization));
    }

    #[test]
    fn admin_can_manage_applications() {
        let resolver = resolve_permissions("admin", &[]);
        for &action in Action::all() {
            assert!(
                resolver.can(action, ResourceType::Application),
                "admin should be able to {action} on application"
            );
        }
    }

    #[test]
    fn member_can_read_all() {
        let resolver = resolve_permissions("member", &[]);
        for &resource_type in ResourceType::all() {
            assert!(
                resolver.can(Action::Read, resource_type),
                "member should be able to read {resource_type}"
            );
        }
    }

    #[test]
    fn member_cannot_delete_or_admin_infrastructure() {
        let resolver = resolve_permissions("member", &[]);
        assert!(!resolver.can(Action::Delete, ResourceType::Server));
        assert!(!resolver.can(Action::Execute, ResourceType::Server));
        assert!(!resolver.can(Action::Admin, ResourceType::Server));
        assert!(!resolver.can(Action::Delete, ResourceType::User));
        assert!(!resolver.can(Action::Admin, ResourceType::User));
        assert!(!resolver.can(Action::Delete, ResourceType::Organization));
    }

    #[test]
    fn member_can_create_update_execute_applications() {
        let resolver = resolve_permissions("member", &[]);
        assert!(resolver.can(Action::Create, ResourceType::Application));
        assert!(resolver.can(Action::Update, ResourceType::Application));
        assert!(resolver.can(Action::Execute, ResourceType::Application));
        assert!(!resolver.can(Action::Delete, ResourceType::Application));
    }

    #[test]
    fn member_can_create_update_execute_compose() {
        let resolver = resolve_permissions("member", &[]);
        assert!(resolver.can(Action::Create, ResourceType::Compose));
        assert!(resolver.can(Action::Update, ResourceType::Compose));
        assert!(resolver.can(Action::Execute, ResourceType::Compose));
    }

    #[test]
    fn member_can_create_update_execute_schedules() {
        let resolver = resolve_permissions("member", &[]);
        assert!(resolver.can(Action::Create, ResourceType::Schedule));
        assert!(resolver.can(Action::Update, ResourceType::Schedule));
        assert!(resolver.can(Action::Execute, ResourceType::Schedule));
    }

    #[test]
    fn unknown_role_falls_back_to_member() {
        let resolver = resolve_permissions("unknown_role", &[]);
        // Same restrictions as member
        assert!(resolver.can(Action::Read, ResourceType::Application));
        assert!(!resolver.can(Action::Delete, ResourceType::Server));
    }

    // -- Custom permission tests --------------------------------------------

    #[test]
    fn custom_grant_adds_to_member_baseline() {
        let resolver = resolve_permissions(
            "member",
            &[(Action::Delete, ResourceType::Server)],
        );
        assert!(resolver.can(Action::Delete, ResourceType::Server));
    }

    #[test]
    fn custom_grant_does_not_remove_existing() {
        let resolver = resolve_permissions(
            "member",
            &[(Action::Delete, ResourceType::Application)],
        );
        // Member already can read applications; adding delete should not remove read
        assert!(resolver.can(Action::Read, ResourceType::Application));
        assert!(resolver.can(Action::Delete, ResourceType::Application));
    }

    #[test]
    fn multiple_custom_grants() {
        let resolver = resolve_permissions(
            "member",
            &[
                (Action::Delete, ResourceType::Server),
                (Action::Admin, ResourceType::Settings),
            ],
        );
        assert!(resolver.can(Action::Delete, ResourceType::Server));
        assert!(resolver.can(Action::Admin, ResourceType::Settings));
    }

    #[test]
    fn empty_custom_is_same_as_role() {
        let without_custom = resolve_permissions("member", &[]);
        let with_empty_custom = resolve_permissions("member", &[]);

        for &resource_type in ResourceType::all() {
            for &action in Action::all() {
                assert_eq!(
                    without_custom.can(action, resource_type),
                    with_empty_custom.can(action, resource_type),
                    "empty custom should be identical to role-only"
                );
            }
        }
    }

    // -- Custom permission mode tests (grant + deny) ------------------------

    #[test]
    fn deny_revokes_role_default() {
        let resolver = resolve_permissions_with_mode(
            "admin",
            &[CustomPermission::deny(Action::Delete, ResourceType::Application)],
        );
        // Admin normally can delete applications, but explicit deny revokes it
        assert!(!resolver.can(Action::Delete, ResourceType::Application));
        // Admin should still be able to read applications
        assert!(resolver.can(Action::Read, ResourceType::Application));
    }

    #[test]
    fn grant_then_deny_results_in_deny() {
        let resolver = resolve_permissions_with_mode(
            "member",
            &[
                CustomPermission::grant(Action::Delete, ResourceType::Server),
                CustomPermission::deny(Action::Delete, ResourceType::Server),
            ],
        );
        // Member doesn't have delete by default, grant adds it, deny removes it
        assert!(!resolver.can(Action::Delete, ResourceType::Server));
    }

    #[test]
    fn deny_on_owner_revokes_permission() {
        let resolver = resolve_permissions_with_mode(
            "owner",
            &[CustomPermission::deny(Action::Delete, ResourceType::Organization)],
        );
        // Owner normally can do everything, but explicit deny revokes it
        assert!(!resolver.can(Action::Delete, ResourceType::Organization));
        // Owner should still be able to do everything else
        assert!(resolver.can(Action::Create, ResourceType::Organization));
        assert!(resolver.can(Action::Delete, ResourceType::Application));
    }

    #[test]
    fn mixed_grant_and_deny() {
        let resolver = resolve_permissions_with_mode(
            "member",
            &[
                CustomPermission::grant(Action::Delete, ResourceType::Server),
                CustomPermission::deny(Action::Read, ResourceType::Settings),
            ],
        );
        assert!(resolver.can(Action::Delete, ResourceType::Server));
        assert!(!resolver.can(Action::Read, ResourceType::Settings));
    }

    // -- Role accessor tests ------------------------------------------------

    #[test]
    fn resolver_reports_role() {
        let owner = resolve_permissions("owner", &[]);
        assert_eq!(owner.role(), "owner");

        let admin = resolve_permissions("admin", &[]);
        assert_eq!(admin.role(), "admin");

        let member = resolve_permissions("member", &[]);
        assert_eq!(member.role(), "member");
    }

    // -- to_map tests -------------------------------------------------------

    #[test]
    fn to_map_includes_all_resource_action_combinations() {
        let resolver = resolve_permissions("owner", &[]);
        let map = resolver.to_map();

        let expected_keys = ResourceType::all().len() * Action::all().len();
        assert_eq!(map.total_count, expected_keys);
        assert_eq!(map.permissions.len(), expected_keys);
        assert_eq!(map.granted_count, expected_keys); // owner gets everything
    }

    #[test]
    fn to_map_reflects_resolved_permissions() {
        let resolver = resolve_permissions("member", &[]);
        let map = resolver.to_map();

        // Member can read applications
        assert_eq!(
            map.permissions.get("application:read"),
            Some(&true)
        );
        // Member cannot delete servers
        assert_eq!(
            map.permissions.get("server:delete"),
            Some(&false)
        );
    }

    #[test]
    fn to_map_custom_grants_are_reflected() {
        let resolver = resolve_permissions(
            "member",
            &[(Action::Delete, ResourceType::Server)],
        );
        let map = resolver.to_map();

        assert_eq!(
            map.permissions.get("server:delete"),
            Some(&true)
        );
    }

    #[test]
    fn to_map_role_name_matches() {
        let resolver = resolve_permissions("admin", &[]);
        let map = resolver.to_map();
        assert_eq!(map.role, "admin");
    }
}
