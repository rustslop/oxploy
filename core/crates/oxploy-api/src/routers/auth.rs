//! Authentication endpoints.

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::state::AppState;

/// Login request body.
#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    /// User email.
    pub email: String,
    /// User password.
    pub password: String,
}

/// Login response body.
#[derive(Debug, Serialize)]
pub struct LoginResponse {
    /// Whether 2FA is required.
    pub mfa_required: bool,
}

/// Login handler.
pub async fn login(
    State(_state): State<AppState>,
    Json(_body): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    // TODO: Validate credentials, create session, set cookie
    Err(ApiError::Unauthorized)
}

/// Logout handler.
pub async fn logout(
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // TODO: Invalidate session, clear cookie
    Ok(Json(serde_json::json!({"ok": true})))
}

/// 2FA enrollment request.
#[derive(Debug, Deserialize)]
pub struct Enroll2faRequest {
    /// User password for verification.
    pub password: String,
}

/// 2FA enrollment response.
#[derive(Debug, Serialize)]
pub struct Enroll2faResponse {
    /// Base32 TOTP secret.
    pub secret: String,
    /// QR code PNG as base64.
    pub qr_png_b64: String,
    /// Recovery codes.
    pub recovery_codes: Vec<String>,
}

/// Start 2FA enrollment.
pub async fn enroll_2fa(
    State(_state): State<AppState>,
    Json(_body): Json<Enroll2faRequest>,
) -> Result<Json<Enroll2faResponse>, ApiError> {
    // TODO: Verify password, generate TOTP secret, create QR code
    Err(ApiError::Unauthorized)
}

/// Verify 2FA code.
#[derive(Debug, Deserialize)]
pub struct Verify2faRequest {
    /// TOTP code.
    pub code: String,
}

/// Verify and enable 2FA.
pub async fn verify_2fa(
    State(_state): State<AppState>,
    Json(_body): Json<Verify2faRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // TODO: Verify code, enable 2FA
    Err(ApiError::Unauthorized)
}

/// 2FA challenge (during login).
#[derive(Debug, Deserialize)]
pub struct Challenge2faRequest {
    /// TOTP code or recovery code.
    pub code: String,
}

/// Respond to 2FA challenge.
pub async fn challenge_2fa(
    State(_state): State<AppState>,
    Json(_body): Json<Challenge2faRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    // TODO: Verify code, create session
    Err(ApiError::Unauthorized)
}

/// Disable 2FA.
#[derive(Debug, Deserialize)]
pub struct Disable2faRequest {
    /// User password for verification.
    pub password: String,
}

/// Disable 2FA for current user.
pub async fn disable_2fa(
    State(_state): State<AppState>,
    Json(_body): Json<Disable2faRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // TODO: Verify password, disable 2FA
    Err(ApiError::Unauthorized)
}
