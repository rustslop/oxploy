//! Authentication and authorization error types.

use oxploy_domain::DomainError;

/// Errors that can occur during authentication and authorization operations.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum AuthError {
    /// The provided credentials (email/password) are invalid.
    #[error("invalid credentials")]
    InvalidCredentials,

    /// The session has expired or is no longer valid.
    #[error("session expired")]
    SessionExpired,

    /// The session was not found.
    #[error("session not found")]
    SessionNotFound,

    /// Two-factor authentication (TOTP) is required but not provided.
    #[error("two-factor authentication required")]
    TotpRequired,

    /// The provided TOTP code is invalid or expired.
    #[error("invalid totp code")]
    InvalidTotpCode,

    /// An API key token is invalid or malformed.
    #[error("invalid api key token")]
    InvalidApiKeyToken,

    /// An API key has expired.
    #[error("api key expired")]
    ApiKeyExpired,

    /// The provided token (session, API key, etc.) is invalid or malformed.
    #[error("invalid token")]
    InvalidToken,

    /// A permission was denied for the given action/resource.
    #[error("permission denied: {action} on {resource_type}")]
    PermissionDenied {
        /// The action that was denied.
        action: String,
        /// The resource type the action was denied on.
        resource_type: String,
    },

    /// The user is not an admin.
    #[error("admin access required")]
    AdminRequired,

    /// The user is not the owner.
    #[error("owner access required")]
    OwnerRequired,

    /// The user is not authenticated (no session or API key provided).
    #[error("authentication required")]
    Unauthenticated,

    /// Password hashing failed.
    #[error("password hashing failed: {reason}")]
    PasswordHashing {
        /// The reason for the hashing failure.
        reason: String,
    },

    /// Password verification failed.
    #[error("password verification failed: {reason}")]
    PasswordVerification {
        /// The reason for the verification failure.
        reason: String,
    },

    /// TOTP secret generation failed.
    #[error("failed to generate totp secret: {reason}")]
    TotpSecretGeneration {
        /// The reason for the failure.
        reason: String,
    },

    /// QR code generation failed.
    #[error("failed to generate qr code: {reason}")]
    QrCodeGeneration {
        /// The reason for the failure.
        reason: String,
    },

    /// API key generation failed.
    #[error("failed to generate api key: {reason}")]
    ApiKeyGeneration {
        /// The reason for the failure.
        reason: String,
    },

    /// Rate limit exceeded.
    #[error("rate limit exceeded")]
    RateLimitExceeded,

    /// The account is locked (too many failed attempts).
    #[error("account is locked")]
    AccountLocked,

    /// The account is disabled.
    #[error("account is disabled")]
    AccountDisabled,

    /// An underlying domain error occurred.
    #[error("domain error: {0}")]
    Domain(#[from] DomainError),

    /// An internal authentication error occurred.
    #[error("internal auth error: {0}")]
    Internal(String),

    /// An encryption/decryption error occurred.
    #[error("encryption error: {reason}")]
    Encryption {
        /// Why the operation failed.
        reason: String,
    },
}

impl AuthError {
    /// Create a permission denied error.
    #[must_use]
    pub fn permission_denied(action: impl Into<String>, resource_type: impl Into<String>) -> Self {
        Self::PermissionDenied { action: action.into(), resource_type: resource_type.into() }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::panic)]
    fn error_display_messages() {
        assert_eq!(AuthError::InvalidCredentials.to_string(), "invalid credentials");
        assert_eq!(AuthError::SessionExpired.to_string(), "session expired");
        assert_eq!(AuthError::InvalidToken.to_string(), "invalid token");
        assert_eq!(AuthError::Unauthenticated.to_string(), "authentication required");
        assert_eq!(AuthError::AdminRequired.to_string(), "admin access required");
        assert_eq!(AuthError::OwnerRequired.to_string(), "owner access required");
        assert_eq!(AuthError::RateLimitExceeded.to_string(), "rate limit exceeded");
        assert_eq!(AuthError::AccountLocked.to_string(), "account is locked");
        assert_eq!(AuthError::AccountDisabled.to_string(), "account is disabled");
    }

    #[test]
    #[allow(clippy::panic)]
    fn permission_denied_helper() {
        let err = AuthError::permission_denied("write", "application");
        match &err {
            AuthError::PermissionDenied { action, resource_type } => {
                assert_eq!(action, "write");
                assert_eq!(resource_type, "application");
            }
            other => panic!("expected PermissionDenied, got {other:?}"),
        }
        assert!(err.to_string().contains("write"));
        assert!(err.to_string().contains("application"));
    }

    #[test]
    fn password_hashing_error_message() {
        let err = AuthError::PasswordHashing { reason: "out of memory".into() };
        assert!(err.to_string().contains("out of memory"));
    }

    #[test]
    fn encryption_error_message() {
        let err = AuthError::Encryption { reason: "bad key length".into() };
        assert!(err.to_string().contains("bad key length"));
    }

    #[test]
    fn totp_error_messages() {
        let secret_err = AuthError::TotpSecretGeneration { reason: "rng failed".into() };
        assert!(secret_err.to_string().contains("rng failed"));

        let qr_err = AuthError::QrCodeGeneration { reason: "too long".into() };
        assert!(qr_err.to_string().contains("too long"));

        assert_eq!(AuthError::InvalidTotpCode.to_string(), "invalid totp code");
        assert_eq!(AuthError::TotpRequired.to_string(), "two-factor authentication required");
    }

    #[test]
    fn api_key_error_messages() {
        assert_eq!(AuthError::InvalidApiKeyToken.to_string(), "invalid api key token");
        assert_eq!(AuthError::ApiKeyExpired.to_string(), "api key expired");

        let key_err = AuthError::ApiKeyGeneration { reason: "rng failed".into() };
        assert!(key_err.to_string().contains("rng failed"));
    }
}
