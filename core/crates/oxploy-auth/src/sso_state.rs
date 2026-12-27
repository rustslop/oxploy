//! Maps to: dokploy/packages/server/src/lib/auth.ts (OAuth/OIDC `state` handling)
//!
//! Tamper-proof, self-contained `state` tokens for OAuth/SSO redirect flows.
//!
//! The browser round-trips the state through the identity provider, so it must
//! be unforgeable (HMAC-SHA256 signature) and expiring. The signing key is the
//! platform master key (`OXPLOY_DATA_KEY`); when the env var is absent a
//! per-process random key is used, which still prevents forgery within the
//! process lifetime (SSO flows never need to survive a restart because the
//! state only lives for the duration of a redirect).

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::hmac;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use time::OffsetDateTime;

use crate::error::AuthError;

/// Signed-state lifetime: 10 minutes covers any interactive redirect flow.
pub const STATE_MAX_AGE_SECS: i64 = 600;

/// Payload carried through the OAuth/SSO redirect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SsoStatePayload {
    /// Provider selector the flow was started with (SSO provider id or
    /// lowercase social-provider name).
    pub provider: String,
    /// When linking (not signing in), the already-authenticated user id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// Random nonce making each issued state unique.
    pub nonce: String,
    /// Unix-seconds expiry.
    pub exp: i64,
}

impl SsoStatePayload {
    /// Create a fresh payload for the given provider, valid for
    /// [`STATE_MAX_AGE_SECS`] seconds.
    #[must_use]
    pub fn new(provider: impl Into<String>, user_id: Option<String>) -> Self {
        Self {
            provider: provider.into(),
            user_id,
            nonce: hex::encode(rand::random::<[u8; 16]>()),
            exp: OffsetDateTime::now_utc().unix_timestamp() + STATE_MAX_AGE_SECS,
        }
    }
}

static STATE_KEY: LazyLock<hmac::Key> = LazyLock::new(|| {
    let secret = std::env::var("OXPLOY_DATA_KEY").unwrap_or_default();
    let bytes =
        if secret.is_empty() { rand::random::<[u8; 32]>().to_vec() } else { secret.into_bytes() };
    hmac::Key::new(hmac::HMAC_SHA256, &bytes)
});

/// Encode and sign a state payload.
///
/// Returns `base64url(payload).base64url(hmac)`.
#[must_use]
pub fn sign_state(payload: &SsoStatePayload) -> String {
    seal(payload)
}

fn seal(payload: &impl Serialize) -> String {
    let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(payload).unwrap_or_default());
    let tag = hmac::sign(&STATE_KEY, body.as_bytes());
    format!("{body}.{}", URL_SAFE_NO_PAD.encode(tag.as_ref()))
}

/// Verify a state token's signature and expiry, returning the payload.
///
/// # Errors
///
/// - [`AuthError::InvalidToken`] if the signature, encoding, or expiry fails.
pub fn verify_state(token: &str, provider: &str) -> Result<SsoStatePayload, AuthError> {
    let payload: SsoStatePayload = open(token)?;

    if OffsetDateTime::now_utc().unix_timestamp() > payload.exp {
        return Err(AuthError::InvalidToken);
    }
    // The state must round-trip for the same provider it was issued for,
    // preventing cross-provider code injection.
    if !payload.provider.eq_ignore_ascii_case(provider) {
        return Err(AuthError::InvalidToken);
    }
    Ok(payload)
}

/// Lifetime of a sign-in that waits for its second factor.
pub const PENDING_SIGN_IN_SECS: i64 = 300;

/// A sign-in whose first factor is proved and whose second is not yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSignIn {
    /// Who proved the first factor.
    pub pending_user_id: String,
    /// How: `password`, `oauth` or `sso`.
    pub method: String,
    /// The organization the session is to start in.
    pub organization_id: Option<String>,
    /// Unix-seconds expiry.
    pub exp: i64,
}

impl PendingSignIn {
    /// A pending sign-in valid for [`PENDING_SIGN_IN_SECS`] seconds.
    #[must_use]
    pub fn new(user_id: String, method: &str, organization_id: Option<String>) -> Self {
        Self {
            pending_user_id: user_id,
            method: method.to_owned(),
            organization_id,
            exp: OffsetDateTime::now_utc().unix_timestamp() + PENDING_SIGN_IN_SECS,
        }
    }
}

/// Encode and sign a pending sign-in.
#[must_use]
pub fn sign_pending(pending: &PendingSignIn) -> String {
    seal(pending)
}

/// Verify a pending sign-in's signature and expiry.
///
/// # Errors
///
/// - [`AuthError::InvalidToken`] if the signature, encoding, or expiry fails.
pub fn verify_pending(token: &str) -> Result<PendingSignIn, AuthError> {
    let pending: PendingSignIn = open(token)?;
    if OffsetDateTime::now_utc().unix_timestamp() > pending.exp {
        return Err(AuthError::InvalidToken);
    }
    Ok(pending)
}

fn open<T: serde::de::DeserializeOwned>(token: &str) -> Result<T, AuthError> {
    let (body, sig) = token.split_once('.').ok_or(AuthError::InvalidToken)?;
    let sig_bytes = URL_SAFE_NO_PAD.decode(sig).map_err(|_| AuthError::InvalidToken)?;
    hmac::verify(&STATE_KEY, body.as_bytes(), &sig_bytes).map_err(|_| AuthError::InvalidToken)?;

    let payload_bytes = URL_SAFE_NO_PAD.decode(body).map_err(|_| AuthError::InvalidToken)?;
    serde_json::from_slice(&payload_bytes).map_err(|_| AuthError::InvalidToken)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn sign_and_verify_roundtrip() {
        let payload = SsoStatePayload::new("sso_123", None);
        let token = sign_state(&payload);
        let verified = verify_state(&token, "sso_123").unwrap();
        assert_eq!(verified.provider, "sso_123");
        assert_eq!(verified.nonce, payload.nonce);
    }

    #[test]
    fn verify_rejects_tampered_token() {
        let token = sign_state(&SsoStatePayload::new("sso_123", None));
        let mutated = format!("{token}x");
        assert!(verify_state(&mutated, "sso_123").is_err());
    }

    #[test]
    fn verify_rejects_wrong_provider() {
        let token = sign_state(&SsoStatePayload::new("sso_123", None));
        assert!(verify_state(&token, "sso_456").is_err());
        // ...but is case-insensitive on the same provider
        assert!(verify_state(&token, "SSO_123").is_ok());
    }

    #[test]
    fn verify_rejects_expired() {
        let mut payload = SsoStatePayload::new("sso_123", None);
        payload.exp = OffsetDateTime::now_utc().unix_timestamp() - 1;
        let token = sign_state(&payload);
        assert!(verify_state(&token, "sso_123").is_err());
    }

    #[test]
    fn verify_rejects_garbage() {
        assert!(verify_state("", "sso").is_err());
        assert!(verify_state("no-dot", "sso").is_err());
        assert!(verify_state("....", "sso").is_err());
    }

    #[test]
    fn payload_carries_user_id_when_linking() {
        let payload = SsoStatePayload::new("github", Some("usr_1".into()));
        let token = sign_state(&payload);
        let verified = verify_state(&token, "github").unwrap();
        assert_eq!(verified.user_id.as_deref(), Some("usr_1"));
    }

    #[test]
    fn issued_payload_is_not_expired() {
        let payload = SsoStatePayload::new("google", None);
        assert!(OffsetDateTime::now_utc().unix_timestamp() <= payload.exp);
    }
}
