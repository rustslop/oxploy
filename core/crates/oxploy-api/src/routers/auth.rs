//! Authentication endpoints: login, logout, 2FA enrollment/verification, password reset.

#![allow(missing_docs, clippy::format_collect)]

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::http::header::{COOKIE, SET_COOKIE};
use base64::Engine;
use garde::Validate;
use sea_orm::Set;
use serde::Deserialize;

use oxploy_auth::{
    confirm_reset, create_clear_cookie, create_session_cookie, generate_qr_code, generate_secret,
    hash_password, request_reset, verify_password, verify_totp,
};
use oxploy_infra::db::entities::{account, user};
use oxploy_infra::db::services::auth as auth_service;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use tracing::instrument;

/// Login request body.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct LoginRequest {
    /// User email.
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    /// User password.
    #[garde(length(min = 1))]
    pub password: String,
}

/// Login response body.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct LoginResponse {
    /// Whether 2FA is required.
    pub mfa_required: bool,
    /// Whether the user must change their password before accessing other
    /// endpoints (IAM-027).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub force_password_reset: bool,
}

/// Login handler.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/login",
    operation_id = "auth_login",
    tag = "auth",
    request_body = LoginRequest,
    responses((status = OK, body = LoginResponse)),
)]
pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    body.validate()?;
    reject_enforced_sso(&state).await?;
    let user_model =
        if let Some(u) = auth_service::find_user_by_email(&state.db, &body.email).await? {
            u
        } else {
            // Unknown email: burn the same argon2 work so response timing
            // does not reveal which emails are registered.
            burn_password_work(&body.password);
            return Err(ApiError::Unauthorized);
        };

    let account = if let Some(a) =
        auth_service::find_credentials_account_by_user(&state.db, &user_model.id).await?
    {
        a
    } else {
        burn_password_work(&body.password);
        return Err(ApiError::Unauthorized);
    };

    let password_hash = if let Some(h) = account.password {
        h
    } else {
        burn_password_work(&body.password);
        return Err(ApiError::Unauthorized);
    };
    let valid =
        verify_password(&body.password, &password_hash).map_err(|_| ApiError::Unauthorized)?;

    if !valid {
        return Err(ApiError::Unauthorized);
    }

    // Ban status is only revealed AFTER valid credentials — otherwise the
    // 403-vs-401 split would leak whether an arbitrary email is banned.
    ensure_not_banned(&user_model)?;

    // Check if 2FA is enabled
    if user_model.two_factor_enabled == Some(true) {
        let tf = auth_service::find_two_factor_by_user(&state.db, &user_model.id).await?;
        if tf.is_some() {
            return Ok((
                HeaderMap::new(),
                Json(LoginResponse {
                    mfa_required: true,
                    force_password_reset: user_model.force_password_reset,
                }),
            ));
        }
    }

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&user_model.id),
        &user_model.email,
        &user_model.role,
        "auth.login",
        "user",
        Some(&user_model.id),
        None,
        None,
    )
    .await;

    create_session_and_cookie(&state, &headers, user_model.id, user_model.force_password_reset)
        .await
}

/// Reject when `enforceSSO` is enabled platform-wide (auth-org task 4).
///
/// Blocks password, passkey, and social sign-in alike — only SSO flows
/// remain (upstream auth.ts:137-145; self-hosted, not cloud-gated).
async fn reject_enforced_sso(state: &AppState) -> Result<(), ApiError> {
    reject_non_sso_sign_in(state, "password").await
}

/// Reject a sign-in that is not SSO while `enforceSSO` is on. `method` names
/// the one asked for in the refusal, so the answer is true for each of them.
pub(crate) async fn reject_non_sso_sign_in(state: &AppState, method: &str) -> Result<(), ApiError> {
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    if settings.is_some_and(|s| s.enforce_sso) {
        return Err(ApiError::Forbidden(format!(
            "{method} sign-in is disabled: SSO is enforced on this instance"
        )));
    }
    Ok(())
}

/// Uniform failure for 2FA-challenge misses: burns comparable argon2 work
/// (recovery-code branch) so user presence is not timing-observable.
fn challenge_miss(code: &str) -> ApiError {
    static DUMMY_HASHES: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        (0..3)
            .map(|_| oxploy_auth::hash_password("oxploy-timing-equalizer").unwrap_or_default())
            .collect()
    });
    for hash in DUMMY_HASHES.iter() {
        if !hash.is_empty() {
            let _ = verify_password(code, hash);
        }
    }
    ApiError::Unauthorized
}

/// Pre-computed argon2id hash used to equalize timing on user-miss paths.
static DUMMY_PASSWORD_HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    oxploy_auth::hash_password("oxploy-timing-equalizer").unwrap_or_else(|_| String::new())
});

/// Run a dummy argon2 verification so failed lookups cost the same as real
/// ones (anti-enumeration; the result is deliberately discarded).
fn burn_password_work(password: &str) {
    if !DUMMY_PASSWORD_HASH.is_empty() {
        let _ = verify_password(password, &DUMMY_PASSWORD_HASH);
    }
}

/// Reject banned users with a uniform error (no reason leakage).
///
/// Crate-visible: the SSO callback reuses the same expiry-aware check
/// (defer #20 — a plain `banned == true` would also block lapsed bans).
pub(crate) fn ensure_not_banned(user: &user::Model) -> Result<(), ApiError> {
    let banned = user.banned == Some(true)
        && user.ban_expires.is_none_or(|exp| exp > chrono::Utc::now().naive_utc());
    if banned {
        return Err(ApiError::Forbidden("account is banned".into()));
    }
    Ok(())
}

/// Registration request body.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RegisterRequest {
    /// User email.
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    /// User password.
    #[garde(length(min = 8, max = 128))]
    pub password: String,
    /// First name.
    #[garde(length(max = 100))]
    pub first_name: Option<String>,
    /// Last name.
    #[garde(length(max = 100))]
    pub last_name: Option<String>,
    /// Optional organization invitation token; allows registration when public
    /// registration is disabled (IAM-026) and joins the invited organization.
    #[serde(default)]
    #[garde(length(min = 1, max = 128))]
    pub invitation_token: Option<String>,
    /// The setup token the panel printed once when it first started (IAM-037).
    /// Only its holder can register the first administrator.
    #[serde(default)]
    #[garde(length(min = 1, max = 128))]
    pub setup_token: Option<String>,
}

/// Register a new user and create a session.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/register",
    operation_id = "auth_register",
    tag = "auth",
    request_body = RegisterRequest,
    responses((status = OK, body = LoginResponse)),
)]
pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterRequest>,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    body.validate()?;
    reject_enforced_sso(&state).await?;

    // On a fresh panel the first registration makes the administrator, and
    // only the holder of the setup token can make it (IAM-037).
    if oxploy_infra::setup::is_first_run(&state.db)
        .await
        .map_err(crate::routers::admin::setup_error)?
    {
        return register_first_admin(&state, &headers, body).await;
    }

    // Validate any provided invitation token, and enforce the registration
    // toggle (IAM-026).
    use oxploy_infra::db::entities::invitation;
    let valid_invitation = if let Some(ref raw_token) = body.invitation_token {
        let found = invitation::Entity::find_by_id(oxploy_auth::hash_token(raw_token.trim()))
            .one(&state.db)
            .await?;
        let now = chrono::Utc::now().naive_utc();
        found.filter(|inv| {
            inv.status == "pending"
                && inv.expires_at >= now
                && inv.email.eq_ignore_ascii_case(&body.email)
        })
    } else {
        None
    };

    let registration_enabled = crate::routers::settings::is_registration_enabled(&state.db).await?;
    if !registration_enabled && valid_invitation.is_none() {
        return Err(ApiError::Forbidden("public registration is disabled".into()));
    }
    if body.invitation_token.is_some() && valid_invitation.is_none() {
        return Err(ApiError::BadRequest("invalid or expired invitation".into()));
    }

    // Check if user already exists
    if auth_service::find_user_by_email(&state.db, &body.email).await?.is_some() {
        return Err(ApiError::Conflict("Email already registered".into()));
    }

    let password_hash =
        hash_password(&body.password).map_err(|e| ApiError::Internal(e.to_string()))?;

    use sea_orm::{ActiveModelTrait, TransactionTrait};
    let txn = state.db.begin().await?;

    let mut created = auth_service::create_user(&txn, body.email.clone(), false).await?;
    if body.first_name.is_some() || body.last_name.is_some() {
        let mut active: user::ActiveModel = created.into();
        if let Some(first_name) = body.first_name {
            active.first_name = Set(first_name);
        }
        if let Some(last_name) = body.last_name {
            active.last_name = Set(last_name);
        }
        created = active.update(&txn).await?;
    }

    auth_service::create_account(
        &txn,
        created.id.clone(),
        "credentials".to_string(),
        body.email,
        Some(password_hash),
    )
    .await?;

    if let Some(inv) = valid_invitation {
        crate::routers::organization::create_member_row_in_txn(
            &txn,
            &inv.organization_id,
            &created.id,
            inv.role.as_deref().unwrap_or("member"),
        )
        .await?;
        let mut used: invitation::ActiveModel = inv.into();
        used.status = Set("accepted".to_owned());
        used.update(&txn).await?;
    }

    txn.commit().await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&created.id),
        &created.email,
        &created.role,
        "auth.register",
        "user",
        Some(&created.id),
        None,
        None,
    )
    .await;

    create_session_and_cookie(&state, &headers, created.id, false).await
}

/// Register the first administrator of a fresh panel (IAM-037).
///
/// The setup token is required and is spent with the administrator, who owns
/// the default organization, all in one transaction.
#[instrument(skip_all)]
async fn register_first_admin(
    state: &AppState,
    headers: &HeaderMap,
    body: RegisterRequest,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    use crate::routers::admin::{SETUP_TOKEN_REQUIRED, setup_error};
    use sea_orm::ActiveModelTrait;

    if auth_service::find_user_by_email(&state.db, &body.email).await?.is_some() {
        return Err(ApiError::Conflict("Email already registered".into()));
    }
    let RegisterRequest {
        email,
        password,
        first_name,
        last_name,
        invitation_token: _,
        setup_token,
    } = body;
    let Some(token) = setup_token.as_deref().map(str::trim).filter(|t| !t.is_empty()) else {
        return Err(ApiError::Forbidden(SETUP_TOKEN_REQUIRED.to_owned()));
    };

    let password_hash = hash_password(&password).map_err(|e| ApiError::Internal(e.to_string()))?;
    let created = oxploy_infra::setup::create_admin_user(
        &state.db,
        email,
        password_hash,
        oxploy_infra::setup::DEFAULT_ORGANIZATION_NAME,
        Some(token),
    )
    .await
    .map_err(setup_error)?;

    if first_name.is_some() || last_name.is_some() {
        let stored = auth_service::find_user_by_id(&state.db, &created.user_id)
            .await?
            .ok_or(ApiError::Unauthorized)?;
        let mut active: user::ActiveModel = stored.into();
        if let Some(first_name) = first_name {
            active.first_name = Set(first_name);
        }
        if let Some(last_name) = last_name {
            active.last_name = Set(last_name);
        }
        active.update(&state.db).await?;
    }

    crate::routers::admin::record_auth_audit(
        &state.db,
        Some(&created.organization_id),
        Some(&created.user_id),
        &created.email,
        "admin",
        "auth.register",
        "user",
        Some(&created.user_id),
        None,
        None,
    )
    .await;

    create_session_and_cookie(state, headers, created.user_id, false).await
}

/// Logout handler: revoke the session carried by the cookie, then clear it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/logout",
    operation_id = "auth_logout",
    tag = "auth",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    _auth: AuthUser,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    // Revoke the session server-side (cookie clearing alone would leave the
    // token valid until expiry).
    if let Some(cookie_header) = headers.get(COOKIE).and_then(|v| v.to_str().ok())
        && let Some(token) = oxploy_auth::extract_session_token(cookie_header)
        && let Some(session) =
            auth_service::find_session_by_token(&state.db, &oxploy_auth::hash_session_token(token))
                .await?
    {
        auth_service::revoke_session(&state.db, &session.id).await?;
        crate::routers::admin::record_auth_audit(
            &state.db,
            session.active_organization_id.as_deref(),
            Some(&session.user_id),
            "",
            "",
            "auth.logout",
            "session",
            Some(&session.id),
            None,
            None,
        )
        .await;
    }

    let clear_cookie = create_clear_cookie();
    let mut headers = HeaderMap::new();
    headers.insert(
        SET_COOKIE,
        clear_cookie.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );
    Ok((headers, Json(serde_json::json!({"ok": true}))))
}

/// 2FA enrollment request.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct Enroll2faRequest {
    /// User password for verification.
    #[garde(length(min = 1))]
    pub password: String,
}

/// 2FA enrollment response.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct Enroll2faResponse {
    /// Base32 TOTP secret.
    pub secret: String,
    /// QR code SVG as base64.
    pub qr_svg_b64: String,
    /// Recovery codes.
    pub recovery_codes: Vec<String>,
}

/// Start 2FA enrollment.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/2fa/enroll",
    operation_id = "auth_enroll_2fa",
    tag = "auth",
    request_body = Enroll2faRequest,
    responses((status = OK, body = Enroll2faResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn enroll_2fa(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Enroll2faRequest>,
) -> Result<Json<Enroll2faResponse>, ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let account = auth_service::find_credentials_account_by_user(&state.db, &user_model.id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let password_hash = account.password.ok_or(ApiError::Unauthorized)?;
    let valid =
        verify_password(&body.password, &password_hash).map_err(|_| ApiError::Unauthorized)?;
    if !valid {
        return Err(ApiError::Unauthorized);
    }

    let secret = generate_secret().map_err(|e| ApiError::Internal(e.to_string()))?;
    let qr_bytes = generate_qr_code(&secret, "Oxploy", &user_model.email)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let qr_svg_b64 = base64::engine::general_purpose::STANDARD.encode(&qr_bytes);

    let recovery_codes: Vec<String> = (0..10).map(|_| generate_recovery_code()).collect();

    let hashed_codes: Vec<String> =
        recovery_codes.iter().map(|c| hash_password(c).unwrap_or_default()).collect();
    let backup_codes_json = serde_json::to_string(&hashed_codes).unwrap_or_default();

    // J-1: kill any previous generation BEFORE inserting the new one, so
    // old TOTP secrets and recovery codes are not redeemable after
    // re-enrollment. The unique(user_id) index (m20250912_000001) makes a
    // missed delete fail loudly instead of silently keeping both.
    auth_service::delete_two_factor_by_user(&state.db, &user_model.id).await?;
    // Seal the TOTP seed at rest (P15.S03); with no data key it is stored as
    // it is, as every other sealed column behaves. The enrollment response
    // above/below still returns the plaintext seed the user copies into
    // their authenticator app. Recovery codes are already hashed.
    let sealed_secret = crypto::encrypt_value(state.encryption_key.as_deref(), &secret)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    auth_service::create_two_factor(&state.db, user_model.id, sealed_secret, backup_codes_json)
        .await?;

    Ok(Json(Enroll2faResponse { secret, qr_svg_b64, recovery_codes }))
}

/// Verify 2FA code and enable TOTP.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct Verify2faRequest {
    /// TOTP code.
    #[garde(length(min = 6, max = 8))]
    pub code: String,
}

/// Verify and enable 2FA.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/2fa/verify",
    operation_id = "auth_verify_2fa",
    tag = "auth",
    request_body = Verify2faRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn verify_2fa(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Verify2faRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let tf = auth_service::find_two_factor_by_user(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    // Open the sealed seed first (legacy plaintext rows pass through).
    let secret = crypto::decrypt_value(state.encryption_key.as_deref(), &tf.secret)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let valid =
        verify_totp(&secret, &body.code).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    if !valid {
        return Err(ApiError::Unauthorized);
    }

    let update = user::ActiveModel {
        id: Set(auth.user_id()),
        two_factor_enabled: Set(Some(true)),
        ..Default::default()
    };
    auth_service::update_user(&state.db, &auth.user_id(), update).await?;

    Ok(Json(serde_json::json!({"enabled": true})))
}

/// 2FA challenge (during login).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct Challenge2faRequest {
    /// TOTP code or recovery code.
    #[garde(length(min = 1))]
    pub code: String,
    /// User email (identifies which user to verify).
    #[garde(email)]
    pub email: String,
}

/// Respond to 2FA challenge.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/2fa/challenge",
    operation_id = "auth_challenge_2fa",
    tag = "auth",
    request_body = Challenge2faRequest,
    responses((status = OK, body = LoginResponse)),
)]
pub async fn challenge_2fa(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Challenge2faRequest>,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    body.validate()?;
    reject_enforced_sso(&state).await?;
    let (user_model, tf) = match auth_service::find_user_by_email(&state.db, &body.email).await? {
        Some(u) if u.two_factor_enabled == Some(true) => {
            match auth_service::find_two_factor_by_user(&state.db, &u.id).await? {
                Some(tf) => (u, tf),
                None => return Err(challenge_miss(&body.code)),
            }
        }
        _ => return Err(challenge_miss(&body.code)),
    };

    // Try TOTP code. A seed that cannot be opened (wrong data key) counts
    // as a miss here, not a refusal: the recovery codes below must still
    // be redeemable. Legacy plaintext seeds pass through unchanged.
    let totp_secret =
        crypto::decrypt_value(state.encryption_key.as_deref(), &tf.secret).unwrap_or_default();
    if verify_totp(&totp_secret, &body.code).unwrap_or(false) {
        // Ban status only after the code proves credential possession.
        ensure_not_banned(&user_model)?;
        return create_session_and_cookie(
            &state,
            &headers,
            user_model.id,
            user_model.force_password_reset,
        )
        .await;
    }

    // Try recovery code — single-use AND atomic: the consumption is a
    // conditional UPDATE (backup_codes still equals the blob we verified
    // against), so concurrent redemptions of the same code cannot both win.
    let hashed_codes: Vec<String> = serde_json::from_str(&tf.backup_codes).unwrap_or_default();
    for (index, hash) in hashed_codes.iter().enumerate() {
        if verify_password(&body.code, hash).unwrap_or(false) {
            ensure_not_banned(&user_model)?;
            let mut remaining = hashed_codes.clone();
            remaining.remove(index);
            let remaining_json = serde_json::to_string(&remaining).unwrap_or_default();
            match auth_service::replace_backup_codes_if_unchanged(
                &state.db,
                &tf.id,
                &tf.backup_codes,
                &remaining_json,
            )
            .await
            {
                Ok(true) => {}
                Ok(false) => {
                    // Another redemption of the same blob won the race; the
                    // code must be treated as already consumed.
                    return Err(challenge_miss(&body.code));
                }
                Err(e) => {
                    tracing::error!(
                        two_factor_id = %tf.id,
                        error = %e,
                        "failed to consume used recovery code — refusing login"
                    );
                    return Err(ApiError::Unauthorized);
                }
            }
            return create_session_and_cookie(
                &state,
                &headers,
                user_model.id,
                user_model.force_password_reset,
            )
            .await;
        }
    }

    // Wrong code: burn the same padding work as the user-miss paths so
    // response timing does not distinguish 2FA-enabled emails.
    Err(challenge_miss(&body.code))
}

/// Disable 2FA request.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct Disable2faRequest {
    /// User password for verification.
    #[garde(length(min = 1))]
    pub password: String,
}

/// Disable 2FA for current user.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/2fa/disable",
    operation_id = "auth_disable_2fa",
    tag = "auth",
    request_body = Disable2faRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn disable_2fa(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Disable2faRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let account = auth_service::find_credentials_account_by_user(&state.db, &user_model.id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let password_hash = account.password.ok_or(ApiError::Unauthorized)?;
    let valid =
        verify_password(&body.password, &password_hash).map_err(|_| ApiError::Unauthorized)?;
    if !valid {
        return Err(ApiError::Unauthorized);
    }

    let update = user::ActiveModel {
        id: Set(auth.user_id()),
        two_factor_enabled: Set(Some(false)),
        ..Default::default()
    };
    auth_service::update_user(&state.db, &auth.user_id(), update).await?;

    // J-1: disabling must destroy the stored generation, not just flip the
    // user flag — otherwise a later re-enroll could leave both generations
    // redeemable.
    auth_service::delete_two_factor_by_user(&state.db, &auth.user_id()).await?;

    Ok(Json(serde_json::json!({"disabled": true})))
}

/// Create a session and return it as a cookie header.
///
/// Records the client IP and user agent on the session row (auth-org task 5).
pub(crate) async fn create_session_and_cookie(
    state: &AppState,
    headers: &HeaderMap,
    user_id: String,
    force_password_reset: bool,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    let (token, _expires_at) = crate::routers::admin::create_full_session(
        &state.db,
        &user_id,
        crate::routers::admin::client_ip(headers),
        crate::routers::admin::user_agent(headers),
        None,
        None,
    )
    .await?;

    // Always `__Host-oxploy_session` + Secure (CLAUDE.md binding rule);
    // browsers accept Secure cookies on http://localhost for local dev.
    let cookie = create_session_cookie(&token);
    let mut headers = HeaderMap::new();
    headers.insert(
        SET_COOKIE,
        cookie.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );

    Ok((headers, Json(LoginResponse { mfa_required: false, force_password_reset })))
}

/// Generate a random 8-character recovery code.
fn generate_recovery_code() -> String {
    let bytes: [u8; 4] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod recovery_code_tests {
    use super::*;

    /// A used recovery code must be consumed: the stored hash list shrinks
    /// by exactly the used entry and survives the JSON round-trip performed
    /// by `challenge_2fa` when persisting the remaining codes.
    #[test]
    fn used_recovery_code_is_consumed_from_stored_list() {
        let hashed: Vec<String> =
            (0..3).map(|i| hash_password(&format!("code{i}")).unwrap_or_default()).collect();

        // challenge_2fa consumption path: remove the matched index.
        let mut remaining = hashed.clone();
        remaining.remove(1);

        let json = serde_json::to_string(&remaining).expect("serialize remaining codes");
        let parsed: Vec<String> = serde_json::from_str(&json).expect("deserialize remaining codes");

        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], hashed[0]);
        assert_eq!(parsed[1], hashed[2]);
        // The consumed code's hash is gone.
        assert!(!parsed.contains(&hashed[1]));
    }
}

// ---------------------------------------------------------------------------
// Password reset
// ---------------------------------------------------------------------------

/// Request password reset (forgot password).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ForgotPasswordRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
}

/// Handle forgot-password request.
///
/// Generates a reset token, stores the hash on the account record, and
/// sends the reset URL via email. The token is **never** returned in the
/// HTTP response to prevent leakage through logs, browser history, or
/// refer(r)er headers.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/forgot-password",
    operation_id = "auth_forgot_password",
    tag = "auth",
    request_body = ForgotPasswordRequest,
    responses((status = OK, body = Object)),
)]
pub async fn forgot_password(
    State(state): State<AppState>,
    Json(body): Json<ForgotPasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_email(&state.db, &body.email).await?;

    if let Some(user) = user_model {
        let reset = request_reset(state.config.admin_url());

        // Store token hash and expiry on the credentials account
        if let Some(acct) =
            auth_service::find_credentials_account_by_user(&state.db, &user.id).await?
        {
            let update = account::ActiveModel {
                id: Set(acct.id),
                reset_password_token: Set(Some(reset.token_hash)),
                reset_password_expires_at: Set(Some(reset.expires_at.to_string())),
                ..Default::default()
            };
            auth_service::update_credentials_account(&state.db, update).await?;
        }

        // Attempt to send the reset URL via email if SMTP is configured.
        if let Err(e) = send_password_reset_email(&state, &body.email, &reset.reset_url).await {
            tracing::warn!(error = %e, "failed to send password reset email — user will not receive the link via email");
        }
    }

    // Always return the same generic response to prevent user enumeration.
    Ok(Json(serde_json::json!({
        "ok": true,
        "message": "If the email exists, a reset link has been sent.",
    })))
}

/// Reset password with token.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ResetPasswordRequest {
    #[garde(length(min = 1))]
    pub token: String,
    #[garde(length(min = 8, max = 128))]
    pub password: String,
}

/// Handle password reset submission.
///
/// Verifies the reset token and updates the user's password.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/reset-password",
    operation_id = "auth_reset_password",
    tag = "auth",
    request_body = ResetPasswordRequest,
    responses((status = OK, body = Object)),
)]
pub async fn reset_password(
    State(state): State<AppState>,
    Json(body): Json<ResetPasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    // Find all accounts that have a reset token and try to match
    let accounts = auth_service::find_accounts_with_reset_token(&state.db).await?;

    let mut found: Option<(
        oxploy_infra::db::entities::account::Model,
        oxploy_auth::ResetConfirmation,
    )> = None;
    for acct in accounts {
        let stored_hash = acct.reset_password_token.as_deref().unwrap_or("");
        let expires_str = acct.reset_password_expires_at.as_deref().unwrap_or("");
        if stored_hash.is_empty() || expires_str.is_empty() {
            continue;
        }
        let Ok(expires_at) = parse_expiry(expires_str) else { continue };
        if let Ok(confirmation) =
            confirm_reset(stored_hash, &body.token, expires_at, &body.password)
        {
            found = Some((acct, confirmation));
            break;
        }
    }

    let (acct, confirmation) =
        found.ok_or_else(|| ApiError::BadRequest("Invalid or expired reset token".into()))?;

    // Update password on the account and clear any pending forced reset.
    use sea_orm::TransactionTrait;
    let txn = state.db.begin().await?;
    let update = account::ActiveModel {
        id: Set(acct.id.clone()),
        password: Set(Some(confirmation.new_password_hash)),
        reset_password_token: Set(None),
        reset_password_expires_at: Set(None),
        ..Default::default()
    };
    auth_service::update_credentials_account(&txn, update).await?;
    let user_update = user::ActiveModel {
        id: Set(acct.user_id.clone()),
        force_password_reset: Set(false),
        ..Default::default()
    };
    auth_service::update_user(&txn, &acct.user_id, user_update).await?;
    txn.commit().await?;

    tracing::info!(user_id = %acct.user_id, "password reset completed");

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request email verification.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SendVerificationRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
}

/// Send an email verification link.
///
/// Generates a verification token, stores the hash on the account record, and
/// sends the verification URL via email. Always returns the same generic
/// response to prevent user enumeration.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/send-verification",
    operation_id = "auth_send_verification",
    tag = "auth",
    request_body = SendVerificationRequest,
    responses((status = OK, body = Object)),
)]
pub async fn send_verification(
    State(state): State<AppState>,
    Json(body): Json<SendVerificationRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_email(&state.db, &body.email).await?;

    if let Some(user) = user_model {
        let token = oxploy_auth::verification::generate_email_verification_token();
        let verify_url = oxploy_auth::verification::build_verification_url(
            state.config.admin_url(),
            oxploy_auth::verification::VerificationKind::EmailVerification,
            &token.raw,
        );

        if let Some(acct) =
            auth_service::find_credentials_account_by_user(&state.db, &user.id).await?
        {
            let update = account::ActiveModel {
                id: Set(acct.id),
                confirmation_token: Set(Some(token.hash)),
                confirmation_expires_at: Set(Some(token.expires_at.to_string())),
                ..Default::default()
            };
            auth_service::update_credentials_account(&state.db, update).await?;
        }

        if let Err(e) = send_verification_email_helper(&state, &body.email, &verify_url).await {
            tracing::warn!(error = %e, "failed to send verification email");
        }
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "message": "If the email exists, a verification link has been sent.",
    })))
}

/// Verify email address with token.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct VerifyEmailRequest {
    #[garde(length(min = 1))]
    pub token: String,
}

/// Confirm email verification.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/verify-email",
    operation_id = "auth_verify_email",
    tag = "auth",
    request_body = VerifyEmailRequest,
    responses((status = OK, body = Object)),
)]
pub async fn verify_email(
    State(state): State<AppState>,
    Json(body): Json<VerifyEmailRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;

    let accounts = auth_service::find_accounts_with_confirmation_token(&state.db).await?;

    let mut found_user_id: Option<String> = None;
    for acct in accounts {
        let stored_hash = acct.confirmation_token.as_deref().unwrap_or("");
        let expires_str = acct.confirmation_expires_at.as_deref().unwrap_or("");
        if stored_hash.is_empty() || expires_str.is_empty() {
            continue;
        }
        let Ok(expires_at) = parse_expiry(expires_str) else { continue };
        if oxploy_auth::verification::verify_token(stored_hash, &body.token, expires_at).is_ok() {
            let update = account::ActiveModel {
                id: Set(acct.id),
                confirmation_token: Set(None),
                confirmation_expires_at: Set(None),
                ..Default::default()
            };
            auth_service::update_credentials_account(&state.db, update).await?;
            found_user_id = Some(acct.user_id);
            break;
        }
    }

    let user_id = found_user_id
        .ok_or_else(|| ApiError::BadRequest("Invalid or expired verification token".into()))?;

    let uid = user_id.clone();
    let update =
        user::ActiveModel { id: Set(user_id), email_verified: Set(true), ..Default::default() };
    auth_service::update_user(&state.db, &uid, update).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Generate backup codes for 2FA.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BackupCodesRequest {
    #[garde(length(min = 1))]
    pub password: String,
}

/// Regenerate backup codes.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/2fa/backup-codes",
    operation_id = "auth_generate_backup_codes",
    tag = "auth",
    request_body = BackupCodesRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn generate_backup_codes(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<BackupCodesRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let account = auth_service::find_credentials_account_by_user(&state.db, &user_model.id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let password_hash = account.password.ok_or(ApiError::Unauthorized)?;
    let valid =
        verify_password(&body.password, &password_hash).map_err(|_| ApiError::Unauthorized)?;
    if !valid {
        return Err(ApiError::Unauthorized);
    }

    let tf = auth_service::find_two_factor_by_user(&state.db, &auth.user_id())
        .await?
        .ok_or_else(|| ApiError::BadRequest("2FA not enrolled".into()))?;

    let recovery_codes: Vec<String> = (0..10).map(|_| generate_recovery_code()).collect();
    let hashed_codes: Vec<String> =
        recovery_codes.iter().map(|c| hash_password(c).unwrap_or_default()).collect();
    let backup_codes_json = serde_json::to_string(&hashed_codes).unwrap_or_default();

    auth_service::update_two_factor_backup_codes(&state.db, &tf.id, backup_codes_json).await?;

    Ok(Json(serde_json::json!({
        "backup_codes": recovery_codes,
    })))
}

/// Parse an ISO 8601 expiry string.
fn parse_expiry(s: &str) -> Result<time::OffsetDateTime, ApiError> {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
        .map_err(|_| ApiError::BadRequest("invalid expiry".into()))
}

// ---------------------------------------------------------------------------
// Social OAuth sign-in & account linking (IAM-014, IAM-015)
// ---------------------------------------------------------------------------

/// Query params for starting an OAuth flow.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct OAuthAuthorizeQuery {
    /// Initiated from an authenticated session: link instead of sign-in.
    pub link: Option<bool>,
}

/// Start a social OAuth flow: returns the provider authorization URL.
///
/// The `state` is HMAC-signed and carries the canonical provider slug (and the
/// linking user id when `?link=true` and the caller is authenticated), so the
/// public callback cannot be redirected to another provider or used to link an
/// arbitrary account.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/auth/oauth/{provider}",
    operation_id = "auth_oauth_authorize",
    tag = "auth",
    params(("provider" = String, Path), OAuthAuthorizeQuery),
    responses((status = OK, body = Object)),
)]
pub async fn oauth_authorize(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider_name): Path<String>,
    Query(query): Query<OAuthAuthorizeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    reject_enforced_sso(&state).await?;
    let active =
        crate::routers::oauth_settings::resolve_active_provider(&state, &provider_name).await?;

    let mut link_user_id = None;
    if query.link.unwrap_or(false) {
        // Only authenticated users can start a link flow.
        if let Some(cookie_header) = headers.get(COOKIE).and_then(|v| v.to_str().ok())
            && let Some(token) = oxploy_auth::extract_session_token(cookie_header)
            && let Some(session) = auth_service::find_session_by_token(
                &state.db,
                &oxploy_auth::hash_session_token(token),
            )
            .await?
        {
            link_user_id = Some(session.user_id);
        }
        if link_user_id.is_none() {
            return Err(ApiError::Unauthorized);
        }
    }

    let state_token = oxploy_auth::sign_state(&oxploy_auth::SsoStatePayload::new(
        active.spec.id.to_owned(),
        link_user_id,
    ));
    let redirect_uri = active.config.redirect_uri.clone().unwrap_or_else(|| {
        crate::routers::oauth_settings::default_redirect_uri(&state, active.spec.id)
    });

    let url = oxploy_domain::oauth::build_authorize_url(
        &active.endpoints,
        &active.client_id,
        &redirect_uri,
        &state_token,
    );

    Ok(Json(serde_json::json!({"redirect_url": url})))
}

/// Query params for the OAuth callback.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct OAuthCallbackQuery {
    pub code: String,
    pub state: String,
}

async fn resolve_verified_oauth_email(
    http: &reqwest::Client,
    active: &crate::routers::oauth_settings::ActiveOAuthProvider,
    access_token: &str,
    raw_userinfo: &serde_json::Value,
) -> Result<String, ApiError> {
    use oxploy_domain::oauth::{
        BitbucketEmailsResponse, EmailVerificationStrategy, GitHubEmailEntry, OAuthEmailError,
        extract_verified_email_from_userinfo, pick_primary_verified_bitbucket_email,
        pick_primary_verified_github_email,
    };

    match active.spec.email_verification {
        EmailVerificationStrategy::GitHubEmails => {
            let emails_url = active
                .endpoints
                .emails_url
                .as_deref()
                .ok_or_else(|| ApiError::Internal("github emails endpoint missing".into()))?;
            let emails: Vec<GitHubEmailEntry> = http
                .get(emails_url)
                .bearer_auth(access_token)
                .header("User-Agent", "oxploy")
                .header(reqwest::header::ACCEPT, "application/json")
                .send()
                .await
                .map_err(|e| ApiError::Upstream(format!("github emails fetch failed: {e}")))?
                .error_for_status()
                .map_err(|e| ApiError::Upstream(format!("github emails fetch failed: {e}")))?
                .json()
                .await
                .map_err(|e| ApiError::Upstream(format!("github emails parse failed: {e}")))?;
            pick_primary_verified_github_email(&emails).ok_or_else(|| {
                ApiError::Forbidden(
                    "GitHub reports no verified primary email — verify an email address on GitHub first"
                        .into(),
                )
            })
        }
        EmailVerificationStrategy::BitbucketEmails => {
            let emails_url =
                active.endpoints.emails_url.as_deref().ok_or_else(|| {
                    ApiError::Internal("bitbucket emails endpoint missing".into())
                })?;
            let payload: BitbucketEmailsResponse = http
                .get(emails_url)
                .bearer_auth(access_token)
                .header("User-Agent", "oxploy")
                .header(reqwest::header::ACCEPT, "application/json")
                .send()
                .await
                .map_err(|e| ApiError::Upstream(format!("bitbucket emails fetch failed: {e}")))?
                .error_for_status()
                .map_err(|e| ApiError::Upstream(format!("bitbucket emails fetch failed: {e}")))?
                .json()
                .await
                .map_err(|e| ApiError::Upstream(format!("bitbucket emails parse failed: {e}")))?;
            pick_primary_verified_bitbucket_email(&payload).ok_or_else(|| {
                ApiError::Forbidden(
                    "Bitbucket reports no verified primary email — verify an email address on Bitbucket first"
                        .into(),
                )
            })
        }
        EmailVerificationStrategy::OidcEmailVerified
        | EmailVerificationStrategy::DiscordVerified
        | EmailVerificationStrategy::GitLabConfirmedAt
        | EmailVerificationStrategy::AzureUpnOrVerified => {
            extract_verified_email_from_userinfo(active.spec, raw_userinfo).map_err(|err| match err
            {
                OAuthEmailError::Unverified => ApiError::Forbidden(err.to_string()),
                OAuthEmailError::Missing => ApiError::Upstream(err.to_string()),
                OAuthEmailError::RequiresEmailsEndpoint => ApiError::Internal(err.to_string()),
            })
        }
    }
}

async fn find_user_by_email_ci(
    db: &sea_orm::DatabaseConnection,
    email_lower: &str,
) -> Result<Option<user::Model>, sea_orm::DbErr> {
    if let Some(found) = auth_service::find_user_by_email(db, email_lower).await? {
        return Ok(Some(found));
    }
    use sea_orm::sea_query::{Expr, Func};
    user::Entity::find()
        .filter(Expr::expr(Func::lower(Expr::col(user::Column::Email))).eq(email_lower))
        .one(db)
        .await
}

/// Handle the OAuth callback: exchange the code, verify the provider-attested
/// email, find-or-create/link the account, and issue a session cookie.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/auth/oauth/{provider}/callback",
    operation_id = "auth_oauth_callback",
    tag = "auth",
    params(("provider" = String, Path), OAuthCallbackQuery),
    responses((status = OK, body = Object)),
)]
pub async fn oauth_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider_name): Path<String>,
    Query(query): Query<OAuthCallbackQuery>,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    reject_enforced_sso(&state).await?;
    let active =
        crate::routers::oauth_settings::resolve_active_provider(&state, &provider_name).await?;

    let payload = oxploy_auth::verify_state(&query.state, active.spec.id)
        .map_err(|_| ApiError::BadRequest("invalid or expired state".into()))?;
    let redirect_uri = active.config.redirect_uri.clone().unwrap_or_else(|| {
        crate::routers::oauth_settings::default_redirect_uri(&state, active.spec.id)
    });

    let http = reqwest::Client::new();
    let token_resp = http
        .post(&active.endpoints.token_url)
        .header(reqwest::header::ACCEPT, "application/json")
        .header("User-Agent", "oxploy")
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", query.code.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("client_id", active.client_id.as_str()),
            ("client_secret", active.client_secret.as_str()),
        ])
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("token exchange failed: {e}")))?;
    if !token_resp.status().is_success() {
        return Err(ApiError::Upstream(format!("token exchange returned {}", token_resp.status())));
    }
    let tokens: serde_json::Value = token_resp
        .json()
        .await
        .map_err(|e| ApiError::Upstream(format!("token response parse failed: {e}")))?;
    let access_token = tokens
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::Upstream("no access_token in token response".into()))?;

    let raw_userinfo: serde_json::Value = http
        .get(&active.endpoints.userinfo_url)
        .bearer_auth(access_token)
        .header("User-Agent", "oxploy")
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("userinfo fetch failed: {e}")))?
        .error_for_status()
        .map_err(|e| ApiError::Upstream(format!("userinfo fetch failed: {e}")))?
        .json()
        .await
        .map_err(|e| ApiError::Upstream(format!("userinfo parse failed: {e}")))?;

    let provider_user_id =
        oxploy_domain::oauth::extract_provider_user_id(active.spec, &raw_userinfo).ok_or_else(
            || ApiError::Upstream("provider did not return a user identifier".into()),
        )?;

    if active.spec.id == "google"
        && !oxploy_domain::oauth::google_workspace_allowed(
            active.config.tenant.as_deref(),
            &raw_userinfo,
        )
    {
        return Err(ApiError::Forbidden(
            "Google account is not in the configured Workspace".into(),
        ));
    }

    // Strict email verification (IAM-015): only a provider-VERIFIED address
    // may link to an existing account or create one, preventing account
    // takeover via an unverified email on the IdP.
    let email = resolve_verified_oauth_email(&http, &active, access_token, &raw_userinfo).await?;

    let provider_account_id =
        oxploy_domain::oauth::identity_key(active.spec, &active.config, &provider_user_id);
    let existing_link = account::Entity::find()
        .filter(account::Column::ProviderId.eq(&provider_account_id))
        .one(&state.db)
        .await?;

    // Link mode: attach the provider identity to the authenticated user from
    // the signed state; otherwise look up an existing link first, then
    // find-or-create by verified email.
    let user_model = if let Some(link_user_id) = payload.user_id {
        if let Some(ref link) = existing_link
            && link.user_id != link_user_id
        {
            return Err(ApiError::Conflict(
                "this OAuth identity is already linked to another account".into(),
            ));
        }
        auth_service::find_user_by_id(&state.db, &link_user_id)
            .await?
            .ok_or(ApiError::Unauthorized)?
    } else if let Some(ref link) = existing_link {
        auth_service::find_user_by_id(&state.db, &link.user_id)
            .await?
            .ok_or(ApiError::Unauthorized)?
    } else if let Some(u) = find_user_by_email_ci(&state.db, &email).await? {
        u
    } else {
        let user_count = auth_service::count_users(&state.db).await?;
        let is_admin = user_count == 0;
        if !is_admin && !crate::routers::settings::is_registration_enabled(&state.db).await? {
            return Err(ApiError::Forbidden("public registration is disabled".into()));
        }
        let created = auth_service::create_user(&state.db, email.clone(), is_admin).await?;
        let mut active_user: user::ActiveModel = created.into();
        active_user.email_verified = Set(true);
        use sea_orm::ActiveModelTrait;
        active_user.update(&state.db).await?
    };
    ensure_not_banned(&user_model)?;

    // Persist the provider-account link (idempotent — one row per identity).
    if existing_link.is_none() {
        auth_service::create_account(
            &state.db,
            user_model.id.clone(),
            provider_account_id,
            email,
            None,
        )
        .await?;
    }

    let (token, _exp) = crate::routers::admin::create_full_session(
        &state.db,
        &user_model.id,
        crate::routers::admin::client_ip(&headers),
        crate::routers::admin::user_agent(&headers),
        None,
        None,
    )
    .await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&user_model.id),
        &user_model.email,
        &user_model.role,
        "auth.oauth_login",
        "user",
        Some(&user_model.id),
        Some(active.spec.id),
        None,
    )
    .await;

    let cookie = create_session_cookie(&token);
    let mut out = HeaderMap::new();
    out.insert(
        SET_COOKIE,
        cookie.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );
    Ok((
        out,
        Json(serde_json::json!({"ok": true, "user_id": user_model.id, "provider": active.spec.id})),
    ))
}

/// OAuth unit tests kept in sync with the table-driven registry in `oxploy-domain::oauth`.
#[cfg(test)]
mod oauth_tests {
    use super::*;

    #[test]
    fn urlencode_encodes_specials() {
        assert_eq!(oxploy_domain::oauth::urlencode("a b/c?d=e&f"), "a%20b%2Fc%3Fd%3De%26f");
        assert_eq!(oxploy_domain::oauth::urlencode("plain-1_2.3~4"), "plain-1_2.3~4");
    }

    #[test]
    fn unsupported_provider_rejected() {
        assert!(oxploy_domain::oauth::find_oauth_provider("nope").is_none());
        assert!(oxploy_domain::oauth::find_oauth_provider("github").is_some());
        assert!(oxploy_domain::oauth::find_oauth_provider("google").is_some());
    }

    #[test]
    fn social_user_info_parse_github_shape() {
        let spec = oxploy_domain::oauth::find_oauth_provider("github").unwrap();
        let raw: serde_json::Value =
            serde_json::from_str(r#"{"id":12345,"email":"o@GitHub.com"}"#).unwrap();
        assert_eq!(
            oxploy_domain::oauth::extract_provider_user_id(spec, &raw).as_deref(),
            Some("12345")
        );
    }

    #[test]
    fn ensure_not_banned_blocks_active_and_permanent_bans() {
        let mut u = test_user();
        u.banned = Some(true);
        u.ban_expires = None;
        assert!(ensure_not_banned(&u).is_err());

        u.ban_expires = Some(chrono::Utc::now().naive_utc() + chrono::TimeDelta::days(1));
        assert!(ensure_not_banned(&u).is_err());
    }

    #[test]
    fn ensure_not_banned_allows_expired_ban_and_unbanned() {
        let mut u = test_user();
        u.banned = Some(true);
        u.ban_expires = Some(chrono::Utc::now().naive_utc() - chrono::TimeDelta::days(1));
        assert!(ensure_not_banned(&u).is_ok());

        u.banned = Some(false);
        u.ban_expires = None;
        assert!(ensure_not_banned(&u).is_ok());
    }

    fn test_user() -> user::Model {
        user::Model {
            id: "u".into(),
            first_name: String::new(),
            last_name: String::new(),
            is_registered: true,
            expiration_date: String::new(),
            created_at_text: String::new(),
            created_at_ts: chrono::Utc::now().naive_utc(),
            two_factor_enabled: None,
            email: "u@a.c".into(),
            email_verified: false,
            image: None,
            banned: None,
            ban_reason: None,
            ban_expires: None,
            updated_at: chrono::Utc::now().naive_utc(),
            role: "user".into(),
            enable_paid_features: false,
            allow_impersonation: false,
            enable_enterprise_features: false,
            license_key: None,
            is_valid_enterprise_license: false,
            stripe_customer_id: None,
            stripe_subscription_id: None,
            servers_quantity: 1,
            send_invoice_notifications: false,
            is_enterprise_cloud: false,
            bookmarked_templates: None,
            onboarding_completed_at: None,
            force_password_reset: false,
        }
    }
}

/// Send a password reset email using the first configured SMTP channel.
///
/// Looks up email notification configs from the DB and uses the first one
/// to send a password reset link to the requesting user.
async fn send_password_reset_email(
    state: &AppState,
    to: &str,
    reset_url: &str,
) -> Result<(), String> {
    use oxploy_infra::db::entities::email_notification;
    use sea_orm::EntityTrait;

    let email_config = email_notification::Entity::find()
        .one(&state.db)
        .await
        .map_err(|e| format!("db lookup: {e}"))?;

    let Some(config) = email_config else {
        tracing::info!("no email notification channel configured — skipping password reset email");
        return Ok(());
    };

    let email_sender = oxploy_notifications::channels::EmailSender::new(
        oxploy_notifications::channels::EmailConfig {
            smtp_server: config.smtp_server,
            smtp_port: u16::try_from(config.smtp_port)
                .map_err(|_| "smtp port out of range 0-65535".to_string())?,
            username: config.username,
            // Sealed at rest (P15.S03); a row stored before reads as it is.
            password: crate::crypto::decrypt_value(
                state.encryption_key.as_deref(),
                &config.password,
            )
            .map_err(|e| format!("email password: {e}"))?,
            from_address: config.from_address,
            to_addresses: vec![to.to_owned()],
        },
    )
    .map_err(|e| format!("email sender: {e}"))?;

    let message = oxploy_notifications::types::NotificationMessage {
        title: "Password Reset Request".into(),
        body: format!(
            "You requested a password reset. Click the link below to set a new password:\n\n{reset_url}\n\nIf you did not request this, ignore this email."
        ),
        severity: oxploy_notifications::types::Severity::Info,
        url: Some(reset_url.to_owned()),
        fields: std::collections::BTreeMap::new(),
    };

    use oxploy_notifications::channels::NotificationSender;
    email_sender.send(&message).await.map_err(|e| format!("send: {e}"))?;

    tracing::info!(to = %to, "password reset email sent");
    Ok(())
}

/// Send an email verification link using the first configured SMTP channel.
async fn send_verification_email_helper(
    state: &AppState,
    to: &str,
    verify_url: &str,
) -> Result<(), String> {
    use oxploy_infra::db::entities::email_notification;
    use sea_orm::EntityTrait;

    let email_config = email_notification::Entity::find()
        .one(&state.db)
        .await
        .map_err(|e| format!("db lookup: {e}"))?;

    let Some(config) = email_config else {
        tracing::info!("no email notification channel configured — skipping verification email");
        return Ok(());
    };

    let email_sender = oxploy_notifications::channels::EmailSender::new(
        oxploy_notifications::channels::EmailConfig {
            smtp_server: config.smtp_server,
            smtp_port: u16::try_from(config.smtp_port)
                .map_err(|_| "smtp port out of range 0-65535".to_string())?,
            username: config.username,
            // Sealed at rest (P15.S03); a row stored before reads as it is.
            password: crate::crypto::decrypt_value(
                state.encryption_key.as_deref(),
                &config.password,
            )
            .map_err(|e| format!("email password: {e}"))?,
            from_address: config.from_address,
            to_addresses: vec![to.to_owned()],
        },
    )
    .map_err(|e| format!("email sender: {e}"))?;

    let message = oxploy_notifications::types::NotificationMessage {
        title: "Verify Your Email".into(),
        body: format!(
            "Please verify your email address by clicking the link below:\n\n{verify_url}\n\nIf you did not create an account, ignore this email."
        ),
        severity: oxploy_notifications::types::Severity::Info,
        url: Some(verify_url.to_owned()),
        fields: std::collections::BTreeMap::new(),
    };

    use oxploy_notifications::channels::NotificationSender;
    email_sender.send(&message).await.map_err(|e| format!("send: {e}"))?;

    tracing::info!(to = %to, "verification email sent");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // =========================================================================
    // LoginRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_login_request_deserialize_valid() {
        let json = r#"{"email": "user@example.com", "password": "s3cret"}"#;
        let req: LoginRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.email, "user@example.com");
        assert_eq!(req.password, "s3cret");
    }

    #[test]
    fn test_login_request_deserialize_minimal() {
        let json = r#"{"email": "a@b.c", "password": "x"}"#;
        let req: LoginRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.email, "a@b.c");
        assert_eq!(req.password, "x");
    }

    #[test]
    fn test_login_request_deserialize_missing_field() {
        let json = r#"{"email": "user@example.com"}"#;
        let result = serde_json::from_str::<LoginRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_login_request_deserialize_empty_json() {
        let json = r#"{}"#;
        let result = serde_json::from_str::<LoginRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_login_request_deserialize_invalid_json() {
        let json = r#"not json at all"#;
        let result = serde_json::from_str::<LoginRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_login_request_deserialize_empty_email_fails_validation() {
        let json = r#"{"email": "", "password": "s3cret"}"#;
        let req: LoginRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_login_request_deserialize_empty_password_fails_validation() {
        let json = r#"{"email": "user@example.com", "password": ""}"#;
        let req: LoginRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_login_request_deserialize_invalid_email_fails_validation() {
        let json = r#"{"email": "not-an-email", "password": "s3cret"}"#;
        let req: LoginRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_login_request_deserialize_extra_fields_rejected() {
        let json = r#"{"email": "user@example.com", "password": "s3cret", "remember": true}"#;
        assert!(serde_json::from_str::<LoginRequest>(json).is_err());
    }

    // =========================================================================
    // LoginResponse (Serialize)
    // =========================================================================

    #[test]
    fn test_login_response_serialize_mfa_not_required() {
        let resp = LoginResponse { mfa_required: false, force_password_reset: false };
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["mfa_required"], false);
    }

    #[test]
    fn test_login_response_serialize_mfa_required() {
        let resp = LoginResponse { mfa_required: true, force_password_reset: false };
        let json = serde_json::to_string(&resp).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["mfa_required"], true);
    }

    #[test]
    fn test_login_response_serialize_roundtrip() {
        let resp = LoginResponse { mfa_required: true, force_password_reset: false };
        let json = serde_json::to_value(&resp).unwrap();
        // LoginResponse is Serialize-only; verify structure via Value
        assert_eq!(json["mfa_required"], true);
    }

    #[test]
    fn test_login_response_serialize_only_has_mfa_required() {
        let resp = LoginResponse { mfa_required: false, force_password_reset: false };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 1);
        assert!(json.get("mfa_required").is_some());
    }

    // =========================================================================
    // RegisterRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_register_request_deserialize_valid_all_fields() {
        let json = r#"{"email": "user@example.com", "password": "longpass123", "first_name": "Ada", "last_name": "Lovelace"}"#;
        let req: RegisterRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.email, "user@example.com");
        assert_eq!(req.password, "longpass123");
        assert_eq!(req.first_name.as_deref(), Some("Ada"));
        assert_eq!(req.last_name.as_deref(), Some("Lovelace"));
    }

    #[test]
    fn test_register_request_deserialize_optional_names_null() {
        let json = r#"{"email": "user@example.com", "password": "longpass123", "first_name": null, "last_name": null}"#;
        let req: RegisterRequest = serde_json::from_str(json).unwrap();
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
    }

    #[test]
    fn test_register_request_deserialize_optional_names_absent() {
        let json = r#"{"email": "user@example.com", "password": "longpass123"}"#;
        let req: RegisterRequest = serde_json::from_str(json).unwrap();
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
    }

    #[test]
    fn test_register_request_deserialize_minimal_valid() {
        let json = r#"{"email": "a@b.c", "password": "12345678"}"#;
        let req: RegisterRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_register_request_deserialize_password_too_short_fails_validation() {
        let json = r#"{"email": "user@example.com", "password": "short"}"#;
        let req: RegisterRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_register_request_deserialize_empty_email_fails_validation() {
        let json = r#"{"email": "", "password": "longpass123"}"#;
        let req: RegisterRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_register_request_deserialize_invalid_email_fails_validation() {
        let json = r#"{"email": "bad", "password": "longpass123"}"#;
        let req: RegisterRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_register_request_deserialize_missing_email() {
        let json = r#"{"password": "longpass123"}"#;
        let result = serde_json::from_str::<RegisterRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_register_request_deserialize_missing_password() {
        let json = r#"{"email": "user@example.com"}"#;
        let result = serde_json::from_str::<RegisterRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_register_request_deserialize_empty_optional_names_pass_validation() {
        let json = r#"{"email": "user@example.com", "password": "longpass123", "first_name": "", "last_name": ""}"#;
        let req: RegisterRequest = serde_json::from_str(json).unwrap();
        // Empty strings are within the max=100 length bound, so validation passes
        assert!(req.validate().is_ok());
    }

    // =========================================================================
    // Enroll2faRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_enroll_2fa_request_deserialize_valid() {
        let json = r#"{"password": "s3cret"}"#;
        let req: Enroll2faRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.password, "s3cret");
    }

    #[test]
    fn test_enroll_2fa_request_deserialize_missing_password() {
        let json = r#"{}"#;
        let result = serde_json::from_str::<Enroll2faRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_enroll_2fa_request_deserialize_empty_password_fails_validation() {
        let json = r#"{"password": ""}"#;
        let req: Enroll2faRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    // =========================================================================
    // Enroll2faResponse (Serialize)
    // =========================================================================

    #[test]
    fn test_enroll_2fa_response_serialize_full() {
        let resp = Enroll2faResponse {
            secret: "JBSWY3DPEHPK3PXP".to_string(),
            qr_svg_b64: "PHN2Zz48L3N2Zz4=".to_string(),
            recovery_codes: vec!["a1b2c3d4".to_string(), "e5f6a7b8".to_string()],
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["secret"], "JBSWY3DPEHPK3PXP");
        assert_eq!(json["qr_svg_b64"], "PHN2Zz48L3N2Zz4=");
        assert_eq!(json["recovery_codes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn test_enroll_2fa_response_serialize_empty_recovery_codes() {
        let resp = Enroll2faResponse {
            secret: "SECRET".to_string(),
            qr_svg_b64: "BASE64".to_string(),
            recovery_codes: vec![],
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["recovery_codes"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn test_enroll_2fa_response_serialize_roundtrip() {
        let resp = Enroll2faResponse {
            secret: "ABCD".to_string(),
            qr_svg_b64: "QVJN".to_string(),
            recovery_codes: vec!["ff00ff00".to_string()],
        };
        let json = serde_json::to_value(&resp).unwrap();
        // Enroll2faResponse is Serialize-only; verify structure via Value
        assert_eq!(json["secret"], "ABCD");
        assert_eq!(json["qr_svg_b64"], "QVJN");
        assert_eq!(json["recovery_codes"].as_array().unwrap().len(), 1);
    }

    // =========================================================================
    // Verify2faRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_verify_2fa_request_deserialize_valid_6_digit() {
        let json = r#"{"code": "123456"}"#;
        let req: Verify2faRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.code, "123456");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_verify_2fa_request_deserialize_valid_8_digit() {
        let json = r#"{"code": "12345678"}"#;
        let req: Verify2faRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.code, "12345678");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_verify_2fa_request_deserialize_too_short_fails_validation() {
        let json = r#"{"code": "12345"}"#;
        let req: Verify2faRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_verify_2fa_request_deserialize_too_long_fails_validation() {
        let json = r#"{"code": "123456789"}"#;
        let req: Verify2faRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_verify_2fa_request_deserialize_missing_code() {
        let json = r#"{}"#;
        let result = serde_json::from_str::<Verify2faRequest>(json);
        assert!(result.is_err());
    }

    // =========================================================================
    // Challenge2faRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_challenge_2fa_request_deserialize_valid() {
        let json = r#"{"code": "123456", "email": "user@example.com"}"#;
        let req: Challenge2faRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.code, "123456");
        assert_eq!(req.email, "user@example.com");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_challenge_2fa_request_deserialize_recovery_code() {
        let json = r#"{"code": "a1b2c3d4", "email": "user@example.com"}"#;
        let req: Challenge2faRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.code, "a1b2c3d4");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_challenge_2fa_request_deserialize_missing_email() {
        let json = r#"{"code": "123456"}"#;
        let result = serde_json::from_str::<Challenge2faRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_challenge_2fa_request_deserialize_missing_code() {
        let json = r#"{"email": "user@example.com"}"#;
        let result = serde_json::from_str::<Challenge2faRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_challenge_2fa_request_deserialize_empty_code_fails_validation() {
        let json = r#"{"code": "", "email": "user@example.com"}"#;
        let req: Challenge2faRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_challenge_2fa_request_deserialize_invalid_email_fails_validation() {
        let json = r#"{"code": "123456", "email": "not-an-email"}"#;
        let req: Challenge2faRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_challenge_2fa_request_deserialize_empty_email_fails_validation() {
        let json = r#"{"code": "123456", "email": ""}"#;
        let req: Challenge2faRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    // =========================================================================
    // Disable2faRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_disable_2fa_request_deserialize_valid() {
        let json = r#"{"password": "s3cret"}"#;
        let req: Disable2faRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.password, "s3cret");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_disable_2fa_request_deserialize_missing_password() {
        let json = r#"{}"#;
        let result = serde_json::from_str::<Disable2faRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_disable_2fa_request_deserialize_empty_password_fails_validation() {
        let json = r#"{"password": ""}"#;
        let req: Disable2faRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    // =========================================================================
    // ForgotPasswordRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_forgot_password_request_deserialize_valid() {
        let json = r#"{"email": "user@example.com"}"#;
        let req: ForgotPasswordRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.email, "user@example.com");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_forgot_password_request_deserialize_missing_email() {
        let json = r#"{}"#;
        let result = serde_json::from_str::<ForgotPasswordRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_forgot_password_request_deserialize_empty_email_fails_validation() {
        let json = r#"{"email": ""}"#;
        let req: ForgotPasswordRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_forgot_password_request_deserialize_invalid_email_fails_validation() {
        let json = r#"{"email": "no-at-sign"}"#;
        let req: ForgotPasswordRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    // =========================================================================
    // ResetPasswordRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_reset_password_request_deserialize_valid() {
        let json = r#"{"token": "abc123", "password": "newpass1234"}"#;
        let req: ResetPasswordRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.token, "abc123");
        assert_eq!(req.password, "newpass1234");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_reset_password_request_deserialize_missing_token() {
        let json = r#"{"password": "newpass1234"}"#;
        let result = serde_json::from_str::<ResetPasswordRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_reset_password_request_deserialize_missing_password() {
        let json = r#"{"token": "abc123"}"#;
        let result = serde_json::from_str::<ResetPasswordRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_reset_password_request_deserialize_empty_token_fails_validation() {
        let json = r#"{"token": "", "password": "newpass1234"}"#;
        let req: ResetPasswordRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_reset_password_request_deserialize_short_password_fails_validation() {
        let json = r#"{"token": "abc123", "password": "short"}"#;
        let req: ResetPasswordRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_reset_password_request_deserialize_boundary_password_length() {
        // Exactly 8 chars should pass
        let json = r#"{"token": "abc123", "password": "12345678"}"#;
        let req: ResetPasswordRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_ok());
    }

    // =========================================================================
    // BackupCodesRequest (Deserialize)
    // =========================================================================

    #[test]
    fn test_backup_codes_request_deserialize_valid() {
        let json = r#"{"password": "s3cret"}"#;
        let req: BackupCodesRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.password, "s3cret");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_backup_codes_request_deserialize_missing_password() {
        let json = r#"{}"#;
        let result = serde_json::from_str::<BackupCodesRequest>(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_backup_codes_request_deserialize_empty_password_fails_validation() {
        let json = r#"{"password": ""}"#;
        let req: BackupCodesRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    // =========================================================================
    // Cross-cutting edge cases
    // =========================================================================

    #[test]
    fn test_all_request_types_reject_null_body() {
        assert!(serde_json::from_str::<LoginRequest>("null").is_err());
        assert!(serde_json::from_str::<RegisterRequest>("null").is_err());
        assert!(serde_json::from_str::<Enroll2faRequest>("null").is_err());
        assert!(serde_json::from_str::<Verify2faRequest>("null").is_err());
        assert!(serde_json::from_str::<Challenge2faRequest>("null").is_err());
        assert!(serde_json::from_str::<Disable2faRequest>("null").is_err());
        assert!(serde_json::from_str::<ForgotPasswordRequest>("null").is_err());
        assert!(serde_json::from_str::<ResetPasswordRequest>("null").is_err());
        assert!(serde_json::from_str::<BackupCodesRequest>("null").is_err());
    }

    #[test]
    fn test_all_request_types_reject_array_body() {
        assert!(serde_json::from_str::<LoginRequest>("[]").is_err());
        assert!(serde_json::from_str::<RegisterRequest>("[]").is_err());
        assert!(serde_json::from_str::<Enroll2faRequest>("[]").is_err());
        assert!(serde_json::from_str::<Verify2faRequest>("[]").is_err());
        assert!(serde_json::from_str::<Challenge2faRequest>("[]").is_err());
        assert!(serde_json::from_str::<Disable2faRequest>("[]").is_err());
        assert!(serde_json::from_str::<ForgotPasswordRequest>("[]").is_err());
        assert!(serde_json::from_str::<ResetPasswordRequest>("[]").is_err());
        assert!(serde_json::from_str::<BackupCodesRequest>("[]").is_err());
        assert!(serde_json::from_str::<SendVerificationRequest>("[]").is_err());
        assert!(serde_json::from_str::<VerifyEmailRequest>("[]").is_err());
    }

    #[test]
    fn test_send_verification_request_deserialize_valid() {
        let json = r#"{"email":"user@example.com"}"#;
        let req: SendVerificationRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.email, "user@example.com");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_send_verification_request_deserialize_empty_fails_validation() {
        let json = r#"{"email":""}"#;
        let req: SendVerificationRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_send_verification_request_deserialize_invalid_email_fails() {
        let json = r#"{"email":"not-an-email"}"#;
        let req: SendVerificationRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_verify_email_request_deserialize_valid() {
        let json = r#"{"token":"abc123def456"}"#;
        let req: VerifyEmailRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.token, "abc123def456");
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_verify_email_request_deserialize_empty_token_fails() {
        let json = r#"{"token":""}"#;
        let req: VerifyEmailRequest = serde_json::from_str(json).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_response_types_produce_valid_json() {
        // LoginResponse
        let login =
            serde_json::to_value(LoginResponse { mfa_required: true, force_password_reset: false })
                .unwrap();
        assert!(login.is_object());

        // Enroll2faResponse
        let enroll = serde_json::to_value(Enroll2faResponse {
            secret: "S".into(),
            qr_svg_b64: "Q".into(),
            recovery_codes: vec![],
        })
        .unwrap();
        assert!(enroll.is_object());
    }

    #[test]
    fn github_verified_primary_email_selection() {
        use oxploy_domain::oauth::{GitHubEmailEntry, pick_primary_verified_github_email};
        let entries = vec![
            GitHubEmailEntry {
                email: "unverified@x.com".into(),
                primary: Some(true),
                verified: Some(false),
            },
            GitHubEmailEntry {
                email: "verified-secondary@x.com".into(),
                primary: Some(false),
                verified: Some(true),
            },
            GitHubEmailEntry {
                email: "ok@x.com".into(),
                primary: Some(true),
                verified: Some(true),
            },
        ];
        assert_eq!(pick_primary_verified_github_email(&entries).as_deref(), Some("ok@x.com"));
        // None primary+verified -> sign-in refused
        let bad = vec![GitHubEmailEntry {
            email: "unverified@x.com".into(),
            primary: Some(true),
            verified: Some(false),
        }];
        assert_eq!(pick_primary_verified_github_email(&bad), None);
        // Absent flags count as unverified
        let absent =
            vec![GitHubEmailEntry { email: "u@x.com".into(), primary: None, verified: None }];
        assert_eq!(pick_primary_verified_github_email(&absent), None);
    }

    #[test]
    fn google_email_verified_claim_shapes() {
        use oxploy_domain::oauth::claim_is_true;
        assert!(claim_is_true(serde_json::json!({"email_verified": true}).get("email_verified")));
        assert!(claim_is_true(serde_json::json!({"email_verified": "true"}).get("email_verified")));
        assert!(!claim_is_true(serde_json::json!({"email_verified": false}).get("email_verified")));
        assert!(!claim_is_true(
            serde_json::json!({"email_verified": "false"}).get("email_verified")
        ));
        assert!(!claim_is_true(serde_json::json!({}).get("email_verified")));
    }
}
