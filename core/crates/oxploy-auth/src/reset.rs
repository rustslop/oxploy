//! Password reset flow orchestration.
//!
//! Provides high-level functions that coordinate the existing verification-token
//! and password-hashing primitives into a complete reset flow:
//!
//! 1. [`request_reset`] — generate a time-limited reset token and build the URL.
//! 2. [`confirm_reset`] — verify the token and hash the new password.

use crate::error::AuthError;
use crate::password::hash_password;
use crate::verification::{
    VerificationKind, build_verification_url, generate_password_reset_token, verify_token,
};

/// Output of [`request_reset`].
#[derive(Debug, Clone)]
pub struct ResetRequest {
    /// The raw token to include in the reset link (never stored as-is).
    pub raw_token: String,
    /// SHA-256 hash of the token — store this in the database.
    pub token_hash: String,
    /// Expiry timestamp (ISO 8601) — store alongside the hash.
    pub expires_at: time::OffsetDateTime,
    /// Ready-to-send reset URL.
    pub reset_url: String,
}

/// Generate a password reset token and build the reset URL.
///
/// The caller must persist `token_hash` and `expires_at` on the user record,
/// then deliver `reset_url` to the user (e.g. via email).
pub fn request_reset(base_url: &str) -> ResetRequest {
    let token = generate_password_reset_token();
    let reset_url = build_verification_url(base_url, VerificationKind::PasswordReset, &token.raw);

    ResetRequest {
        raw_token: token.raw,
        token_hash: token.hash,
        expires_at: token.expires_at,
        reset_url,
    }
}

/// Output of [`confirm_reset`].
#[derive(Debug, Clone)]
pub struct ResetConfirmation {
    /// Argon2id hash of the new password — store this in the database.
    pub new_password_hash: String,
}

/// Verify a password reset token and hash the new password.
///
/// Call this when the user submits the reset form. On success, persist
/// `new_password_hash` and clear the stored reset token.
///
/// # Errors
///
/// - [`AuthError::InvalidToken`] if the token doesn't match the stored hash.
/// - [`AuthError::SessionExpired`] if the token has expired.
/// - [`AuthError::PasswordHashing`] if hashing the new password fails.
pub fn confirm_reset(
    stored_hash: &str,
    raw_token: &str,
    expires_at: time::OffsetDateTime,
    new_password: &str,
) -> Result<ResetConfirmation, AuthError> {
    verify_token(stored_hash, raw_token, expires_at)?;
    let new_password_hash = hash_password(new_password)?;
    Ok(ResetConfirmation { new_password_hash })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn request_reset_produces_valid_output() {
        let req = request_reset("https://app.oxploy.com");
        assert!(!req.raw_token.is_empty());
        assert!(!req.token_hash.is_empty());
        assert!(req.expires_at > time::OffsetDateTime::now_utc());
        assert!(req.reset_url.starts_with("https://app.oxploy.com/reset-password?token="));
        assert!(req.reset_url.contains(&req.raw_token));
    }

    #[test]
    fn confirm_reset_succeeds_with_valid_token() {
        let req = request_reset("https://app.oxploy.com");
        let result =
            confirm_reset(&req.token_hash, &req.raw_token, req.expires_at, "newpassword123");
        assert!(result.is_ok());
        let conf = result.unwrap();
        assert!(conf.new_password_hash.starts_with("$argon2"));
    }

    #[test]
    fn confirm_reset_rejects_wrong_token() {
        let req = request_reset("https://app.oxploy.com");
        let result =
            confirm_reset(&req.token_hash, "wrong-token", req.expires_at, "newpassword123");
        assert!(matches!(result, Err(AuthError::InvalidToken)));
    }

    #[test]
    fn confirm_reset_rejects_expired_token() {
        let req = request_reset("https://app.oxploy.com");
        let past = time::OffsetDateTime::now_utc() - time::Duration::hours(2);
        let result = confirm_reset(&req.token_hash, &req.raw_token, past, "newpassword123");
        assert!(matches!(result, Err(AuthError::SessionExpired)));
    }
}
