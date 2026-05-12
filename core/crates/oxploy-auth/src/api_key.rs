//! API key generation, hashing, and verification.
//!
//! API keys are generated with a prefix for easy identification and hashed
//! using SHA-256 before storage. The raw key is only returned to the user
//! once during creation.

use base64::Engine;
use ring::digest;
use serde::{Deserialize, Serialize};
use time::Duration;

use oxploy_domain::id::{ApiKeyId, OrganizationId, UserId};

use crate::error::AuthError;

/// Default length of the random portion of the API key (in bytes).
const API_KEY_BYTES: usize = 32;

/// Length of the SHA-256 hash output in hex.
#[allow(dead_code)]
const HASH_HEX_LENGTH: usize = 64;

/// Information about an API key returned to the caller after creation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyInfo {
    /// Unique API key identifier.
    pub id: ApiKeyId,
    /// The full API key (only returned once at creation time).
    pub key: String,
    /// The prefix of the key (for identification).
    pub prefix: String,
    /// A human-readable name for the key.
    pub name: String,
    /// The user who owns this key.
    pub user_id: UserId,
}

/// A stored (hashed) API key record for database persistence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredApiKey {
    /// Unique API key identifier.
    pub id: ApiKeyId,
    /// The hashed key (SHA-256 hex digest).
    pub key_hash: String,
    /// The prefix of the key (for identification).
    pub prefix: String,
    /// A human-readable name for the key.
    pub name: String,
    /// The user who owns this key.
    pub user_id: UserId,
    /// The organization this key belongs to.
    pub organization_id: Option<OrganizationId>,
    /// Optional expiration time.
    pub expires_at: Option<time::OffsetDateTime>,
    /// Whether the key has been revoked.
    pub is_revoked: bool,
    /// Rate limit: time window in seconds.
    pub rate_limit_window_secs: Option<u64>,
    /// Rate limit: max requests per window.
    pub max_requests: Option<u32>,
    /// Rate limit: token refill amount.
    pub refill_amount: Option<u32>,
    /// Rate limit: refill interval.
    pub refill_interval: Option<Duration>,
    /// Creation time.
    pub created_at: time::OffsetDateTime,
    /// Last time the key was used (if ever).
    pub last_used_at: Option<time::OffsetDateTime>,
}

impl StoredApiKey {
    /// Check if the stored API key is still valid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        if self.is_revoked {
            return false;
        }
        if let Some(expires_at) = self.expires_at {
            if expires_at <= time::OffsetDateTime::now_utc() {
                return false;
            }
        }
        true
    }
}

/// Generate a new API key with the given prefix.
///
/// Returns the full key in the format `{prefix}_{random_base64url}`.
///
/// # Arguments
///
/// * `prefix` - A short identifier prefix (e.g., "oxp")
///
/// # Errors
///
/// Returns [`AuthError::ApiKeyGeneration`] if the random bytes cannot be generated.
pub fn generate_api_key(prefix: &str) -> Result<String, AuthError> {
    use rand::RngCore;

    let mut bytes = vec![0u8; API_KEY_BYTES];
    rand::rng().fill_bytes(&mut bytes);

    let random_part = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes);

    Ok(format!("{prefix}_{random_part}"))
}

/// Hash an API key using SHA-256.
///
/// The hash is returned as a hex-encoded string for storage.
/// This is a one-way function; the original key cannot be recovered.
#[must_use]
pub fn hash_api_key(key: &str) -> String {
    let hash = digest::digest(&digest::SHA256, key.as_bytes());
    hex::encode(hash)
}

/// Verify an API key against a stored hash.
///
/// Returns `Ok(true)` if the key matches the hash, `Ok(false)` if it doesn't.
///
/// # Errors
///
/// This function does not return errors under normal conditions.
/// The `Result` return type is kept for forward compatibility.
#[allow(clippy::missing_errors_doc)]
pub fn verify_api_key(key: &str, hash: &str) -> Result<bool, AuthError> {
    let computed_hash = hash_api_key(key);

    // Constant-time comparison to prevent timing attacks
    if computed_hash.len() != hash.len() {
        return Ok(false);
    }

    // Use subtle::ConstantTimeEq for constant-time comparison
    let a = computed_hash.as_bytes();
    let b = hash.as_bytes();
    let mut result: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        result |= x ^ y;
    }
    Ok(result == 0)
}

/// Create a new API key with full metadata.
///
/// Generates the key, hashes it, and returns both the `ApiKeyInfo`
/// (with the raw key for the user) and the `StoredApiKey` (with the hash
/// for database storage).
///
/// # Errors
///
/// Returns [`AuthError::ApiKeyGeneration`] if key generation fails.
pub fn create_api_key(
    prefix: &str,
    name: String,
    user_id: UserId,
    expires_at: Option<time::OffsetDateTime>,
) -> Result<(ApiKeyInfo, StoredApiKey), AuthError> {
    let key = generate_api_key(prefix)?;
    let id = ApiKeyId::new();
    let key_hash = hash_api_key(&key);
    let now = time::OffsetDateTime::now_utc();

    let prefix_part = key.split('_').next().unwrap_or(prefix).to_owned();

    let info = ApiKeyInfo {
        id: id.clone(),
        key,
        prefix: prefix_part.clone(),
        name: name.clone(),
        user_id: user_id.clone(),
    };

    let stored = StoredApiKey {
        id,
        key_hash,
        prefix: prefix_part,
        name,
        user_id,
        organization_id: None,
        expires_at,
        is_revoked: false,
        rate_limit_window_secs: None,
        max_requests: None,
        refill_amount: None,
        refill_interval: None,
        created_at: now,
        last_used_at: None,
    };

    Ok((info, stored))
}

/// Extract the prefix from an API key.
///
/// API keys are formatted as `{prefix}_{random}`, so this extracts
/// the portion before the first underscore.
#[must_use]
pub fn extract_prefix(key: &str) -> String {
    key.split('_').next().unwrap_or("unknown").to_owned()
}

/// Token-bucket state for rate-limiting an API key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RateLimitState {
    /// Remaining tokens in the current window.
    pub remaining: u32,
    /// Timestamp (epoch seconds) when the bucket was last refilled.
    pub last_refill_at: u64,
}

impl RateLimitState {
    /// Create a new rate-limit state with full tokens.
    #[must_use]
    pub fn new(max_requests: u32) -> Self {
        Self { remaining: max_requests, last_refill_at: 0 }
    }

    /// Check and consume one token, refilling if a window has elapsed.
    ///
    /// Returns `Ok(())` if a token was consumed, or
    /// `Err(AuthError::RateLimitExceeded)` if the bucket is empty.
    pub fn check_and_consume(
        &mut self,
        key: &StoredApiKey,
        now_secs: u64,
    ) -> Result<(), AuthError> {
        let window = key.rate_limit_window_secs.unwrap_or(60);
        let max = key.max_requests.unwrap_or(100);
        let refill_amount = key.refill_amount.unwrap_or(max);
        let refill_interval_secs: u64 =
            key.refill_interval.map_or(window, |d| d.whole_seconds().max(0).unsigned_abs());

        // Refill tokens if enough time has passed
        let elapsed = now_secs.saturating_sub(self.last_refill_at);
        if elapsed >= refill_interval_secs && refill_interval_secs > 0 {
            let refill_count = u32::try_from(elapsed / refill_interval_secs).unwrap_or(u32::MAX);
            self.remaining = (self.remaining + refill_count * refill_amount).min(max);
            self.last_refill_at = now_secs;
        }

        if self.remaining == 0 {
            return Err(AuthError::RateLimitExceeded);
        }

        self.remaining -= 1;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_api_key() {
        let key = generate_api_key("oxp").map_err(|e| e.to_string());
        assert!(key.is_ok());
        let key = key.unwrap();
        assert!(key.starts_with("oxp_"));
        assert!(key.len() > 10);
    }

    #[test]
    fn test_keys_are_unique() {
        let k1 = generate_api_key("oxp").unwrap();
        let k2 = generate_api_key("oxp").unwrap();
        assert_ne!(k1, k2);
    }

    #[test]
    fn test_hash_api_key() {
        let key = generate_api_key("oxp").unwrap();
        let hash = hash_api_key(&key);

        assert_eq!(hash.len(), HASH_HEX_LENGTH);
        // All hex characters
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn test_verify_api_key_correct() {
        let key = generate_api_key("oxp").unwrap();
        let hash = hash_api_key(&key);

        let result = verify_api_key(&key, &hash).map_err(|e| e.to_string());
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn test_verify_api_key_wrong() {
        let key1 = generate_api_key("oxp").unwrap();
        let key2 = generate_api_key("oxp").unwrap();
        let hash = hash_api_key(&key1);

        let result = verify_api_key(&key2, &hash).map_err(|e| e.to_string());
        assert!(result.is_ok());
        assert!(!result.unwrap());
    }

    #[test]
    fn test_extract_prefix() {
        let key = generate_api_key("test").unwrap();
        let prefix = extract_prefix(&key);
        assert_eq!(prefix, "test");
    }

    #[test]
    fn test_create_api_key() {
        let user_id = UserId::new();
        let result = create_api_key("oxp", "my-key".into(), user_id.clone(), None)
            .map_err(|e| e.to_string());
        assert!(result.is_ok());

        let (info, stored) = result.unwrap();
        assert_eq!(info.user_id, user_id);
        assert!(info.key.starts_with("oxp_"));
        assert_eq!(info.name, "my-key");

        assert_eq!(stored.user_id, user_id);
        assert_eq!(stored.key_hash.len(), HASH_HEX_LENGTH);
        assert!(stored.is_valid());

        // Verify the raw key matches the stored hash
        assert!(verify_api_key(&info.key, &stored.key_hash).unwrap());
    }

    #[test]
    fn test_stored_api_key_expiry() {
        let user_id = UserId::new();
        let (_, mut stored) = create_api_key("oxp", "expired".into(), user_id, None)
            .map_err(|e| e.to_string())
            .unwrap();

        // Not expired yet
        assert!(stored.is_valid());

        // Set expiry in the past
        stored.expires_at = Some(time::OffsetDateTime::now_utc() - time::Duration::seconds(1));
        assert!(!stored.is_valid());

        // Revoke
        stored.is_revoked = true;
        assert!(!stored.is_valid());
    }

    #[test]
    fn rate_limit_allows_within_budget() {
        let user_id = UserId::new();
        let (_, mut stored) = create_api_key("oxp", "limited".into(), user_id, None).unwrap();
        stored.rate_limit_window_secs = Some(60);
        stored.max_requests = Some(5);

        let mut state = RateLimitState::new(5);
        for i in 0..5 {
            assert!(state.check_and_consume(&stored, 100 + i).is_ok());
        }
        // 6th request should be rate-limited
        assert!(matches!(
            state.check_and_consume(&stored, 105),
            Err(AuthError::RateLimitExceeded)
        ));
    }

    #[test]
    fn rate_limit_refills_after_window() {
        let user_id = UserId::new();
        let (_, mut stored) = create_api_key("oxp", "limited".into(), user_id, None).unwrap();
        stored.rate_limit_window_secs = Some(60);
        stored.max_requests = Some(2);
        stored.refill_amount = Some(2);
        stored.refill_interval = Some(Duration::seconds(60));

        let mut state = RateLimitState::new(2);
        assert!(state.check_and_consume(&stored, 100).is_ok());
        assert!(state.check_and_consume(&stored, 101).is_ok());
        assert!(state.check_and_consume(&stored, 102).is_err());

        // After 60s, should refill
        assert!(state.check_and_consume(&stored, 160).is_ok());
    }
}
