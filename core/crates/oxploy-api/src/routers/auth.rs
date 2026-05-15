//! Authentication endpoints: login, logout, 2FA enrollment/verification, password reset.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::format_collect)]

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::header::SET_COOKIE;
use base64::Engine;
use garde::Validate;
use sea_orm::Set;
use serde::Deserialize;

use oxploy_auth::{
    confirm_reset, create_clear_cookie, create_session_cookie, generate_qr_code, generate_secret,
    generate_session_token, hash_password, hash_session_token, request_reset, verify_password,
    verify_totp,
};
use oxploy_infra::db::entities::{account, user};
use oxploy_infra::db::services::auth as auth_service;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use tracing::instrument;

/// Login request body.
#[derive(Debug, Deserialize, Validate)]
pub struct LoginRequest {
    /// User email.
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    /// User password.
    #[garde(length(min = 1))]
    pub password: String,
}

/// Login response body.
#[derive(Debug, serde::Serialize)]
pub struct LoginResponse {
    /// Whether 2FA is required.
    pub mfa_required: bool,
}

/// Login handler.
#[instrument(skip_all)]
pub async fn login(
    State(state): State<AppState>,
    Json(body): Json<LoginRequest>,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_email(&state.db, &body.email)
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

    // Check if 2FA is enabled
    if user_model.two_factor_enabled == Some(true) {
        let tf = auth_service::find_two_factor_by_user(&state.db, &user_model.id).await?;
        if tf.is_some() {
            return Ok((HeaderMap::new(), Json(LoginResponse { mfa_required: true })));
        }
    }

    create_session_and_cookie(&state, user_model.id).await
}

/// Registration request body.
#[derive(Debug, Deserialize, Validate)]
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
}

/// Register a new user and create a session.
#[instrument(skip_all)]
pub async fn register(
    State(state): State<AppState>,
    Json(body): Json<RegisterRequest>,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    body.validate()?;
    // Check if user already exists
    if auth_service::find_user_by_email(&state.db, &body.email).await?.is_some() {
        return Err(ApiError::Conflict("Email already registered".into()));
    }

    // First registered user is automatically admin.
    let user_count = auth_service::count_users(&state.db).await?;
    let is_admin = user_count == 0;

    // Create the user
    let user = auth_service::create_user(&state.db, body.email.clone(), is_admin).await?;

    // Create credentials account with hashed password
    let password_hash =
        hash_password(&body.password).map_err(|e| ApiError::Internal(e.to_string()))?;

    auth_service::create_account(
        &state.db,
        user.id.clone(),
        "credentials".to_string(),
        body.email,
        Some(password_hash),
    )
    .await?;

    create_session_and_cookie(&state, user.id).await
}

/// Logout handler.
#[instrument(skip_all)]
pub async fn logout(
    State(state): State<AppState>,
    _auth: AuthUser,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    let secure =
        !state.config.bind_addr.starts_with("127.") && state.config.bind_addr != "0.0.0.0:3000";
    let clear_cookie = create_clear_cookie(secure);
    let mut headers = HeaderMap::new();
    headers.insert(
        SET_COOKIE,
        clear_cookie.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );
    Ok((headers, Json(serde_json::json!({"ok": true}))))
}

/// 2FA enrollment request.
#[derive(Debug, Deserialize, Validate)]
pub struct Enroll2faRequest {
    /// User password for verification.
    #[garde(length(min = 1))]
    pub password: String,
}

/// 2FA enrollment response.
#[derive(Debug, serde::Serialize)]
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

    auth_service::create_two_factor(&state.db, user_model.id, secret.clone(), backup_codes_json)
        .await?;

    Ok(Json(Enroll2faResponse { secret, qr_svg_b64, recovery_codes }))
}

/// Verify 2FA code and enable TOTP.
#[derive(Debug, Deserialize, Validate)]
pub struct Verify2faRequest {
    /// TOTP code.
    #[garde(length(min = 6, max = 8))]
    pub code: String,
}

/// Verify and enable 2FA.
#[instrument(skip_all)]
pub async fn verify_2fa(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Verify2faRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let tf = auth_service::find_two_factor_by_user(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let valid =
        verify_totp(&tf.secret, &body.code).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    if !valid {
        return Err(ApiError::Unauthorized);
    }

    let update = user::ActiveModel {
        id: Set(auth.user_id().clone()),
        two_factor_enabled: Set(Some(true)),
        ..Default::default()
    };
    auth_service::update_user(&state.db, &auth.user_id(), update).await?;

    Ok(Json(serde_json::json!({"enabled": true})))
}

/// 2FA challenge (during login).
#[derive(Debug, Deserialize, Validate)]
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
pub async fn challenge_2fa(
    State(state): State<AppState>,
    Json(body): Json<Challenge2faRequest>,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_email(&state.db, &body.email)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    if user_model.two_factor_enabled != Some(true) {
        return Err(ApiError::Unauthorized);
    }

    let tf = auth_service::find_two_factor_by_user(&state.db, &user_model.id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    // Try TOTP code
    if verify_totp(&tf.secret, &body.code).unwrap_or(false) {
        return create_session_and_cookie(&state, user_model.id).await;
    }

    // Try recovery code
    let hashed_codes: Vec<String> = serde_json::from_str(&tf.backup_codes).unwrap_or_default();
    for hash in &hashed_codes {
        if verify_password(&body.code, hash).unwrap_or(false) {
            return create_session_and_cookie(&state, user_model.id).await;
        }
    }

    Err(ApiError::Unauthorized)
}

/// Disable 2FA request.
#[derive(Debug, Deserialize, Validate)]
pub struct Disable2faRequest {
    /// User password for verification.
    #[garde(length(min = 1))]
    pub password: String,
}

/// Disable 2FA for current user.
#[instrument(skip_all)]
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
        id: Set(auth.user_id().clone()),
        two_factor_enabled: Set(Some(false)),
        ..Default::default()
    };
    auth_service::update_user(&state.db, &auth.user_id(), update).await?;

    Ok(Json(serde_json::json!({"disabled": true})))
}

/// Create a session and return it as a cookie header.
async fn create_session_and_cookie(
    state: &AppState,
    user_id: String,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    let token = generate_session_token().map_err(|e| ApiError::Internal(e.to_string()))?;
    let expires_at =
        chrono::Utc::now().naive_utc() + chrono::TimeDelta::try_days(3).unwrap_or_default();

    // Hash the token before storing — only the hash goes to the DB.
    let token_hash = hash_session_token(&token);
    auth_service::create_session(&state.db, user_id, token_hash, expires_at).await?;

    // In local dev (HTTP) cookies cannot have Secure flag, so disable it.
    // In production behind a reverse proxy (HTTPS), enable Secure.
    let secure = std::env::var("OXPLOY_COOKIE_SECURE")
        .map(|v| v == "true" || v == "1")
        .unwrap_or_else(|_| {
            // Default: secure if NOT binding to localhost
            !state.config.bind_addr.starts_with("127.") && state.config.bind_addr != "0.0.0.0:3000"
        });
    let cookie = create_session_cookie(&token, secure);
    let mut headers = HeaderMap::new();
    headers.insert(
        SET_COOKIE,
        cookie.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );

    Ok((headers, Json(LoginResponse { mfa_required: false })))
}

/// Generate a random 8-character recovery code.
fn generate_recovery_code() -> String {
    let bytes: [u8; 4] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// ---------------------------------------------------------------------------
// Password reset
// ---------------------------------------------------------------------------

/// Request password reset (forgot password).
#[derive(Debug, Deserialize, Validate)]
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

    // Update password on the account
    let update = account::ActiveModel {
        id: Set(acct.id.clone()),
        password: Set(Some(confirmation.new_password_hash)),
        reset_password_token: Set(None),
        reset_password_expires_at: Set(None),
        ..Default::default()
    };
    auth_service::update_credentials_account(&state.db, update).await?;

    tracing::info!(user_id = %acct.user_id, "password reset completed");

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Generate backup codes for 2FA.
#[derive(Debug, Deserialize, Validate)]
pub struct BackupCodesRequest {
    #[garde(length(min = 1))]
    pub password: String,
}

/// Regenerate backup codes.
#[instrument(skip_all)]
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

/// Send a password reset email using the first configured SMTP channel.
///
/// Looks up email notification configs from the DB and uses the first one
/// to send a password reset link to the requesting user.
async fn send_password_reset_email(
    state: &AppState,
    to: &str,
    reset_url: &str,
) -> Result<(), String> {
    use sea_orm::EntityTrait;
    use oxploy_infra::db::entities::email_notification;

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
            smtp_port: config.smtp_port as u16,
            username: config.username,
            password: config.password,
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
