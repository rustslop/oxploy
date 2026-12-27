//! Admin setup and management endpoints.

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::ClientIp;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use garde::Validate;
use oxploy_auth::hash_password;
use oxploy_infra::db::services::auth as auth_service;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set, prelude::Expr};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Record an auth/admin event in the audit log (auth-org plan task 9).
///
/// Best-effort: audit failures are logged, never surfaced as API errors.
// Audit trail record: fixed event shape, extra args keep call sites uniform.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_auth_audit(
    db: &sea_orm::DatabaseConnection,
    organization_id: Option<&str>,
    user_id: Option<&str>,
    user_email: &str,
    user_role: &str,
    action: &str,
    resource_type: &str,
    resource_id: Option<&str>,
    resource_name: Option<&str>,
    metadata: Option<&str>,
) {
    use oxploy_infra::db::entities::audit_log;
    let Some(entry) = crate::audit::defer(crate::audit::Entry {
        organization_id: organization_id.map(str::to_owned),
        user_id: user_id.map(str::to_owned),
        user_email: user_email.to_owned(),
        user_role: user_role.to_owned(),
        action: action.to_owned(),
        resource_type: resource_type.to_owned(),
        resource_id: resource_id.map(str::to_owned),
        resource_name: resource_name.map(str::to_owned),
        metadata: metadata.map(str::to_owned),
    }) else {
        return;
    };
    let row = audit_log::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(entry.organization_id),
        user_id: Set(entry.user_id),
        user_email: Set(entry.user_email),
        user_role: Set(entry.user_role),
        action: Set(entry.action),
        resource_type: Set(entry.resource_type),
        resource_id: Set(entry.resource_id),
        resource_name: Set(entry.resource_name),
        metadata: Set(entry.metadata),
        created_at: Set(chrono::Utc::now().naive_utc()),
        outcome: Set(Some("success".to_owned())),
        ..Default::default()
    };
    if let Err(e) = row.insert(db).await {
        tracing::warn!(error = %e, %action, "failed to write audit-log row");
    }
}

/// Create a DB session row with full metadata and return `(token, expiry)`.
///
/// Shared by the login, OAuth/SSO callback, and impersonation flows so every
/// issued session carries IP/user-agent/impersonation context.
pub(crate) async fn create_full_session(
    db: &sea_orm::DatabaseConnection,
    user_id: &str,
    ip_address: Option<String>,
    user_agent: Option<String>,
    impersonated_by: Option<String>,
    active_organization_id: Option<String>,
) -> Result<(String, chrono::NaiveDateTime), ApiError> {
    use oxploy_infra::db::entities::session;
    // A service user owns keys and nothing else: it signs in by no method,
    // so it never gets a session (IAM-034).
    if oxploy_infra::db::services::groups::is_service_user(db, user_id).await? {
        return Err(ApiError::Forbidden(
            "a service user cannot sign in: use one of its API keys".to_owned(),
        ));
    }
    let token =
        oxploy_auth::generate_session_token().map_err(|e| ApiError::Internal(e.to_string()))?;
    let expires_at =
        chrono::Utc::now().naive_utc() + chrono::TimeDelta::try_days(3).unwrap_or_default();
    let now = chrono::Utc::now().naive_utc();
    let impersonating = impersonated_by.is_some();
    session::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        user_id: Set(user_id.to_owned()),
        token: Set(oxploy_auth::hash_session_token(&token)),
        expires_at: Set(expires_at),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(ip_address),
        user_agent: Set(user_agent),
        impersonated_by: Set(impersonated_by),
        active_organization_id: Set(active_organization_id),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    }
    .insert(db)
    .await?;
    if !impersonating {
        crate::audit::signed_in(user_id);
    }
    Ok((token, expires_at))
}

/// Best-effort user-agent extraction (truncated for storage).
pub(crate) fn user_agent(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(512).collect())
}

/// Request body for initial admin setup.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AdminSetupRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    #[garde(length(min = 8, max = 128))]
    pub password: String,
    #[garde(length(max = 100))]
    pub name: Option<String>,
    /// The setup token the panel printed once when it first started (IAM-037).
    /// Only its holder can create the first administrator.
    #[serde(default)]
    #[garde(length(min = 1, max = 128))]
    pub setup_token: Option<String>,
}

/// What a first administrator is told who sent no setup token.
pub(crate) const SETUP_TOKEN_REQUIRED: &str = "a setup token is required to create the first \
     administrator: it was printed once when the panel first started, and `oxploy setup-token` \
     prints a new one";

/// An error of the setup module as the API answers it.
pub(crate) fn setup_error(error: oxploy_infra::setup::SetupError) -> ApiError {
    use oxploy_infra::setup::SetupError;
    match error {
        SetupError::Precondition(reason) => ApiError::Conflict(reason),
        SetupError::InvalidSetupToken => ApiError::Forbidden(error.to_string()),
        SetupError::Db(_) | SetupError::Token(_) => ApiError::Internal(error.to_string()),
    }
}

/// Response for admin setup.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AdminSetupResponse {
    pub user_id: String,
    pub email: String,
    pub is_admin: bool,
}

/// Perform the initial admin setup: create the first admin user.
///
/// The panel is on its first run until it has an administrator, and only
/// whoever holds the setup token it printed once can make the first one
/// (IAM-037). The token is spent with the administrator.#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/admin/setup",
    operation_id = "admin_admin_setup",
    tag = "admin",
    request_body = AdminSetupRequest,
    responses((status = OK, body = AdminSetupResponse)),
)]
pub async fn admin_setup(
    State(state): State<AppState>,
    Json(body): Json<AdminSetupRequest>,
) -> Result<Json<AdminSetupResponse>, ApiError> {
    body.validate()?;
    if !oxploy_infra::setup::is_first_run(&state.db).await.map_err(setup_error)? {
        return Err(ApiError::Conflict(
            "An admin user already exists. Setup can only be performed once.".to_string(),
        ));
    }
    let Some(token) = body.setup_token.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
        return Err(ApiError::Forbidden(SETUP_TOKEN_REQUIRED.to_owned()));
    };

    let hash = hash_password(&body.password)?;
    let created = oxploy_infra::setup::create_admin_user(
        &state.db,
        body.email,
        hash,
        oxploy_infra::setup::DEFAULT_ORGANIZATION_NAME,
        Some(token),
    )
    .await
    .map_err(setup_error)?;

    tracing::info!(user_id = %created.user_id, email = %created.email, "Admin user created via setup endpoint");

    record_auth_audit(
        &state.db,
        Some(&created.organization_id),
        Some(&created.user_id),
        &created.email,
        "admin",
        "admin.setup",
        "user",
        Some(&created.user_id),
        None,
        None,
    )
    .await;

    Ok(Json(AdminSetupResponse { user_id: created.user_id, email: created.email, is_admin: true }))
}

// ---------------------------------------------------------------------------
// Ban / unban (auth-org plan task 8)
// ---------------------------------------------------------------------------

/// Request body for banning a user.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BanUserRequest {
    #[garde(length(min = 1, max = 512))]
    pub ban_reason: String,
    /// Optional RFC 3339 timestamp; absent = permanent ban.
    #[garde(length(max = 64))]
    pub ban_expires_at: Option<String>,
}

/// Ban a user and revoke all their live sessions.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/admin/users/{id}/ban",
    operation_id = "admin_ban_user",
    tag = "admin",
    params(("id" = String, Path)),
    request_body = BanUserRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn ban_user(
    auth: crate::extractors::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<BanUserRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_platform_admin()?;
    body.validate()?;
    let user = auth_service::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;
    if user.role == "admin" {
        return Err(ApiError::Forbidden("admin users cannot be banned".into()));
    }

    let ban_expires = body
        .ban_expires_at
        .as_deref()
        .map(|s| {
            chrono::DateTime::parse_from_rfc3339(s)
                .map(|dt| dt.naive_utc())
                .map_err(|_| ApiError::BadRequest("ban_expires_at must be RFC 3339".into()))
        })
        .transpose()?;

    use oxploy_infra::db::entities::{session, user};
    let mut active: user::ActiveModel = user.into();
    active.banned = Set(Some(true));
    active.ban_reason = Set(Some(body.ban_reason.clone()));
    active.ban_expires = Set(ban_expires);
    active.update(&state.db).await?;

    // Invalidate every live session immediately.
    session::Entity::update_many()
        .col_expr(session::Column::IsRevoked, Expr::value(true))
        .filter(session::Column::UserId.eq(&id))
        .filter(session::Column::IsRevoked.eq(false))
        .exec(&state.db)
        .await?;

    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "admin.ban_user",
        "user",
        Some(&id),
        None,
        Some(&body.ban_reason),
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Lift a ban from a user.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/admin/users/{id}/unban",
    operation_id = "admin_unban_user",
    tag = "admin",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unban_user(
    auth: crate::extractors::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_platform_admin()?;
    let user = auth_service::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    use oxploy_infra::db::entities::user;
    let mut active: user::ActiveModel = user.into();
    active.banned = Set(None);
    active.ban_reason = Set(None);
    active.ban_expires = Set(None);
    active.update(&state.db).await?;

    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "admin.unban_user",
        "user",
        Some(&id),
        None,
        None,
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Force password reset (IAM-027, P14.S03)
// ---------------------------------------------------------------------------

/// Force a user to reset their password on next login (admin-only).
///
/// Marks `force_password_reset = true` and revokes every live session for the
/// target user. Once the user signs in again, every authenticated endpoint
/// except password change and logout answers `403 Forbidden` until they set a
/// new password.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/admin/users/{id}/force-password-reset",
    operation_id = "admin_force_password_reset",
    tag = "admin",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn force_password_reset(
    auth: crate::extractors::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_platform_admin()?;
    let target = auth_service::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    use oxploy_infra::db::entities::user;
    use sea_orm::TransactionTrait;
    let txn = state.db.begin().await?;
    let mut active: user::ActiveModel = target.into();
    active.force_password_reset = Set(true);
    active.update(&txn).await?;
    auth_service::revoke_user_sessions(&txn, &id).await?;
    txn.commit().await?;

    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "admin.force_password_reset",
        "user",
        Some(&id),
        None,
        None,
    )
    .await;

    Ok(Json(serde_json::json!({
        "ok": true,
        "user_id": id,
        "force_password_reset": true,
    })))
}

/// Sign a user out everywhere: every session, the impersonations they
/// started and their step-up grants end.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/admin/users/{id}/sign-out",
    operation_id = "admin_sign_out_user",
    tag = "admin",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn sign_out_user(
    auth: crate::extractors::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_platform_admin()?;
    auth_service::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    end_every_session(&state.db, &id).await?;

    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "admin.sign_out_user",
        "user",
        Some(&id),
        None,
        None,
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true})))
}

async fn end_every_session(
    db: &sea_orm::DatabaseConnection,
    user_id: &str,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::{session, step_up_grant};
    use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter};
    session::Entity::update_many()
        .col_expr(session::Column::IsRevoked, Expr::value(true))
        .filter(
            Condition::any()
                .add(session::Column::UserId.eq(user_id))
                .add(session::Column::ImpersonatedBy.eq(user_id)),
        )
        .exec(db)
        .await?;
    step_up_grant::Entity::delete_many()
        .filter(step_up_grant::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    Ok(())
}

/// A sign-in method of another service that is linked to a user.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SsoIdentityResponse {
    /// Id of the link, to unlink it with.
    pub id: String,
    /// Which provider, as `oidc:<slug>`, `saml:<slug>` or a social provider.
    pub provider: String,
    pub created_at: String,
}

/// List the SSO and social identities linked to a user.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/admin/users/{id}/sso-identities",
    operation_id = "admin_list_sso_identities",
    tag = "admin",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<SsoIdentityResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_sso_identities(
    auth: crate::extractors::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<SsoIdentityResponse>>, ApiError> {
    auth.require_platform_admin()?;
    use oxploy_infra::db::entities::account;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
    let rows = account::Entity::find()
        .filter(account::Column::UserId.eq(&id))
        .filter(account::Column::ProviderId.ne("credentials"))
        .order_by_asc(account::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|row| SsoIdentityResponse {
                id: row.id,
                provider: row.provider_id,
                created_at: row.created_at.and_utc().to_rfc3339(),
            })
            .collect(),
    ))
}

/// Unlink one SSO or social identity of a user and end their sessions.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/admin/users/{id}/sso-identities/{identity_id}",
    operation_id = "admin_unlink_sso_identity",
    tag = "admin",
    params(("id" = String, Path), ("identity_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unlink_sso_identity(
    auth: crate::extractors::AuthUser,
    State(state): State<AppState>,
    Path((id, identity_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_platform_admin()?;
    use oxploy_infra::db::entities::account;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let removed = account::Entity::delete_many()
        .filter(account::Column::Id.eq(&identity_id))
        .filter(account::Column::UserId.eq(&id))
        .filter(account::Column::ProviderId.ne("credentials"))
        .exec(&state.db)
        .await?;
    if removed.rows_affected == 0 {
        return Err(ApiError::NotFound("SSO identity not found".into()));
    }
    end_every_session(&state.db, &id).await?;

    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "admin.unlink_sso_identity",
        "user",
        Some(&id),
        None,
        None,
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Impersonation (auth-org plan task 8)
// ---------------------------------------------------------------------------

/// Start impersonating a user.
///
/// Issues a session whose `impersonated_by` records the initiating admin.
/// The target must have `allowImpersonation` enabled; the admin's own
/// session is untouched (the new cookie shadows it in the browser).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/admin/users/{id}/impersonate",
    operation_id = "admin_impersonate_user",
    tag = "admin",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn impersonate_user(
    auth: crate::extractors::AuthUser,
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    auth.require_platform_admin()?;

    // Cannot chain impersonations: the admin's current cookie must map to a
    // non-impersonated session.
    if let Some(cookie_header) =
        headers.get(axum::http::header::COOKIE).and_then(|v| v.to_str().ok())
        && let Some(current) = oxploy_auth::extract_session_token(cookie_header)
    {
        let session = auth_service::find_session_by_token(
            &state.db,
            &oxploy_auth::hash_session_token(current),
        )
        .await?;
        if session.is_some_and(|s| s.impersonated_by.is_some()) {
            return Err(ApiError::Forbidden(
                "cannot start an impersonation from an impersonated session".into(),
            ));
        }
    }

    let user = auth_service::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;
    if !user.allow_impersonation {
        return Err(ApiError::Forbidden("target user has not allowed impersonation".into()));
    }
    if user.banned == Some(true) {
        return Err(ApiError::Forbidden("cannot impersonate a banned user".into()));
    }

    let (token, _exp) = create_full_session(
        &state.db,
        &user.id,
        ClientIp(ip).text(),
        user_agent(&headers),
        Some(auth.user_id()),
        None,
    )
    .await?;

    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        &user.email,
        "admin",
        "admin.impersonate",
        "user",
        Some(&user.id),
        Some(&user.email),
        None,
    )
    .await;

    let cookie = oxploy_auth::create_session_cookie(&token);
    let mut out = HeaderMap::new();
    out.insert(
        axum::http::header::SET_COOKIE,
        cookie.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );
    Ok((out, Json(serde_json::json!({"ok": true, "impersonated_user_id": user.id}))))
}

/// Stop the impersonation carried by the current session cookie.
///
/// Revokes the impersonated session and clears the cookie. The admin's
/// original session was shadowed by the impersonation cookie, so the admin
/// signs in again afterwards.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/admin/impersonation/stop",
    operation_id = "admin_stop_impersonation",
    tag = "admin",
    responses((status = OK, body = Object)),
)]
pub async fn stop_impersonation(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    let Some(cookie_header) = headers.get(axum::http::header::COOKIE).and_then(|v| v.to_str().ok())
    else {
        return Err(ApiError::Unauthorized);
    };
    let Some(token) = oxploy_auth::extract_session_token(cookie_header) else {
        return Err(ApiError::Unauthorized);
    };
    let token_hash = oxploy_auth::hash_session_token(token);
    let session = auth_service::find_session_by_token(&state.db, &token_hash)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    if session.impersonated_by.is_none() {
        return Err(ApiError::BadRequest("current session is not an impersonation".into()));
    }
    auth_service::revoke_session(&state.db, &session.id).await?;

    record_auth_audit(
        &state.db,
        None,
        session.impersonated_by.as_deref(),
        "",
        "admin",
        "admin.stop_impersonation",
        "user",
        Some(&session.user_id),
        None,
        None,
    )
    .await;

    let clear = oxploy_auth::create_clear_cookie();
    let mut out = HeaderMap::new();
    out.insert(
        axum::http::header::SET_COOKIE,
        clear.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );
    Ok((out, Json(serde_json::json!({"ok": true}))))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- AdminSetupRequest (Deserialize + Validate) ----

    #[test]
    fn test_admin_setup_request_deserialize_minimal() {
        let raw = r#"{"email":"admin@example.com","password":"longpassword123"}"#;
        let req: AdminSetupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email, "admin@example.com");
        assert_eq!(req.password, "longpassword123");
        assert!(req.name.is_none());
    }

    #[test]
    fn test_admin_setup_request_deserialize_full() {
        let raw = r#"{"email":"admin@example.com","password":"supersecret1","name":"Admin User"}"#;
        let req: AdminSetupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email, "admin@example.com");
        assert_eq!(req.password, "supersecret1");
        assert_eq!(req.name.as_deref(), Some("Admin User"));
    }

    #[test]
    fn test_admin_setup_request_deserialize_null_name() {
        let raw = r#"{"email":"admin@example.com","password":"password123","name":null}"#;
        let req: AdminSetupRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.name.is_none());
    }

    #[test]
    fn test_admin_setup_request_validate_valid() {
        let req = AdminSetupRequest {
            email: "admin@example.com".into(),
            password: "longpassword123".into(),
            name: Some("Admin".into()),
            setup_token: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_admin_setup_request_validate_invalid_email() {
        let req = AdminSetupRequest {
            email: "not-an-email".into(),
            password: "longpassword123".into(),
            name: None,
            setup_token: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_admin_setup_request_validate_password_too_short() {
        let req = AdminSetupRequest {
            email: "admin@example.com".into(),
            password: "short".into(),
            name: None,
            setup_token: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_admin_setup_request_validate_empty_email() {
        let req = AdminSetupRequest {
            email: String::new(),
            password: "longpassword123".into(),
            name: None,
            setup_token: None,
        };
        assert!(req.validate().is_err());
    }

    // ---- AdminSetupResponse (Serialize) ----

    #[test]
    fn test_admin_setup_response_serialize() {
        let resp = AdminSetupResponse {
            user_id: "01JABCDEF0123456789ABCDEF".into(),
            email: "admin@example.com".into(),
            is_admin: true,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["user_id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["email"], "admin@example.com");
        assert_eq!(json["is_admin"], true);
    }
}
