//! The grant of a step-up confirmation (IAM-035).
//!
//! A user who typed their password or a 2FA code again gets a grant, and it
//! lets their session through destructive requests for a few minutes. Only
//! the SHA-256 of a grant is stored.

use ring::digest;
use serde::{Deserialize, Serialize};

use crate::error::AuthError;

/// Bytes of randomness in a grant.
const GRANT_BYTES: usize = 32;

/// A grant as `POST /auth/step-up` answers it: the value itself, and how
/// many seconds it lasts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepUpGrant {
    /// The value to send in the step-up header.
    pub grant: String,
    /// Seconds until the grant expires.
    pub expires_in: i64,
}

/// Make a new grant.
///
/// # Errors
///
/// Returns [`AuthError::ApiKeyGeneration`] if the random bytes cannot be made.
pub fn generate_grant() -> Result<String, AuthError> {
    use base64::Engine;
    use rand::RngCore;

    let mut bytes = vec![0u8; GRANT_BYTES];
    rand::rng().fill_bytes(&mut bytes);
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes))
}

/// The SHA-256 of a grant, as a hex string, for storage.
#[must_use]
pub fn hash_grant(grant: &str) -> String {
    hex::encode(digest::digest(&digest::SHA256, grant.as_bytes()))
}

/// Whether a grant matches a stored hash, compared in constant time.
#[must_use]
pub fn verify_grant(grant: &str, stored_hash: &str) -> bool {
    let computed = hash_grant(grant);
    computed.len() == stored_hash.len()
        && computed.bytes().zip(stored_hash.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
