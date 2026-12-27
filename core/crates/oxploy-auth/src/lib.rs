#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod api_key;
pub mod banning;
pub mod challenge;
pub mod cli_login;
pub mod cookie;
pub mod encryption;
pub mod error;
pub mod impersonation;
pub mod lockout;
pub mod oauth;
pub mod passkey;
pub mod password;
/// Encryption under a password a person gives.
pub mod password_seal;
pub mod rbac;
pub mod recovery;
pub mod reset;
pub mod saml;
pub mod session;
pub mod setup_token;
pub mod signing;
pub mod sso_state;
pub mod step_up;
pub mod totp;
pub mod verification;
pub mod ws_auth;

// Re-export commonly used types at crate root
pub use api_key::{
    ApiKeyInfo, RateLimitState, StoredApiKey, create_api_key, extract_prefix, generate_api_key,
    hash_api_key, verify_api_key,
};
pub use banning::UserBan;
pub use challenge::{
    AuthStep, ChallengeOutcome, ChallengeResponse, ChallengeState, verify_challenge,
};
pub use cookie::{
    SESSION_COOKIE_NAME, create_clear_cookie, create_session_cookie, extract_session_token,
};
pub use encryption::{decrypt, encrypt, generate_key, parse_key};
pub use error::AuthError;
pub use impersonation::{is_impersonated, require_not_impersonated};
pub use lockout::AccountLockout;
pub use oxploy_domain::permissions::{TokenScope, TokenScopes};
pub use password::{hash_password, verify_password};
pub use rbac::{
    AuthContext, MemberRole, ScopedResource, require_admin, require_all_permissions,
    require_any_permission, require_owner, require_permission, require_scoped_permission,
    resolve_permissions,
};
pub use recovery::{RecoveryCodeSet, generate_recovery_codes, verify_recovery_code};
pub use reset::{ResetConfirmation, ResetRequest, confirm_reset, request_reset};
pub use session::{
    InMemorySessionStore, Session, SessionStore, generate_session_token, hash_session_token,
    validate_session, verify_session_token,
};
pub use signing::{SigningKey, verify_signature};
pub use sso_state::{
    PENDING_SIGN_IN_SECS, PendingSignIn, SsoStatePayload, sign_pending, sign_state, verify_pending,
    verify_state,
};
pub use totp::{
    generate_otpauth_url, generate_qr_code, generate_secret, verify_totp, verify_totp_at,
};
pub use verification::{
    VerificationKind, VerificationToken, build_verification_url, generate_email_verification_token,
    generate_invitation_token, generate_password_reset_token, hash_token, verify_token,
};
pub use ws_auth::{extract_ws_bearer, extract_ws_session_cookie};
