//! Auth extractors for session cookie and API key authentication.
//!
//! Supports two authentication methods:
//! 1. Session cookie (`__Host-oxploy_session`) — for browser clients
//! 2. API key via `Sec-WebSocket-Protocol: bearer.{key}` or `Authorization: Bearer {key}` — for API clients
//!
//! The [`AuthUser`] extractor carries a full [`AuthContext`] with resolved
//! permissions, enabling per-handler RBAC enforcement.

#![allow(clippy::use_self)]

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::Method;
use axum::http::header::{AUTHORIZATION, COOKIE, SEC_WEBSOCKET_PROTOCOL};
use axum::http::request::Parts;
use oxploy_auth::{
    AuthContext, MemberRole, TokenScopes, extract_session_token, hash_session_token,
};
use oxploy_domain::groups::{Capability, CapabilityResource, CapabilitySet};
use oxploy_domain::permissions::{Action, ResourceType, is_ip_in_allowlist};
use oxploy_domain::step_up::{STEP_UP_HEADER, is_destructive_request};
use oxploy_infra::db::entities::step_up_grant;
use oxploy_infra::db::services::{auth as auth_service, groups as groups_service};
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

use crate::audit;
use crate::error::ApiError;
use crate::key_limit::{self, KeyLimit};
use crate::state::AppState;

/// Authenticated user extracted from session cookie or API key.
///
/// Wraps an [`AuthContext`] carrying the user's resolved permissions.
/// Use [`Self::require_permission()`] to enforce RBAC on handlers.
#[derive(Debug, Clone)]
pub struct AuthUser {
    /// Full authorization context with permissions.
    ctx: AuthContext,
    limit: Option<std::sync::Arc<KeyLimit>>,
}

impl AuthUser {
    #[cfg(test)]
    pub(crate) fn test_token(scope: &str) -> Self {
        Self {
            limit: None,
            ctx: AuthContext {
                user_id: oxploy_domain::id::UserId::new(),
                organization_id: None,
                member_role: MemberRole::Owner,
                permissions: oxploy_domain::permissions::PermissionSet::new(),
                is_api_key: true,
                resource_access: None,
                token_scopes: TokenScopes::parse_json(&serde_json::json!([scope])).ok(),
                owner_permissions: None,
                capabilities: oxploy_domain::groups::CapabilitySet::new(),
                is_platform_admin: false,
            },
        }
    }

    pub(crate) fn key_limit(&self) -> Option<&KeyLimit> {
        self.limit.as_deref()
    }

    /// The authenticated user's ID.
    pub fn user_id(&self) -> String {
        self.ctx.user_id.to_string()
    }

    /// Whether the user has admin-level access.
    pub fn is_admin(&self) -> bool {
        self.ctx.is_admin()
    }

    /// Whether the user is a platform admin, instance-wide.
    ///
    /// Unlike [`Self::is_admin`], owning an organization does not qualify:
    /// that resolves to an admin-level member role in the owned
    /// organization only.
    pub fn is_platform_admin(&self) -> bool {
        self.ctx.is_platform_admin()
    }

    /// The user's role within the organization.
    pub fn member_role(&self) -> MemberRole {
        self.ctx.member_role
    }

    /// Access the underlying [`AuthContext`].
    pub fn auth_context(&self) -> &AuthContext {
        &self.ctx
    }

    /// Require a specific permission for the given action and resource.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] if the permission is not granted.
    pub fn require_permission(
        &self,
        action: Action,
        resource_type: ResourceType,
    ) -> Result<(), ApiError> {
        oxploy_auth::require_permission(&self.ctx, action, resource_type)
            .map_err(|e| ApiError::Forbidden(e.to_string()))
    }

    /// Require that the user has admin-level access (and `root` scope when
    /// authenticated via an API token, IAM-012).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] if the user is not an admin or the API
    /// token lacks `root` scope.
    pub fn require_admin(&self) -> Result<(), ApiError> {
        if !self.ctx.is_admin() {
            return Err(ApiError::Forbidden("admin access required".to_owned()));
        }
        if !self.ctx.token_allows_root() {
            return Err(ApiError::Forbidden(
                "API token requires 'root' scope for admin actions".to_owned(),
            ));
        }
        Ok(())
    }

    /// Require the instance administrator (and `root` scope for an API token):
    /// owning an organization is not enough.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] otherwise.
    pub fn require_platform_admin(&self) -> Result<(), ApiError> {
        if !self.is_platform_admin() {
            return Err(ApiError::Forbidden("instance administrator access required".to_owned()));
        }
        self.require_admin()
    }

    /// Require that the user has admin-level access for read-only admin routes
    /// (allows an admin's read-capable API token while still enforcing owner
    /// admin role).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] if the user is not an admin.
    pub fn require_admin_read(&self) -> Result<(), ApiError> {
        if !self.ctx.is_admin() {
            return Err(ApiError::Forbidden("admin access required".to_owned()));
        }
        if !self.ctx.token_allows_read() {
            return Err(ApiError::Forbidden(
                "API token scope does not permit reading admin settings".to_owned(),
            ));
        }
        Ok(())
    }

    /// Resolve the user's organization ID.
    ///
    /// Checks the auth context first, then falls back to looking up the
    /// user's default membership in the database.
    pub async fn resolve_organization_id(&self, db: &sea_orm::DatabaseConnection) -> String {
        if let Some(ref org_id) = self.ctx.organization_id {
            return org_id.to_string();
        }
        oxploy_infra::db::services::auth::resolve_default_organization_id(db, &self.user_id()).await
    }

    /// Require that the user is the organization owner (and `root` scope when
    /// authenticated via an API token).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] if the user is not the owner or the API
    /// token lacks `root` scope.
    pub fn require_owner(&self) -> Result<(), ApiError> {
        if !self.ctx.is_owner() {
            return Err(ApiError::Forbidden("owner access required".to_owned()));
        }
        if !self.ctx.token_allows_root() {
            return Err(ApiError::Forbidden(
                "API token requires 'root' scope for owner actions".to_owned(),
            ));
        }
        Ok(())
    }

    /// When authenticated with an API key, require the `root` scope.
    ///
    /// Session-authenticated callers pass through untouched.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] for non-`root` API keys.
    pub fn require_root_if_api_key(&self) -> Result<(), ApiError> {
        if self.ctx.token_allows_root() {
            Ok(())
        } else {
            Err(ApiError::Forbidden(
                "API token requires 'root' scope for this operation".to_owned(),
            ))
        }
    }

    /// Whether responses may include unmasked secrets and environment values.
    ///
    /// Always `true` for session cookies; requires `read:sensitive` or `root`
    /// scope for API keys (IAM-012).
    pub fn can_read_sensitive(&self) -> bool {
        self.ctx.can_read_sensitive()
    }

    /// Require permission to read unmasked secrets (always satisfied by
    /// session cookies; requires `read:sensitive` or `root` for API keys).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] when an API key lacks `read:sensitive`
    /// and `root`.
    pub fn require_sensitive_access(&self) -> Result<(), ApiError> {
        if self.can_read_sensitive() {
            Ok(())
        } else {
            Err(ApiError::Forbidden(
                "API token requires 'read:sensitive' or 'root' scope to access secrets".to_owned(),
            ))
        }
    }

    /// Check access to read a resource's environment variables.
    ///
    /// Always checks the owning user's `Action::Update` permission on
    /// `resource_type` first so a token can never exceed its owner's rights.
    /// Returns `Ok(true)` when values should be returned unmasked (session
    /// auth, `read:sensitive`, or `root`), `Ok(false)` when values must be
    /// masked (`read` or `write` tokens without `read:sensitive`), and
    /// `Err(ApiError::Forbidden)` when the token scope forbids reading env
    /// endpoints altogether (e.g. `deploy`-only tokens).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] when the owner lacks permission or the
    /// token scope does not allow reading environment variables.
    pub fn require_env_read_access(&self, resource_type: ResourceType) -> Result<bool, ApiError> {
        if !self.ctx.owner_has_permission(Action::Update, resource_type) {
            return Err(ApiError::Forbidden(format!(
                "permission denied: update on {resource_type}"
            )));
        }
        let Some(ref scopes) = self.ctx.token_scopes else {
            return Ok(true);
        };
        if scopes.can_read_sensitive() {
            return Ok(true);
        }
        if scopes.allows_env_read() {
            return Ok(false);
        }
        Err(ApiError::Forbidden(
            "API token scope does not allow reading environment variables".to_owned(),
        ))
    }

    /// Require `capability` on `resource` (IAM-033): reading logs does not
    /// need a terminal, and a terminal is not given with the logs.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] when no group of the member grants
    /// the capability, or when a terminal is asked of a token that cannot
    /// execute.
    pub fn require_capability(
        &self,
        resource: CapabilityResource,
        capability: Capability,
    ) -> Result<(), ApiError> {
        if !self.ctx.has_capability(resource, capability) {
            return Err(ApiError::Forbidden(format!(
                "capability required: {capability} on {resource}"
            )));
        }
        if capability == Capability::Terminal
            && !self
                .ctx
                .token_scopes
                .as_ref()
                .is_none_or(|scopes| scopes.allows_write() || scopes.allows_deploy())
        {
            return Err(ApiError::Forbidden(
                "API token scope does not permit a terminal".to_owned(),
            ));
        }
        Ok(())
    }

    /// Whether the caller may use `capability` on `resource`.
    pub fn has_capability(&self, resource: CapabilityResource, capability: Capability) -> bool {
        self.ctx.has_capability(resource, capability)
    }

    /// The API token scopes for this request, or `None` for session auth.
    pub fn token_scopes(&self) -> Option<&TokenScopes> {
        self.ctx.token_scopes.as_ref()
    }

    /// The caller's active organization ID, if resolved from membership.
    pub fn organization_id(&self) -> Option<String> {
        self.ctx.organization_id.as_ref().map(ToString::to_string)
    }

    /// Enforce organization isolation: returns `404 Not Found` (not `403`) when
    /// the resource belongs to a different organization than the caller's active
    /// organization.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::NotFound`] on cross-organization access.
    pub fn require_org_match(
        &self,
        resource_org_id: &str,
        resource_label: &str,
    ) -> Result<(), ApiError> {
        let same = match &self.ctx.organization_id {
            Some(caller_org) => caller_org.to_string() == resource_org_id,
            None => self.is_platform_admin(),
        };
        if same { Ok(()) } else { Err(ApiError::NotFound(format!("{resource_label} not found"))) }
    }

    /// Whether the caller's resource scope allows access to `project_id`.
    pub fn can_access_project(&self, project_id: &str) -> bool {
        self.ctx.resource_access.as_ref().is_none_or(|a| a.allows_project(project_id))
    }

    /// Whether the caller's resource scope allows access to `environment_id`.
    pub fn can_access_environment(&self, environment_id: &str) -> bool {
        self.ctx.resource_access.as_ref().is_none_or(|a| a.allows_environment(environment_id))
    }

    /// Whether the caller's resource scope and environment tier allow `action` on `environment_id`.
    pub fn can_access_environment_action(&self, environment_id: &str, action: Action) -> bool {
        self.ctx
            .resource_access
            .as_ref()
            .is_none_or(|a| a.allows_environment_action(environment_id, action))
    }

    /// Require that the caller can perform `action` in `environment_id`.
    ///
    /// Returns `404` when the environment is outside the caller's read scope,
    /// and `403` when the environment is visible but the caller's tier does not
    /// permit `action`.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::NotFound`] or [`ApiError::Forbidden`].
    pub fn require_environment_access(
        &self,
        environment_id: &str,
        action: Action,
    ) -> Result<(), ApiError> {
        if !self.can_access_environment(environment_id) {
            return Err(ApiError::NotFound(format!("environment {environment_id} not found")));
        }
        if !self.can_access_environment_action(environment_id, action) {
            return Err(ApiError::Forbidden(format!(
                "environment access tier does not allow {action}"
            )));
        }
        Ok(())
    }

    /// Whether the caller's resource scope allows access to `service_id`.
    pub fn can_access_service(&self, service_id: &str) -> bool {
        self.ctx.resource_access.as_ref().is_none_or(|a| a.allows_service(service_id))
    }

    /// Whether the caller's resource scope allows access to `server_id`.
    pub fn can_access_server(&self, server_id: &str) -> bool {
        self.ctx.resource_access.as_ref().is_none_or(|a| a.allows_server(server_id))
    }

    /// Whether the caller's resource scope allows access to `provider_id`.
    pub fn can_access_git_provider(&self, provider_id: &str) -> bool {
        self.ctx.resource_access.as_ref().is_none_or(|a| a.allows_git_provider(provider_id))
    }

    /// Enforce organization isolation, project/environment/service scope, and
    /// environment access tier for a service living in `environment_id`.
    ///
    /// # Errors
    ///
    /// Returns `404` on cross-org or out-of-scope access, `403` when the
    /// environment access tier denies `action`.
    pub async fn require_env_and_service_access(
        &self,
        db: &sea_orm::DatabaseConnection,
        environment_id: &str,
        service_id: &str,
        action: Action,
        label: &str,
    ) -> Result<(), ApiError> {
        if let Some(env) =
            oxploy_infra::db::services::core::find_environment_by_id(db, environment_id).await?
            && let Some(project) =
                oxploy_infra::db::services::core::find_project_by_id(db, &env.project_id).await?
        {
            self.require_org_match(&project.organization_id, label)?;
            if !self.can_access_project(&project.project_id) {
                return Err(ApiError::NotFound(format!("{label} not found")));
            }
        }
        self.require_environment_access(environment_id, action)?;
        if !self.can_access_service(service_id) {
            return Err(ApiError::NotFound(format!("{label} not found")));
        }
        Ok(())
    }

    /// Return the set of environment IDs visible to this caller, or `None` when
    /// neither organization scoping nor resource scoping restricts the caller.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError`] on database failure.
    pub async fn allowed_environment_ids(
        &self,
        db: &sea_orm::DatabaseConnection,
    ) -> Result<Option<std::collections::HashSet<String>>, ApiError> {
        use oxploy_infra::db::entities::{environment, project};
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

        if self.ctx.organization_id.is_none() && self.ctx.resource_access.is_none() {
            return Ok(None);
        }

        let projects = if let Some(ref org_id) = self.ctx.organization_id {
            project::Entity::find()
                .filter(project::Column::OrganizationId.eq(org_id.to_string()))
                .all(db)
                .await?
        } else {
            project::Entity::find().all(db).await?
        };

        let project_ids: Vec<String> = projects
            .into_iter()
            .filter(|p| self.can_access_project(&p.project_id))
            .map(|p| p.project_id)
            .collect();

        if project_ids.is_empty() {
            return Ok(Some(std::collections::HashSet::new()));
        }

        let envs = environment::Entity::find()
            .filter(environment::Column::ProjectId.is_in(project_ids))
            .all(db)
            .await?;

        let allowed = envs
            .into_iter()
            .filter(|e| self.can_access_environment(&e.environment_id))
            .map(|e| e.environment_id)
            .collect();
        Ok(Some(allowed))
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let db = state.db.clone();
        async move {
            // Try API key from Sec-WebSocket-Protocol header first (for WebSocket auth)
            if let Some(auth_user) = try_api_key_from_ws_protocol(parts, &db).await? {
                return Ok(auth_user);
            }

            // Try API key from Authorization header
            if let Some(auth_user) = try_api_key_from_auth_header(parts, &db).await? {
                return Ok(auth_user);
            }

            // Try session cookie
            if let Some(auth_user) = try_session_cookie(parts, &db).await? {
                return Ok(auth_user);
            }

            Err(ApiError::Unauthorized)
        }
    }
}

/// Optional authentication — always succeeds but may be `None`.
#[derive(Debug, Clone)]
pub struct MaybeAuthUser(pub Option<AuthUser>);

impl FromRequestParts<AppState> for MaybeAuthUser {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let db = state.db.clone();
        async move {
            let auth_user = async {
                // Try all auth methods, return None if all fail
                if let Some(user) = try_api_key_from_ws_protocol(parts, &db).await.ok().flatten() {
                    return Some(user);
                }
                if let Some(user) = try_api_key_from_auth_header(parts, &db).await.ok().flatten() {
                    return Some(user);
                }
                if let Some(user) = try_session_cookie(parts, &db).await.ok().flatten() {
                    return Some(user);
                }
                None
            };
            Ok(MaybeAuthUser(auth_user.await))
        }
    }
}

/// A CI token from `Authorization: Bearer oxploy_ci_…` (BLD-026).
///
/// The token is scoped to one application: it carries that application's id,
/// and nothing else. It is not a user and has no permission beyond what the
/// route that takes it does to that application. An API key or a session is
/// never a CI token, and the other way round.
#[derive(Debug, Clone)]
pub struct CiToken {
    application_id: String,
    ci_token_id: String,
}

impl CiToken {
    /// The application the token is scoped to.
    pub fn application_id(&self) -> &str {
        &self.application_id
    }

    /// The token's own id.
    pub fn ci_token_id(&self) -> &str {
        &self.ci_token_id
    }
}

/// What a CI token starts with.
pub(crate) const CI_TOKEN_PREFIX: &str = "oxploy_ci_";

/// A `last_used_at` older than this is written again; one within it is not,
/// so a busy pipeline does not write on every call.
const CI_TOKEN_TOUCH_EVERY_SECS: i64 = 60;

impl FromRequestParts<AppState> for CiToken {
    type Rejection = ApiError;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let db = state.db.clone();
        async move {
            let raw = bearer_credential(parts).filter(|key| key.starts_with(CI_TOKEN_PREFIX));
            let Some(raw) = raw else { return Err(ApiError::Unauthorized) };
            authenticate_ci_token(&db, &raw).await?.ok_or(ApiError::Unauthorized)
        }
    }
}

/// The credential of an `Authorization: Bearer` header.
fn bearer_credential(parts: &Parts) -> Option<String> {
    let header = parts.headers.get(AUTHORIZATION)?.to_str().ok()?;
    let value = header.strip_prefix("Bearer ").or_else(|| header.strip_prefix("bearer "))?;
    let value = value.trim();
    (!value.is_empty() && value.len() <= 512).then(|| value.to_owned())
}

/// Look a CI token up by the SHA-256 of what was presented, and refuse it
/// when it is revoked, expired, or its application is gone.
async fn authenticate_ci_token(
    db: &sea_orm::DatabaseConnection,
    raw: &str,
) -> Result<Option<CiToken>, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let hash = oxploy_auth::api_key::hash_api_key(raw);
    let row = oxploy_infra::db::entities::ci_token::Entity::find()
        .filter(oxploy_infra::db::entities::ci_token::Column::TokenHash.eq(hash))
        .one(db)
        .await?;
    let Some(row) = row else { return Ok(None) };
    let now = time::OffsetDateTime::now_utc();
    if row.revoked_at.is_some() || row.expires_at.is_some_and(|at| at <= now) {
        return Ok(None);
    }
    if oxploy_infra::db::services::core::find_application_by_id(db, &row.application_id)
        .await?
        .is_none()
    {
        return Ok(None);
    }
    if row
        .last_used_at
        .is_none_or(|at| now - at >= time::Duration::seconds(CI_TOKEN_TOUCH_EVERY_SECS))
    {
        let db = db.clone();
        let id = row.ci_token_id.clone();
        tokio::spawn(async move {
            let _ = touch_ci_token(&db, &id).await;
        });
    }
    Ok(Some(CiToken { application_id: row.application_id, ci_token_id: row.ci_token_id }))
}

/// Write `last_used_at` of a token. Best effort: a failed write changes
/// nothing the token can do.
async fn touch_ci_token(
    db: &sea_orm::DatabaseConnection,
    ci_token_id: &str,
) -> Result<(), sea_orm::DbErr> {
    use oxploy_infra::db::entities::ci_token;
    use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

    let Some(row) = ci_token::Entity::find()
        .filter(ci_token::Column::CiTokenId.eq(ci_token_id))
        .one(db)
        .await?
    else {
        return Ok(());
    };
    let mut active: ci_token::ActiveModel = row.into();
    active.last_used_at = Set(Some(time::OffsetDateTime::now_utc()));
    active.update(db).await?;
    Ok(())
}

/// Parse a JSON array of string IDs from a `member` column.
fn parse_id_list(val: &Option<sea_orm::prelude::Json>) -> Option<Vec<String>> {
    val.as_ref().and_then(|v| {
        v.as_array().map(|arr| arr.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
    })
}

/// Resolve a DB user + active/default organization membership into a full [`AuthContext`].
async fn resolve_auth_context_from_db(
    db: &sea_orm::DatabaseConnection,
    user_id: &str,
    user_role: &str,
    active_org_id: Option<&str>,
    is_api_key: bool,
) -> AuthContext {
    use oxploy_domain::id::{ApplicationId, EnvironmentId, OrganizationId, ProjectId, UserId};
    use oxploy_domain::permissions::{AccessTier, Permission, PermissionSet, ResourceAccess};
    use oxploy_infra::db::entities::member;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
    use std::collections::BTreeMap;

    let uid = UserId::parse(user_id).unwrap_or_else(|_| UserId::new());

    // Look up the user's membership in the active org (or their default membership).
    let membership = if let Some(org_id) = active_org_id {
        member::Entity::find()
            .filter(member::Column::UserId.eq(user_id))
            .filter(member::Column::OrganizationId.eq(org_id))
            .one(db)
            .await
            .ok()
            .flatten()
    } else {
        member::Entity::find()
            .filter(member::Column::UserId.eq(user_id))
            .order_by_desc(member::Column::IsDefault)
            .order_by_asc(member::Column::CreatedAt)
            .one(db)
            .await
            .ok()
            .flatten()
    };

    let member_role = if user_role == "admin" {
        MemberRole::Owner
    } else if let Some(ref m) = membership {
        MemberRole::from_str(&m.role).unwrap_or(MemberRole::Member)
    } else {
        MemberRole::Member
    };

    // A service user holds only what its groups grant; a person also holds
    // what their membership flags grant (IAM-034). A failed lookup treats
    // the caller as a service user, which gives less.
    let is_service_user =
        is_api_key && groups_service::is_service_user(db, user_id).await.unwrap_or(true);

    let mut permissions =
        if is_service_user { PermissionSet::new() } else { member_role.permission_set() };
    let mut capabilities = CapabilitySet::new();
    let mut resource_access = None;

    if member_role == MemberRole::Member
        && let Some(ref m) = membership
    {
        // Groups are read on every request, so that taking a user out of a
        // group holds from the next request on (IAM-032). A failed read
        // gives nothing.
        if let Ok((granted, granted_capabilities)) =
            groups_service::resolve_group_grants(db, &m.organization_id, user_id).await
        {
            permissions.merge(&granted);
            capabilities = granted_capabilities;
        }
        if !is_service_user && m.can_create_projects {
            permissions.insert(Permission::new(Action::Create, ResourceType::Project));
        }
        if !is_service_user && m.can_delete_projects {
            permissions.insert(Permission::new(Action::Delete, ResourceType::Project));
        }
        if !is_service_user && m.can_create_services {
            for r in [
                ResourceType::Application,
                ResourceType::Compose,
                ResourceType::Database,
                ResourceType::Redis,
            ] {
                permissions.insert(Permission::new(Action::Create, r));
            }
        }
        if !is_service_user && m.can_delete_services {
            for r in [
                ResourceType::Application,
                ResourceType::Compose,
                ResourceType::Database,
                ResourceType::Redis,
            ] {
                permissions.insert(Permission::new(Action::Delete, r));
            }
        }
        if !is_service_user && m.can_create_environments {
            permissions.insert(Permission::new(Action::Create, ResourceType::Environment));
        }
        if !is_service_user && m.can_delete_environments {
            permissions.insert(Permission::new(Action::Delete, ResourceType::Environment));
        }
        if !is_service_user && m.can_access_to_ssh_keys {
            permissions.insert(Permission::new(Action::Create, ResourceType::SshKey));
            permissions.insert(Permission::new(Action::Update, ResourceType::SshKey));
        }
        if !is_service_user && m.can_access_to_docker {
            permissions.insert(Permission::new(Action::Execute, ResourceType::Docker));
        }
        if !is_service_user && m.can_access_to_api {
            permissions.insert(Permission::new(Action::Create, ResourceType::ApiKey));
            permissions.insert(Permission::new(Action::Delete, ResourceType::ApiKey));
        }
        if !is_service_user && m.can_access_to_git_providers {
            permissions.insert(Permission::new(Action::Create, ResourceType::GitProvider));
            permissions.insert(Permission::new(Action::Update, ResourceType::GitProvider));
        }

        let has_any_scope = m.accessed_projects.is_some()
            || m.accessed_environments.is_some()
            || m.accessed_services.is_some()
            || m.accessed_servers.is_some()
            || m.accessed_git_providers.is_some()
            || m.environment_access_tiers.is_some();

        if has_any_scope {
            let accessed_projects = parse_id_list(&m.accessed_projects)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|s| ProjectId::parse(&s).ok())
                .collect();
            let accessed_environments = parse_id_list(&m.accessed_environments)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|s| EnvironmentId::parse(&s).ok())
                .collect();
            let accessed_services = parse_id_list(&m.accessed_services)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|s| ApplicationId::parse(&s).ok())
                .collect();
            let accessed_servers = parse_id_list(&m.accessed_servers);
            let accessed_git_providers = parse_id_list(&m.accessed_git_providers);
            let environment_access_tiers: BTreeMap<String, AccessTier> = m
                .environment_access_tiers
                .as_ref()
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();

            resource_access = Some(ResourceAccess {
                accessed_projects,
                accessed_environments,
                accessed_services,
                accessed_servers,
                accessed_git_providers,
                environment_access_tiers,
                projects_unrestricted: m.accessed_projects.is_none(),
                environments_unrestricted: m.accessed_environments.is_none(),
                services_unrestricted: m.accessed_services.is_none(),
            });
        }
    }

    let is_platform_admin = user_role == "admin";
    if membership.is_none() && !is_platform_admin {
        resource_access = Some(ResourceAccess {
            accessed_servers: Some(Vec::new()),
            accessed_git_providers: Some(Vec::new()),
            ..ResourceAccess::default()
        });
    }

    let organization_id = membership
        .as_ref()
        .map(|m| m.organization_id.as_str())
        .or_else(|| active_org_id.filter(|_| is_platform_admin))
        .and_then(|id| OrganizationId::parse(id).ok());

    AuthContext {
        user_id: uid,
        organization_id,
        member_role,
        permissions,
        is_api_key,
        resource_access,
        token_scopes: None,
        owner_permissions: None,
        capabilities,
        // The platform role, before any organization membership is folded
        // into `member_role` above: only `user.role == "admin"` is a
        // platform admin; an organization owner is not one instance-wide.
        is_platform_admin,
    }
}

/// Pure session liveness checks: not revoked, 3-day absolute expiry, and the
/// 24h rolling refresh window (CLAUDE.md: "3-day expiry, 24 h rolling
/// refresh"). Shared by the request extractor and the periodic WebSocket
/// re-validation so live sockets die on revocation/expiry/ban-timeout too.
pub(crate) fn session_checks_pass(
    is_revoked: bool,
    expires_at: chrono::NaiveDateTime,
    last_active_at: Option<chrono::NaiveDateTime>,
) -> bool {
    if is_revoked {
        return false;
    }

    let now = chrono::Utc::now().naive_utc();
    if expires_at <= now {
        return false;
    }

    #[allow(clippy::cast_possible_wrap)] // constant: 24h in seconds, cannot wrap
    const REFRESH_WINDOW_SECS: i64 = oxploy_domain::constants::SESSION_REFRESH_WINDOW_SECS as i64;
    if let Some(last_active) = last_active_at
        && (now - last_active).num_seconds() > REFRESH_WINDOW_SECS
    {
        return false;
    }

    true
}

/// Routes a user with `force_password_reset = true` may still call (IAM-027).
///
/// Everything else is rejected with `403 Forbidden` until the user changes
/// their password.
fn is_force_password_reset_exempt(parts: &Parts) -> bool {
    if parts.method != axum::http::Method::POST {
        return false;
    }
    let path = parts.uri.path().strip_prefix("/api/v1").unwrap_or_else(|| parts.uri.path());
    matches!(path, "/users/change-password" | "/auth/force-password-reset" | "/auth/logout")
}

const SECOND_FACTOR_REQUIRED: &str = "a second factor is required on this instance: enrol one \
     at /dashboard/settings/2fa (POST /auth/2fa/enroll) before doing anything else";

fn is_enrollment_exempt(parts: &Parts) -> bool {
    let path = parts.uri.path().strip_prefix("/api/v1").unwrap_or_else(|| parts.uri.path());
    match parts.method {
        Method::GET => path == "/users/me",
        Method::POST => matches!(
            path,
            "/auth/2fa/enroll"
                | "/auth/2fa/verify"
                | "/auth/logout"
                | "/users/change-password"
                | "/auth/force-password-reset"
        ),
        _ => false,
    }
}

pub(crate) async fn own_session_user_id(
    db: &sea_orm::DatabaseConnection,
    headers: &axum::http::HeaderMap,
) -> Result<Option<String>, ApiError> {
    let Some(token) =
        headers.get(COOKIE).and_then(|v| v.to_str().ok()).and_then(extract_session_token)
    else {
        return Ok(None);
    };
    let Some(session) = auth_service::find_session_by_token(db, &hash_session_token(token)).await?
    else {
        return Ok(None);
    };
    if session.impersonated_by.is_some()
        || !session_checks_pass(session.is_revoked, session.expires_at, session.last_active_at)
    {
        return Ok(None);
    }
    let Some(user) = auth_service::find_user_by_id(db, &session.user_id).await? else {
        return Ok(None);
    };
    let banned = user.banned == Some(true)
        && user.ban_expires.is_none_or(|exp| exp > chrono::Utc::now().naive_utc());
    if banned || crate::routers::second_factor::must_enroll(db, &user).await? {
        return Ok(None);
    }
    Ok(Some(user.id))
}

/// Request metadata needed to enforce API token IP allow-lists and
/// scope-level HTTP method guards.
struct ApiKeyRequestContext {
    method: Method,
    path: String,
    client_ip: Option<IpAddr>,
    allow_force_reset_exempt: bool,
}

impl ApiKeyRequestContext {
    fn from_parts(parts: &Parts) -> Self {
        Self {
            method: parts.method.clone(),
            path: parts.uri.path().to_owned(),
            client_ip: extract_client_ip(parts),
            allow_force_reset_exempt: is_force_password_reset_exempt(parts),
        }
    }
}

/// Whether a direct TCP peer IP is a loopback or private/local address that
/// may act as a reverse proxy (Traefik/Caddy) forwarding client IP headers.
fn is_trusted_proxy_peer(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

pub(crate) fn extract_client_ip(parts: &Parts) -> Option<IpAddr> {
    client_ip_from(peer_of(&parts.extensions), &parts.headers)
}

pub(crate) fn peer_of(extensions: &axum::http::Extensions) -> Option<IpAddr> {
    extensions.get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(a)| a.ip().to_canonical())
}

pub(crate) fn client_ip_from(
    peer: Option<IpAddr>,
    headers: &axum::http::HeaderMap,
) -> Option<IpAddr> {
    if peer.is_none_or(is_trusted_proxy_peer) {
        let forwarded = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .and_then(|s| s.parse::<IpAddr>().ok())
            .or_else(|| {
                headers
                    .get("x-real-ip")
                    .and_then(|v| v.to_str().ok())
                    .map(str::trim)
                    .and_then(|s| s.parse::<IpAddr>().ok())
            })
            .map(|ip| ip.to_canonical());
        if forwarded.is_some() {
            return forwarded;
        }
    }

    peer
}

/// The client address of the request, as [`extract_client_ip`] reads it.
#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub Option<IpAddr>);

impl ClientIp {
    pub(crate) fn text(self) -> Option<String> {
        self.0.map(|ip| ip.to_string())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        std::future::ready(Ok(Self(extract_client_ip(parts))))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ClientIpKey;

impl tower_governor::key_extractor::KeyExtractor for ClientIpKey {
    type Key = IpAddr;

    fn extract<T>(
        &self,
        req: &axum::http::Request<T>,
    ) -> Result<Self::Key, tower_governor::GovernorError> {
        client_ip_from(peer_of(req.extensions()), req.headers())
            .ok_or(tower_governor::GovernorError::UnableToExtractKey)
    }
}

/// Enforce the instance-wide API IP allow-list for API token requests (IAM-029).
async fn enforce_api_ip_allowlist(
    db: &sea_orm::DatabaseConnection,
    client_ip: Option<IpAddr>,
) -> Result<(), ApiError> {
    let allow_list =
        oxploy_infra::db::services::core::load_api_allowed_ips(db).await.map_err(|e| {
            tracing::error!(error = %e, "failed to load API IP allow-list; failing closed");
            ApiError::Forbidden(
                "API IP allow-list could not be verified; clear it with `oxploy clear-api-ip-allowlist`"
                    .into(),
            )
        })?;
    if allow_list.is_empty() {
        return Ok(());
    }
    match client_ip {
        Some(ip) if is_ip_in_allowlist(&allow_list, ip) => Ok(()),
        Some(ip) => Err(ApiError::Forbidden(format!(
            "client IP {ip} is not permitted by the API IP allow-list"
        ))),
        None => Err(ApiError::Forbidden(
            "API IP allow-list is enabled and client IP could not be determined".into(),
        )),
    }
}

/// Whether `path` (with `/api/v1` stripped) is a deploy / container lifecycle
/// action path reachable by a `deploy`-scoped token.
fn is_deploy_action_path(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    trimmed.ends_with("/deploy")
        || trimmed.ends_with("/redeploy")
        || trimmed.ends_with("/start")
        || trimmed.ends_with("/stop")
        || trimmed.ends_with("/restart")
        || trimmed.ends_with("/pause")
        || trimmed.ends_with("/unpause")
        || trimmed.ends_with("/reload")
        || trimmed.ends_with("/rollback")
        || trimmed.ends_with("/cancel-deployment")
        || trimmed.ends_with("/cancel")
        || trimmed.ends_with("/trigger")
}

/// Defense-in-depth HTTP method guard for API tokens (IAM-012).
///
/// Guarantees that a `read` or `read:sensitive` token gets `403` on every
/// mutating route across the router, and that a `deploy`-only token cannot
/// call non-deploy mutating routes even if a handler lacks an explicit
/// `Action::Update`/`Action::Create` check.
fn enforce_token_method_guard(
    method: &Method,
    raw_path: &str,
    scopes: &TokenScopes,
) -> Result<(), ApiError> {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(());
    }
    if scopes.has_root() || scopes.allows_write() {
        return Ok(());
    }
    let path = raw_path.strip_prefix("/api/v1").unwrap_or(raw_path);
    if path.starts_with("/export/") && scopes.can_read_sensitive() {
        return Ok(());
    }
    if scopes.allows_deploy() && is_deploy_action_path(path) {
        return Ok(());
    }
    Err(ApiError::Forbidden("API token scope does not permit this write operation".into()))
}

/// Resolve [`TokenScopes`] from an `apikey` DB row, returning
/// `(scopes, is_legacy_root)` where `is_legacy_root` triggers a compatibility
/// warning (IAM-012).
pub(crate) fn resolve_api_key_scopes(
    model: &oxploy_infra::db::entities::api_key::Model,
) -> Result<(TokenScopes, bool), ApiError> {
    match model.scopes.as_ref() {
        Some(json) => {
            let scopes = TokenScopes::parse_json(json).map_err(|e| {
                tracing::warn!(api_key_id = %model.id, error = %e, "API key has invalid scopes");
                ApiError::Forbidden("API token has invalid scopes".into())
            })?;
            Ok((scopes, model.legacy_root_warning))
        }
        None => Ok((TokenScopes::root(), true)),
    }
}

/// Look up the API token of `parts` for the MCP endpoint (PLT-017).
///
/// The endpoint carries every call, read or write, in one `POST`, so the method guard is handed
/// the method of a read: on the `POST` itself it would refuse a `read` token whatever the tool.
/// What a write needs is held by the endpoint, which knows the tool. The IP allow-list and the
/// account checks hold as for any other request of a token.
pub(crate) async fn authenticate_api_token(
    parts: &Parts,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<AuthUser>, ApiError> {
    let Some(key) = bearer_credential(parts) else {
        return Ok(None);
    };
    let mut context = ApiKeyRequestContext::from_parts(parts);
    context.method = Method::GET;
    authenticate_api_key_inner(db, &key, Some(context)).await
}

/// Try to extract an API key from the `Sec-WebSocket-Protocol: bearer.{key}` header.
async fn try_api_key_from_ws_protocol(
    parts: &Parts,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<AuthUser>, ApiError> {
    let header = parts.headers.get(SEC_WEBSOCKET_PROTOCOL).and_then(|v| v.to_str().ok());

    let Some(header_value) = header else { return Ok(None) };

    let key = header_value.strip_prefix("bearer.").or_else(|| header_value.strip_prefix("Bearer."));

    let Some(key) = key else { return Ok(None) };

    let req_ctx = ApiKeyRequestContext::from_parts(parts);
    authenticate_api_key_inner(db, key, Some(req_ctx)).await
}

/// Try to extract an API key from the `Authorization: Bearer {key}` header.
async fn try_api_key_from_auth_header(
    parts: &Parts,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<AuthUser>, ApiError> {
    let header = parts.headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());

    let Some(header_value) = header else { return Ok(None) };

    let key = header_value.strip_prefix("Bearer ").or_else(|| header_value.strip_prefix("bearer "));

    let Some(key) = key else { return Ok(None) };

    let req_ctx = ApiKeyRequestContext::from_parts(parts);
    authenticate_api_key_inner(db, key, Some(req_ctx)).await
}

/// Look up an API key in the database and return the associated user.
///
/// Crate-visible: the WebSocket re-validation loop re-runs the same checks
/// on live sockets (revocation via `enabled`, expiry, hash verification).
pub(crate) async fn authenticate_api_key(
    db: &sea_orm::DatabaseConnection,
    raw_key: &str,
) -> Result<Option<AuthUser>, ApiError> {
    authenticate_api_key_inner(db, raw_key, None).await
}

async fn authenticate_api_key_inner(
    db: &sea_orm::DatabaseConnection,
    raw_key: &str,
    request_ctx: Option<ApiKeyRequestContext>,
) -> Result<Option<AuthUser>, ApiError> {
    // Extract prefix (first 8 chars of the key body after "oxploy_") —
    // saturating slice: short or non-ASCII keys must not panic here.
    let key_body = raw_key.strip_prefix("oxploy_").unwrap_or(raw_key);
    let prefix = key_body.get(..8).unwrap_or(key_body);

    let Some(api_key_model) = auth_service::find_api_key_by_prefix(db, prefix).await? else {
        return Ok(None);
    };

    // Verify the key hash in constant time (same guarantee as session tokens).
    if !oxploy_auth::api_key::verify_api_key(raw_key, &api_key_model.key).unwrap_or(false) {
        return Ok(None);
    }

    // Check if key is enabled.
    if api_key_model.enabled == Some(false) {
        return Ok(None);
    }

    // Check if key has expired.
    if api_key_model.expires_at.is_some_and(|exp| exp <= chrono::Utc::now().naive_utc()) {
        return Ok(None);
    }

    let mut actor = audit::Actor {
        user_id: api_key_model.reference_id.clone(),
        auth_method: "api_key",
        api_key_id: Some(api_key_model.id.clone()),
        api_key_name: api_key_model.name.clone(),
        ..audit::Actor::default()
    };
    audit::actor(actor.clone());

    // Enforce instance-wide API IP allow-list for API tokens (IAM-029).
    if let Some(ref req) = request_ctx {
        enforce_api_ip_allowlist(db, req.client_ip).await?;
    }

    // Resolve token scopes (legacy pre-scope keys get `root` + warning, IAM-012).
    let (scopes, legacy_root_warning) = resolve_api_key_scopes(&api_key_model)?;
    if legacy_root_warning {
        tracing::warn!(
            api_key_id = %api_key_model.id,
            prefix = ?api_key_model.prefix,
            "legacy API key granted 'root' scope for backwards compatibility; narrow its scopes or replace it"
        );
    }

    // Look up the user and enforce live account status.
    let user_id = api_key_model.reference_id.clone();
    let user = auth_service::find_user_by_id(db, &user_id).await?.ok_or(ApiError::Unauthorized)?;

    if user.banned == Some(true)
        && user.ban_expires.is_none_or(|exp| exp > chrono::Utc::now().naive_utc())
    {
        return Ok(None);
    }

    let allow_force_reset_exempt =
        request_ctx.as_ref().is_some_and(|req| req.allow_force_reset_exempt);
    if user.force_password_reset && !allow_force_reset_exempt {
        return Err(ApiError::Forbidden(
            "password reset required before performing other actions".into(),
        ));
    }

    if crate::routers::second_factor::must_enroll(db, &user).await?
        && !groups_service::is_service_user(db, &user_id).await?
    {
        return Err(ApiError::Forbidden(SECOND_FACTOR_REQUIRED.into()));
    }

    let mut ctx = resolve_auth_context_from_db(db, &user_id, &user.role, None, true).await;
    actor.role = Some(user.role.clone());
    actor.organization_id = ctx.organization_id.as_ref().map(ToString::to_string);
    if groups_service::is_service_user(db, &user_id).await.unwrap_or(false) {
        actor.auth_method = "service_user";
    }
    audit::actor(actor);

    if let Some(ref req) = request_ctx {
        enforce_token_method_guard(&req.method, &req.path, &scopes)?;
    }

    let limit = key_limit::apply(db, &api_key_model, &mut ctx).await?;
    let ctx = ctx.with_token_scopes(scopes);

    Ok(Some(AuthUser { ctx, limit: limit.map(std::sync::Arc::new) }))
}

/// Try to extract a session token from cookies and look it up in the DB.
///
/// Validates: expiration, revocation status. Performs rolling refresh of
/// `last_active_at` on every successful request.
async fn try_session_cookie(
    parts: &Parts,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<AuthUser>, ApiError> {
    let cookie_header = parts.headers.get(COOKIE).and_then(|v| v.to_str().ok());

    let Some(cookie_header) = cookie_header else { return Ok(None) };

    let Some(token) = extract_session_token(cookie_header) else {
        return Ok(None);
    };

    // Hash the token before DB lookup — the DB stores only the SHA-256 hash.
    let token_hash = hash_session_token(token);
    let Some(session) = auth_service::find_session_by_token(db, &token_hash).await? else {
        return Ok(None);
    };

    if !session_checks_pass(session.is_revoked, session.expires_at, session.last_active_at) {
        return Ok(None);
    }

    // Rolling refresh: touch last_active_at in the background (fire-and-forget).
    let db_clone = db.clone();
    let session_id = session.id.clone();
    tokio::spawn(async move {
        let _ = auth_service::touch_session_last_active(&db_clone, &session_id).await;
    });

    // Resolve the user's role into an AuthContext.
    let user =
        auth_service::find_user_by_id(db, &session.user_id).await?.ok_or(ApiError::Unauthorized)?;

    audit::actor(audit::Actor {
        user_id: session.user_id.clone(),
        auth_method: if session.impersonated_by.is_some() { "impersonation" } else { "session" },
        impersonator_id: session.impersonated_by.clone(),
        role: Some(user.role.clone()),
        organization_id: session.active_organization_id.clone(),
        ..audit::Actor::default()
    });

    // Re-check the ban flag on every request (defer #20): the session may be
    // hours old while an admin banned the user meanwhile. Expiry-aware — a
    // lapsed ban does not block (same rule as auth.rs `ensure_not_banned`).
    if user.banned == Some(true)
        && user.ban_expires.is_none_or(|exp| exp > chrono::Utc::now().naive_utc())
    {
        return Ok(None);
    }

    // Enforce forced password reset (IAM-027): block every endpoint except
    // password change and logout until the user updates their password.
    if user.force_password_reset && !is_force_password_reset_exempt(parts) {
        return Err(ApiError::Forbidden(
            "password reset required before performing other actions".into(),
        ));
    }

    // A destructive request of a session proves again when the instance asks
    // for it (IAM-035). An API key is not a session and cannot, so it is
    // held to its scopes alone.
    if session.impersonated_by.is_none()
        && !is_enrollment_exempt(parts)
        && crate::routers::second_factor::must_enroll(db, &user).await?
    {
        return Err(ApiError::Forbidden(SECOND_FACTOR_REQUIRED.into()));
    }

    enforce_step_up(db, parts, &session.user_id).await?;

    let ctx = resolve_auth_context_from_db(
        db,
        &session.user_id,
        &user.role,
        session.active_organization_id.as_deref(),
        false,
    )
    .await;
    audit::refine_actor(&user.role, ctx.organization_id.as_ref().map(ToString::to_string), false);

    Ok(Some(AuthUser { ctx, limit: None }))
}

/// Hold a request made with a session to the step-up confirmation.
///
/// When the instance asks for it (IAM-035), a request that destroys something
/// carries a grant of the same user that has not run out, from
/// `POST /auth/step-up`. A setting that cannot be read refuses the request:
/// it fails closed.
async fn enforce_step_up(
    db: &sea_orm::DatabaseConnection,
    parts: &Parts,
    user_id: &str,
) -> Result<(), ApiError> {
    if !is_destructive_request(parts.method.as_str(), parts.uri.path()) {
        return Ok(());
    }
    let fail_closed = |error: sea_orm::DbErr| {
        tracing::error!(error = %error, "the step-up confirmation could not be verified; failing closed");
        ApiError::Forbidden("step-up confirmation could not be verified".to_owned())
    };
    let required = crate::routers::step_up::is_step_up_required(db).await.map_err(|error| {
        tracing::error!(error = ?error, "the step-up setting could not be read; failing closed");
        ApiError::Forbidden("step-up confirmation could not be verified".to_owned())
    })?;
    if !required {
        return Ok(());
    }
    let Some(grant) = parts
        .headers
        .get(STEP_UP_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|grant| !grant.is_empty())
    else {
        return Err(ApiError::Forbidden(
            "step-up confirmation required: this action destroys something. Confirm again with \
             POST /auth/step-up and send the grant it answers in the x-oxploy-step-up header"
                .to_owned(),
        ));
    };
    use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
    let live = step_up_grant::Entity::find()
        .filter(step_up_grant::Column::TokenHash.eq(oxploy_auth::step_up::hash_grant(grant)))
        .filter(step_up_grant::Column::UserId.eq(user_id))
        .filter(step_up_grant::Column::ExpiresAt.gt(chrono::Utc::now().naive_utc()))
        .count(db)
        .await
        .map_err(fail_closed)?;
    if live == 0 {
        return Err(ApiError::Forbidden(
            "step-up confirmation required: the grant has run out or belongs to another user. \
             Confirm again with POST /auth/step-up"
                .to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod session_check_tests {
    use super::session_checks_pass;
    use chrono::{Duration, Utc};

    #[test]
    fn live_session_passes() {
        let now = Utc::now().naive_utc();
        assert!(session_checks_pass(false, now + Duration::hours(1), Some(now)));
    }

    #[test]
    fn revoked_session_fails() {
        let now = Utc::now().naive_utc();
        assert!(!session_checks_pass(true, now + Duration::hours(1), Some(now)));
    }

    #[test]
    fn expired_session_fails() {
        let now = Utc::now().naive_utc();
        assert!(!session_checks_pass(false, now - Duration::seconds(1), Some(now)));
    }

    #[test]
    fn idle_beyond_24h_window_fails() {
        let now = Utc::now().naive_utc();
        assert!(!session_checks_pass(
            false,
            now + Duration::hours(1),
            Some(now - Duration::hours(25)),
        ));
    }

    #[test]
    fn recently_active_session_passes() {
        let now = Utc::now().naive_utc();
        assert!(session_checks_pass(
            false,
            now + Duration::hours(1),
            Some(now - Duration::hours(23)),
        ));
    }
}
