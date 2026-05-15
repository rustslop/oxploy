//! Maps to: dokploy/packages/server/src/verification/send-verification-email.tsx
//!          + dokploy account schema (resetPasswordToken, confirmationToken, invitation)
//!
//! Token-based verification for email confirmation, password reset, and
//! organization invitations. Tokens are cryptographically random, time-limited,
//! and SHA-256 hashed before storage.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::Rng;
use ring::digest;
use time::{Duration, OffsetDateTime};

use crate::error::AuthError;

/// Length of verification tokens in bytes (before base64 encoding).
const TOKEN_BYTES: usize = 32;

/// Default email verification token lifetime: 24 hours.
pub const EMAIL_VERIFICATION_TTL: Duration = Duration::hours(24);

/// Default password reset token lifetime: 1 hour.
pub const PASSWORD_RESET_TTL: Duration = Duration::hours(1);

/// Default invitation token lifetime: 7 days.
pub const INVITATION_TTL: Duration = Duration::days(7);

/// A verification token with its associated metadata.
#[derive(Debug, Clone)]
pub struct VerificationToken {
    /// The raw token (shown to user in URL/link; never stored as-is).
    pub raw: String,
    /// SHA-256 hash of the token (for database storage/lookup).
    pub hash: String,
    /// When the token expires.
    pub expires_at: OffsetDateTime,
}

/// The kind of verification operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationKind {
    /// Email address confirmation.
    EmailVerification,
    /// Password reset flow.
    PasswordReset,
    /// Organization invitation.
    Invitation,
}

impl VerificationToken {
    /// Generate a new verification token with the given TTL.
    ///
    /// The raw token is URL-safe base64 (32 random bytes). The hash is
    /// SHA-256 of the raw token for storage/lookup.
    pub fn generate(ttl: Duration) -> Self {
        let bytes: [u8; TOKEN_BYTES] = rand::rng().random();
        let raw = URL_SAFE_NO_PAD.encode(bytes);
        let hash = hash_token(&raw);
        let expires_at = OffsetDateTime::now_utc() + ttl;

        Self { raw, hash, expires_at }
    }

    /// Whether the token has expired.
    pub fn is_expired(&self) -> bool {
        OffsetDateTime::now_utc() > self.expires_at
    }

    /// Verify that a raw token string matches the stored hash and has not expired.
    pub fn verify(
        stored_hash: &str,
        raw_token: &str,
        expires_at: OffsetDateTime,
    ) -> Result<(), AuthError> {
        let computed = hash_token(raw_token);

        if !constant_time_eq(computed.as_bytes(), stored_hash.as_bytes()) {
            return Err(AuthError::InvalidToken);
        }

        if OffsetDateTime::now_utc() > expires_at {
            return Err(AuthError::SessionExpired);
        }

        Ok(())
    }
}

/// Generate a token for email verification.
pub fn generate_email_verification_token() -> VerificationToken {
    VerificationToken::generate(EMAIL_VERIFICATION_TTL)
}

/// Generate a token for password reset.
pub fn generate_password_reset_token() -> VerificationToken {
    VerificationToken::generate(PASSWORD_RESET_TTL)
}

/// Generate a token for an organization invitation.
pub fn generate_invitation_token() -> VerificationToken {
    VerificationToken::generate(INVITATION_TTL)
}

/// SHA-256 hash a token for storage.
pub fn hash_token(token: &str) -> String {
    let digest = digest::digest(&digest::SHA256, token.as_bytes());
    hex::encode(digest)
}

/// Constant-time byte comparison to prevent timing attacks.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut result = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        result |= x ^ y;
    }
    result == 0
}

/// Verify a raw token against a stored hash and expiry time.
///
/// Returns `Ok(())` if the token is valid and not expired.
///
/// # Errors
///
/// - [`AuthError::InvalidToken`] if the token doesn't match the hash.
/// - [`AuthError::SessionExpired`] if the token has expired.
pub fn verify_token(
    stored_hash: &str,
    raw_token: &str,
    expires_at: OffsetDateTime,
) -> Result<(), AuthError> {
    VerificationToken::verify(stored_hash, raw_token, expires_at)
}

/// Build a verification URL for the given kind and token.
pub fn build_verification_url(base_url: &str, kind: VerificationKind, token: &str) -> String {
    let path = match kind {
        VerificationKind::EmailVerification => "/verify-email",
        VerificationKind::PasswordReset => "/reset-password",
        VerificationKind::Invitation => "/accept-invitation",
    };
    format!("{base_url}{path}?token={token}")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn generate_email_token_has_raw_hash_expiry() {
        let token = generate_email_verification_token();
        assert!(!token.raw.is_empty());
        assert!(!token.hash.is_empty());
        assert!(token.expires_at > OffsetDateTime::now_utc());
    }

    #[test]
    fn token_raw_and_hash_differ() {
        let token = VerificationToken::generate(Duration::hours(1));
        assert_ne!(token.raw, token.hash);
    }

    #[test]
    fn tokens_are_unique() {
        let t1 = VerificationToken::generate(Duration::hours(1));
        let t2 = VerificationToken::generate(Duration::hours(1));
        assert_ne!(t1.raw, t2.raw);
        assert_ne!(t1.hash, t2.hash);
    }

    #[test]
    fn verify_valid_token() {
        let token = VerificationToken::generate(Duration::hours(1));
        assert!(verify_token(&token.hash, &token.raw, token.expires_at).is_ok());
    }

    #[test]
    fn verify_wrong_token_fails() {
        let token = VerificationToken::generate(Duration::hours(1));
        assert!(matches!(
            verify_token(&token.hash, "wrong-token", token.expires_at),
            Err(AuthError::InvalidToken)
        ));
    }

    #[test]
    fn verify_expired_token_fails() {
        let token = VerificationToken::generate(Duration::hours(1));
        let past = OffsetDateTime::now_utc() - Duration::hours(2);
        assert!(matches!(
            verify_token(&token.hash, &token.raw, past),
            Err(AuthError::SessionExpired)
        ));
    }

    #[test]
    fn hash_token_is_deterministic() {
        let h1 = hash_token("test-token");
        let h2 = hash_token("test-token");
        assert_eq!(h1, h2);
    }

    #[test]
    fn hash_token_differs_for_different_inputs() {
        let h1 = hash_token("token-a");
        let h2 = hash_token("token-b");
        assert_ne!(h1, h2);
    }

    #[test]
    fn is_expired_false_for_future() {
        let token = VerificationToken::generate(Duration::hours(1));
        assert!(!token.is_expired());
    }

    #[test]
    fn is_expired_true_for_past() {
        let mut token = VerificationToken::generate(Duration::hours(1));
        token.expires_at = OffsetDateTime::now_utc() - Duration::hours(1);
        assert!(token.is_expired());
    }

    #[test]
    fn email_verification_ttl() {
        let token = generate_email_verification_token();
        let diff = token.expires_at - OffsetDateTime::now_utc();
        assert!(diff.whole_hours() >= 23 && diff.whole_hours() <= 24);
    }

    #[test]
    fn password_reset_ttl() {
        let token = generate_password_reset_token();
        let diff = token.expires_at - OffsetDateTime::now_utc();
        assert!(diff.whole_minutes() >= 59 && diff.whole_hours() <= 1);
    }

    #[test]
    fn invitation_ttl() {
        let token = generate_invitation_token();
        let diff = token.expires_at - OffsetDateTime::now_utc();
        assert!(diff.whole_hours() >= 167 && diff.whole_days() <= 7);
    }

    #[test]
    fn build_url_email_verification() {
        let url = build_verification_url(
            "https://app.oxploy.com",
            VerificationKind::EmailVerification,
            "abc123",
        );
        assert_eq!(url, "https://app.oxploy.com/verify-email?token=abc123");
    }

    #[test]
    fn build_url_password_reset() {
        let url = build_verification_url(
            "https://app.oxploy.com",
            VerificationKind::PasswordReset,
            "xyz",
        );
        assert_eq!(url, "https://app.oxploy.com/reset-password?token=xyz");
    }

    #[test]
    fn build_url_invitation() {
        let url = build_verification_url(
            "https://app.oxploy.com",
            VerificationKind::Invitation,
            "invite-token",
        );
        assert_eq!(url, "https://app.oxploy.com/accept-invitation?token=invite-token");
    }
}
