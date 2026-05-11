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
