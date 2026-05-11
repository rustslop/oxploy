//! RBAC matrix snapshot test (test-parity-matrix A10).
//!
//! Generates the cartesian product of Role × Action × ResourceKind,
//! serializes the allow/deny verdict, and snapshots via insta.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use oxploy_auth::rbac::{AuthContext, MemberRole};
use oxploy_domain::id::UserId;
use oxploy_domain::permissions::{Action, ResourceType};

/// Build the full RBAC matrix: for each role, for each (action, resource) pair,
/// record whether the permission is granted.
fn build_rbac_matrix() -> BTreeMap<String, BTreeMap<String, bool>> {
    let roles = [MemberRole::Owner, MemberRole::Admin, MemberRole::Member];
    let user_id = UserId::new();
    let mut matrix: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();

    for role in &roles {
        let ctx = AuthContext::from_role(user_id.clone(), *role);
        let mut verdicts: BTreeMap<String, bool> = BTreeMap::new();

        for &action in Action::all() {
            for &resource in ResourceType::all() {
                let key = format!("{resource}:{action}");
                verdicts.insert(key, ctx.has_permission(action, resource));
            }
        }

        matrix.insert(role.to_string(), verdicts);
    }

    matrix
}

#[test]
fn test_rbac_matrix_snapshot() {
    let matrix = build_rbac_matrix();
    insta::assert_yaml_snapshot!("rbac_matrix", &matrix);
}

#[test]
fn test_owner_has_full_access() {
    let user_id = UserId::new();
    let ctx = AuthContext::from_role(user_id, MemberRole::Owner);

    for &resource in ResourceType::all() {
        assert!(
            ctx.permissions.has_full_access(resource),
            "owner should have full access to {resource}"
        );
    }
}

#[test]
fn test_admin_cannot_manage_users_or_orgs() {
    let user_id = UserId::new();
    let ctx = AuthContext::from_role(user_id, MemberRole::Admin);

    // Admin can read users/orgs
    assert!(ctx.has_permission(Action::Read, ResourceType::User));
    assert!(ctx.has_permission(Action::Read, ResourceType::Organization));

    // Admin cannot create/update/delete users or orgs
    assert!(!ctx.has_permission(Action::Create, ResourceType::User));
    assert!(!ctx.has_permission(Action::Update, ResourceType::User));
    assert!(!ctx.has_permission(Action::Delete, ResourceType::User));
    assert!(!ctx.has_permission(Action::Admin, ResourceType::User));

    assert!(!ctx.has_permission(Action::Create, ResourceType::Organization));
    assert!(!ctx.has_permission(Action::Delete, ResourceType::Organization));
}

#[test]
fn test_member_read_only_most_resources() {
    let user_id = UserId::new();
    let ctx = AuthContext::from_role(user_id, MemberRole::Member);

    // Members can read everything
    for &resource in ResourceType::all() {
        assert!(
            ctx.has_permission(Action::Read, resource),
            "member should be able to read {resource}"
        );
    }

    // Members can NOT delete anything
    assert!(!ctx.has_permission(Action::Delete, ResourceType::Server));
    assert!(!ctx.has_permission(Action::Delete, ResourceType::User));
    assert!(!ctx.has_permission(Action::Delete, ResourceType::Settings));

    // Members can create/update/execute applications, compose, schedules
    assert!(ctx.has_permission(Action::Create, ResourceType::Application));
    assert!(ctx.has_permission(Action::Update, ResourceType::Application));
    assert!(ctx.has_permission(Action::Execute, ResourceType::Application));
    assert!(ctx.has_permission(Action::Create, ResourceType::Compose));
    assert!(ctx.has_permission(Action::Execute, ResourceType::Schedule));
}

#[test]
fn test_role_hierarchy() {
    let user_id = UserId::new();

    let owner = AuthContext::from_role(user_id.clone(), MemberRole::Owner);
    let admin = AuthContext::from_role(user_id.clone(), MemberRole::Admin);
    let member = AuthContext::from_role(user_id, MemberRole::Member);

    // is_admin checks
    assert!(owner.is_admin());
    assert!(admin.is_admin());
    assert!(!member.is_admin());

    // is_owner checks
    assert!(owner.is_owner());
    assert!(!admin.is_owner());
    assert!(!member.is_owner());
}

#[test]
fn test_api_key_context() {
    let user_id = UserId::new();
    let permissions = oxploy_domain::permissions::PermissionSet::read_only();
    let ctx = AuthContext::api_key_context(user_id.clone(), permissions);

    assert!(ctx.is_api_key);
    assert!(!ctx.is_admin());
    assert_eq!(ctx.member_role, MemberRole::Member);
    assert!(ctx.organization_id.is_none());
}

#[test]
fn test_auth_context_with_organization() {
    let user_id = UserId::new();
    let org_id = oxploy_domain::id::OrganizationId::new();
    let ctx = AuthContext::with_organization(
        user_id,
        org_id.clone(),
        MemberRole::Admin,
        MemberRole::Admin.permission_set(),
    );

    assert!(ctx.organization_id.is_some());
    assert_eq!(ctx.organization_id.as_ref().unwrap(), &org_id);
    assert!(ctx.is_admin());
}
