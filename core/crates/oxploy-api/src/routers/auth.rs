//! Authentication endpoints: login, logout, 2FA enrollment/verification.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::format_collect)]

use axum::extract::State;
use axum::http::header::SET_COOKIE;
use axum::http::HeaderMap;
use axum::Json;
use base64::Engine;
use serde::Deserialize;
use garde::Validate;
use sea_orm::Set;

use oxploy_auth::{
    create_clear_cookie, create_session_cookie, generate_session_token, generate_secret,
    generate_qr_code, hash_password, hash_session_token, verify_password, verify_totp,
};
use oxploy_infra::db::entities::user;
use oxploy_infra::db::services::auth as auth_service;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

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
    let valid = verify_password(&body.password, &password_hash)
        .map_err(|_| ApiError::Unauthorized)?;

    if !valid {
        return Err(ApiError::Unauthorized);
    }

    // Check if 2FA is enabled
    if user_model.two_factor_enabled == Some(true) {
        let tf = auth_service::find_two_factor_by_user(&state.db, &user_model.id).await?;
        if tf.is_some() {
            return Ok((
                HeaderMap::new(),
                Json(LoginResponse { mfa_required: true }),
            ));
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
pub async fn register(
    State(state): State<AppState>,
    Json(body): Json<RegisterRequest>,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    body.validate()?;
    // Check if user already exists
    if auth_service::find_user_by_email(&state.db, &body.email).await?.is_some() {
        return Err(ApiError::Conflict("Email already registered".into()));
    }

    // Create the user
    let user = auth_service::create_user(&state.db, body.email.clone(), false).await?;

    // Create credentials account with hashed password
    let password_hash = hash_password(&body.password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    auth_service::create_account(
        &state.db,
        user.id.clone(),
        "credential".to_string(),
        body.email,
        Some(password_hash),
    )
    .await?;

    create_session_and_cookie(&state, user.id).await
}

/// Logout handler.
pub async fn logout(
    State(_state): State<AppState>,
    _auth: AuthUser,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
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
pub async fn enroll_2fa(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Enroll2faRequest>,
) -> Result<Json<Enroll2faResponse>, ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_id(&state.db, &auth.user_id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let account = auth_service::find_credentials_account_by_user(&state.db, &user_model.id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let password_hash = account.password.ok_or(ApiError::Unauthorized)?;
    let valid = verify_password(&body.password, &password_hash)
        .map_err(|_| ApiError::Unauthorized)?;
    if !valid {
        return Err(ApiError::Unauthorized);
    }

    let secret = generate_secret().map_err(|e| ApiError::Internal(e.to_string()))?;
    let qr_bytes = generate_qr_code(&secret, "Oxploy", &user_model.email)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let qr_svg_b64 = base64::engine::general_purpose::STANDARD.encode(&qr_bytes);

    let recovery_codes: Vec<String> = (0..10).map(|_| generate_recovery_code()).collect();

    let hashed_codes: Vec<String> = recovery_codes
        .iter()
        .map(|c| hash_password(c).unwrap_or_default())
        .collect();
    let backup_codes_json = serde_json::to_string(&hashed_codes).unwrap_or_default();

    auth_service::create_two_factor(
        &state.db,
        user_model.id,
        secret.clone(),
        backup_codes_json,
    )
    .await?;

    Ok(Json(Enroll2faResponse {
        secret,
        qr_svg_b64,
        recovery_codes,
    }))
}

/// Verify 2FA code and enable TOTP.
#[derive(Debug, Deserialize, Validate)]
pub struct Verify2faRequest {
    /// TOTP code.
    #[garde(length(min = 6, max = 8))]
    pub code: String,
}

/// Verify and enable 2FA.
pub async fn verify_2fa(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Verify2faRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let tf = auth_service::find_two_factor_by_user(&state.db, &auth.user_id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let valid = verify_totp(&tf.secret, &body.code)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    if !valid {
        return Err(ApiError::Unauthorized);
    }

    let update = user::ActiveModel {
        id: Set(auth.user_id.clone()),
        two_factor_enabled: Set(Some(true)),
        ..Default::default()
    };
    auth_service::update_user(&state.db, &auth.user_id, update).await?;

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
pub async fn disable_2fa(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<Disable2faRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let user_model = auth_service::find_user_by_id(&state.db, &auth.user_id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let account = auth_service::find_credentials_account_by_user(&state.db, &user_model.id)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let password_hash = account.password.ok_or(ApiError::Unauthorized)?;
    let valid = verify_password(&body.password, &password_hash)
        .map_err(|_| ApiError::Unauthorized)?;
    if !valid {
        return Err(ApiError::Unauthorized);
    }

    let update = user::ActiveModel {
        id: Set(auth.user_id.clone()),
        two_factor_enabled: Set(Some(false)),
        ..Default::default()
    };
    auth_service::update_user(&state.db, &auth.user_id, update).await?;

    Ok(Json(serde_json::json!({"disabled": true})))
}

/// Create a session and return it as a cookie header.
async fn create_session_and_cookie(
    state: &AppState,
    user_id: String,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    let token = generate_session_token().map_err(|e| ApiError::Internal(e.to_string()))?;
    let expires_at = chrono::Utc::now().naive_utc()
        + chrono::TimeDelta::try_days(3).unwrap_or_default();

    // Hash the token before storing — only the hash goes to the DB.
    let token_hash = hash_session_token(&token);
    auth_service::create_session(&state.db, user_id, token_hash, expires_at).await?;

    let cookie = create_session_cookie(&token, true);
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
