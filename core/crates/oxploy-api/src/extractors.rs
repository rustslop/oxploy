//! Auth extractors for session cookie and API key authentication.
//!
//! Supports two authentication methods:
//! 1. Session cookie (`__Host-oxploy_session`) — for browser clients
//! 2. API key via `Sec-WebSocket-Protocol: bearer.{key}` or `Authorization: Bearer {key}` — for API clients
//!
//! The [`AuthUser`] extractor carries a full [`AuthContext`] with resolved
//! permissions, enabling per-handler RBAC enforcement.

#![allow(clippy::use_self)]

use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, COOKIE, SEC_WEBSOCKET_PROTOCOL};
use axum::http::request::Parts;
use oxploy_auth::{AuthContext, MemberRole, extract_session_token, hash_session_token};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::auth as auth_service;
use std::str::FromStr;

use crate::error::ApiError;
use crate::state::AppState;

/// Authenticated user extracted from session cookie or API key.
///
/// Wraps an [`AuthContext`] carrying the user's resolved permissions.
/// Use [`Self::require_permission()`] to enforce RBAC on handlers.
#[derive(Debug, Clone)]
pub struct AuthUser {
    /// Full authorization context with permissions.
    ctx: AuthContext,
}

impl AuthUser {
    /// The authenticated user's ID.
    pub fn user_id(&self) -> String {
        self.ctx.user_id.to_string()
    }

    /// Whether the user has admin-level access.
    pub fn is_admin(&self) -> bool {
        self.ctx.is_admin()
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

    /// Require that the user has admin-level access.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] if the user is not an admin.
    pub fn require_admin(&self) -> Result<(), ApiError> {
        if self.ctx.is_admin() {
            Ok(())
        } else {
            Err(ApiError::Forbidden("admin access required".to_owned()))
        }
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

    /// Require that the user is the organization owner.
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Forbidden`] if the user is not the owner.
    pub fn require_owner(&self) -> Result<(), ApiError> {
        if self.ctx.is_owner() {
            Ok(())
        } else {
            Err(ApiError::Forbidden("owner access required".to_owned()))
        }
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
        if let Some(ref caller_org) = self.ctx.organization_id
            && caller_org.to_string() != resource_org_id
        {
            return Err(ApiError::NotFound(format!("{resource_label} not found")));
        }
        Ok(())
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
    use oxploy_domain::permissions::{AccessTier, Permission, ResourceAccess};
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

    let mut permissions = member_role.permission_set();
    let mut resource_access = None;

    if member_role == MemberRole::Member
        && let Some(ref m) = membership
    {
        if m.can_create_projects {
            permissions.insert(Permission::new(Action::Create, ResourceType::Project));
        }
        if m.can_delete_projects {
            permissions.insert(Permission::new(Action::Delete, ResourceType::Project));
        }
        if m.can_create_services {
            for r in [
                ResourceType::Application,
                ResourceType::Compose,
                ResourceType::Database,
                ResourceType::Redis,
            ] {
                permissions.insert(Permission::new(Action::Create, r));
            }
        }
        if m.can_delete_services {
            for r in [
                ResourceType::Application,
                ResourceType::Compose,
                ResourceType::Database,
                ResourceType::Redis,
            ] {
                permissions.insert(Permission::new(Action::Delete, r));
            }
        }
        if m.can_create_environments {
            permissions.insert(Permission::new(Action::Create, ResourceType::Environment));
        }
        if m.can_delete_environments {
            permissions.insert(Permission::new(Action::Delete, ResourceType::Environment));
        }
        if m.can_access_to_ssh_keys {
            permissions.insert(Permission::new(Action::Create, ResourceType::SshKey));
            permissions.insert(Permission::new(Action::Update, ResourceType::SshKey));
        }
        if m.can_access_to_docker {
            permissions.insert(Permission::new(Action::Execute, ResourceType::Docker));
        }
        if m.can_access_to_api {
            permissions.insert(Permission::new(Action::Create, ResourceType::ApiKey));
            permissions.insert(Permission::new(Action::Delete, ResourceType::ApiKey));
        }
        if m.can_access_to_git_providers {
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

    let organization_id = membership
        .as_ref()
        .map(|m| m.organization_id.as_str())
        .or(active_org_id)
        .and_then(|id| OrganizationId::parse(id).ok());

    AuthContext {
        user_id: uid,
        organization_id,
        member_role,
        permissions,
        is_api_key,
        resource_access,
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

/// Try to extract an API key from the `Sec-WebSocket-Protocol: bearer.{key}` header.
async fn try_api_key_from_ws_protocol(
    parts: &Parts,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<AuthUser>, ApiError> {
    let header = parts.headers.get(SEC_WEBSOCKET_PROTOCOL).and_then(|v| v.to_str().ok());

    let Some(header_value) = header else { return Ok(None) };

    let key = header_value.strip_prefix("bearer.").or_else(|| header_value.strip_prefix("Bearer."));

    let Some(key) = key else { return Ok(None) };

    authenticate_api_key_inner(db, key, false).await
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

    authenticate_api_key_inner(db, key, is_force_password_reset_exempt(parts)).await
}

/// Look up an API key in the database and return the associated user.
///
/// Crate-visible: the WebSocket re-validation loop re-runs the same checks
/// on live sockets (revocation via `enabled`, hash verification).
pub(crate) async fn authenticate_api_key(
    db: &sea_orm::DatabaseConnection,
    raw_key: &str,
) -> Result<Option<AuthUser>, ApiError> {
    authenticate_api_key_inner(db, raw_key, false).await
}

async fn authenticate_api_key_inner(
    db: &sea_orm::DatabaseConnection,
    raw_key: &str,
    allow_force_reset_exempt: bool,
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

    // Check if key is enabled
    if api_key_model.enabled == Some(false) {
        return Ok(None);
    }

    // Look up the user and resolve permissions.
    let user_id = api_key_model.reference_id;
    let user = auth_service::find_user_by_id(db, &user_id).await?.ok_or(ApiError::Unauthorized)?;

    if user.force_password_reset && !allow_force_reset_exempt {
        return Err(ApiError::Forbidden(
            "password reset required before performing other actions".into(),
        ));
    }

    let ctx = resolve_auth_context_from_db(db, &user_id, &user.role, None, true).await;

    Ok(Some(AuthUser { ctx }))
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

    let ctx = resolve_auth_context_from_db(
        db,
        &session.user_id,
        &user.role,
        session.active_organization_id.as_deref(),
        false,
    )
    .await;

    Ok(Some(AuthUser { ctx }))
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
