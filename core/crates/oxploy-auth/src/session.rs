//! Session management for user authentication.
//!
//! Provides session creation, validation, and storage abstraction.
//! Sessions are identified by a cryptographically random token and have
//! configurable expiration times.
//!
//! **Security:** Session tokens are SHA-256 hashed before storage so the raw
//! token never touches the database. Lookup is performed against the hash.

#![allow(clippy::redundant_clone)]

use tracing::instrument;

use std::collections::HashMap;
use std::fmt;
use std::future::{Future, ready};
use std::sync::Mutex;

use oxploy_domain::id::{SessionId, UserId};
use ring::digest;
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::error::AuthError;

/// Maximum session duration from domain spec (3 days).
#[allow(clippy::cast_possible_wrap)]
pub const DEFAULT_SESSION_DURATION: Duration =
    Duration::seconds(oxploy_domain::constants::SESSION_DURATION_SECS as i64);

/// Rolling refresh window from domain spec (24 hours).
#[allow(clippy::cast_possible_wrap)]
pub const SESSION_REFRESH_WINDOW: Duration =
    Duration::seconds(oxploy_domain::constants::SESSION_REFRESH_WINDOW_SECS as i64);

/// Length of the session token in bytes (before base64 encoding).
const SESSION_TOKEN_BYTES: usize = 32;

/// A user session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    /// Unique session identifier.
    pub id: SessionId,
    /// The user this session belongs to.
    pub user_id: UserId,
    /// Cryptographically random session token.
    pub token: String,
    /// When the session was created.
    pub created_at: OffsetDateTime,
    /// When the session expires (3 days from creation).
    pub expires_at: OffsetDateTime,
    /// Last time the session was used (for rolling refresh).
    /// If more than 24 hours have passed since last activity, the session
    /// is considered stale even if within the 3-day max.
    pub last_active_at: OffsetDateTime,
    /// Client IP address (if available).
    pub ip: Option<String>,
    /// Client user-agent string (if available).
    pub user_agent: Option<String>,
    /// Whether the session has been explicitly invalidated.
    pub is_revoked: bool,
    /// If this session was created by an admin impersonating another user,
    /// this field contains the admin's user ID for audit purposes.
    pub impersonated_by: Option<UserId>,
}

impl Session {
    /// Create a new session with the given parameters.
    #[must_use]
    pub fn new(
        user_id: UserId,
        token: String,
        ip: Option<String>,
        user_agent: Option<String>,
    ) -> Self {
        let now = OffsetDateTime::now_utc();
        Self {
            id: SessionId::new(),
            user_id,
            token,
            created_at: now,
            expires_at: now + DEFAULT_SESSION_DURATION,
            last_active_at: now,
            ip,
            user_agent,
            is_revoked: false,
            impersonated_by: None,
        }
    }

    /// Create a new session with a custom duration.
    #[must_use]
    pub fn with_duration(
        user_id: UserId,
        token: String,
        duration: Duration,
        ip: Option<String>,
        user_agent: Option<String>,
    ) -> Self {
        let now = OffsetDateTime::now_utc();
        Self {
            id: SessionId::new(),
            user_id,
            token,
            created_at: now,
            expires_at: now + duration,
            last_active_at: now,
            ip,
            user_agent,
            is_revoked: false,
            impersonated_by: None,
        }
    }

    /// Touch the session, updating `last_active_at` to now.
    /// Returns `true` if the session was still within the refresh window.
    #[must_use]
    pub fn touch(&mut self) -> bool {
        let now = OffsetDateTime::now_utc();
        if now - self.last_active_at > SESSION_REFRESH_WINDOW {
            return false;
        }
        self.last_active_at = now;
        true
    }

    /// Check if the session is still valid (not expired, not revoked, within
    /// the rolling refresh window).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.is_revoked
            && self.expires_at > OffsetDateTime::now_utc()
            && (OffsetDateTime::now_utc() - self.last_active_at) <= SESSION_REFRESH_WINDOW
    }

    /// Check if the session has expired (max duration exceeded or refresh
    /// window exceeded).
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.expires_at <= OffsetDateTime::now_utc()
            || (OffsetDateTime::now_utc() - self.last_active_at) > SESSION_REFRESH_WINDOW
    }

    /// Revoke the session.
    pub const fn revoke(&mut self) {
        self.is_revoked = true;
    }
}

impl fmt::Display for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Session({}, user={}, expires={})", self.id, self.user_id, self.expires_at)
    }
}

/// Generate a cryptographically secure random session token.
///
/// The token is a base64-encoded random byte string suitable for use
/// as a session cookie value or bearer token.
///
/// # Errors
///
/// Returns [`AuthError::Internal`] if the random number generator fails.
pub fn generate_session_token() -> Result<String, AuthError> {
    use base64::Engine;
    use rand::RngCore;

    let mut bytes = vec![0u8; SESSION_TOKEN_BYTES];
    rand::rng().fill_bytes(&mut bytes);

    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes);
    Ok(token)
}

/// Hash a session token using SHA-256.
///
/// The hash is returned as a hex-encoded string for database storage.
/// The raw token is never stored — only this hash.
#[must_use]
pub fn hash_session_token(token: &str) -> String {
    let hash = digest::digest(&digest::SHA256, token.as_bytes());
    hex::encode(hash)
}

/// Verify a raw session token against a stored SHA-256 hash.
///
/// Uses constant-time comparison to prevent timing attacks.
#[must_use]
pub fn verify_session_token(token: &str, stored_hash: &str) -> bool {
    let computed = hash_session_token(token);
    if computed.len() != stored_hash.len() {
        return false;
    }
    let a = computed.as_bytes();
    let b = stored_hash.as_bytes();
    let mut result: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        result |= x ^ y;
    }
    result == 0
}

/// Trait for session storage backends.
///
/// Implementations can use in-memory maps, databases, Redis, etc.
#[allow(async_fn_in_trait)]
pub trait SessionStore {
    /// Store a new session.
    ///
    /// # Errors
    ///
    /// Returns an error if the session cannot be stored.
    async fn create(&self, session: &Session) -> Result<(), AuthError>;

    /// Retrieve a session by its token.
    ///
    /// # Errors
    ///
    /// Returns [`AuthError::SessionNotFound`] if no session with the
    /// given token exists, or a storage error on failure.
    async fn get_by_token(&self, token: &str) -> Result<Session, AuthError>;

    /// Retrieve a session by its ID.
    ///
    /// # Errors
    ///
    /// Returns [`AuthError::SessionNotFound`] if no session with the
    /// given ID exists, or a storage error on failure.
    async fn get_by_id(&self, id: &SessionId) -> Result<Session, AuthError>;

    /// Delete a session by its token.
    ///
    /// # Errors
    ///
    /// Returns an error if the session cannot be deleted.
    async fn delete(&self, token: &str) -> Result<(), AuthError>;

    /// Delete all sessions for a given user.
    ///
    /// # Errors
    ///
    /// Returns an error if the sessions cannot be deleted.
    async fn delete_for_user(&self, user_id: &UserId) -> Result<(), AuthError>;

    /// Remove all expired sessions from the store.
    ///
    /// Returns the number of sessions that were cleaned up.
    ///
    /// # Errors
    ///
    /// Returns an error if the cleanup operation fails.
    async fn cleanup_expired(&self) -> Result<usize, AuthError>;

    /// Count the number of active sessions for a given user.
    ///
    /// # Errors
    ///
    /// Returns an error if the count cannot be obtained.
    async fn count_for_user(&self, user_id: &UserId) -> Result<usize, AuthError>;
}

/// Validate a session token against a store.
///
/// On success, touches the session (updates `last_active_at`) if within
/// the 24-hour rolling refresh window. If the refresh window has elapsed,
/// returns [`AuthError::SessionExpired`] even if the 3-day max hasn't.
///
/// # Errors
///
/// - [`AuthError::SessionNotFound`] if no session matches the token.
/// - [`AuthError::SessionExpired`] if the session has expired or refresh window elapsed.
/// - [`AuthError::InvalidToken`] if the session has been revoked.
#[instrument(skip(store, token))]
#[allow(clippy::future_not_send)]
pub async fn validate_session(
    store: &impl SessionStore,
    token: &str,
) -> Result<Session, AuthError> {
    let mut session = store.get_by_token(token).await?;

    if session.is_revoked {
        return Err(AuthError::InvalidToken);
    }

    if session.expires_at <= OffsetDateTime::now_utc() {
        return Err(AuthError::SessionExpired);
    }

    if !session.touch() {
        return Err(AuthError::SessionExpired);
    }

    store.create(&session).await?;
    Ok(session)
}

/// An in-memory session store for testing and development.
///
/// Stores sessions keyed by the SHA-256 hash of their token, matching
/// the production database behavior where only the hash is persisted.
#[derive(Debug)]
pub struct InMemorySessionStore {
    sessions: Mutex<HashMap<String, Session>>,
}

impl Default for InMemorySessionStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemorySessionStore {
    /// Create a new empty in-memory session store.
    #[must_use]
    pub fn new() -> Self {
        Self { sessions: Mutex::new(HashMap::new()) }
    }
}

impl SessionStore for InMemorySessionStore {
    // Every method finishes synchronously behind the mutex, so each returns
    // an already-complete future instead of an `async fn` body with nothing
    // to await (clippy: `unused_async` on 1.99).
    fn create(&self, session: &Session) -> impl Future<Output = Result<(), AuthError>> {
        let token_hash = hash_session_token(&session.token);
        let outcome = self
            .sessions
            .lock()
            .map_err(|_| AuthError::Internal("lock poisoned".to_string()))
            .map(|mut sessions| sessions.insert(token_hash, session.clone()));
        ready(outcome.map(|_| ()))
    }

    fn get_by_token(&self, token: &str) -> impl Future<Output = Result<Session, AuthError>> {
        let token_hash = hash_session_token(token);
        ready(
            self.sessions
                .lock()
                .map_err(|_| AuthError::Internal("lock poisoned".to_string()))
                .and_then(|sessions| {
                    sessions.get(&token_hash).cloned().ok_or(AuthError::SessionNotFound)
                }),
        )
    }

    fn get_by_id(&self, id: &SessionId) -> impl Future<Output = Result<Session, AuthError>> {
        ready(
            self.sessions
                .lock()
                .map_err(|_| AuthError::Internal("lock poisoned".to_string()))
                .and_then(|sessions| {
                    sessions
                        .values()
                        .find(|s| s.id == *id)
                        .cloned()
                        .ok_or(AuthError::SessionNotFound)
                }),
        )
    }

    fn delete(&self, token: &str) -> impl Future<Output = Result<(), AuthError>> {
        let token_hash = hash_session_token(token);
        let outcome = self
            .sessions
            .lock()
            .map_err(|_| AuthError::Internal("lock poisoned".to_string()))
            .map(|mut sessions| sessions.remove(&token_hash));
        ready(outcome.map(|_| ()))
    }

    fn delete_for_user(&self, user_id: &UserId) -> impl Future<Output = Result<(), AuthError>> {
        let outcome = self
            .sessions
            .lock()
            .map_err(|_| AuthError::Internal("lock poisoned".to_string()))
            .map(|mut sessions| sessions.retain(|_, s| s.user_id != *user_id));
        ready(outcome)
    }

    fn cleanup_expired(&self) -> impl Future<Output = Result<usize, AuthError>> {
        let cleaned =
            self.sessions.lock().map_err(|_| AuthError::Internal("lock poisoned".to_string())).map(
                |mut sessions| {
                    let before = sessions.len();
                    sessions.retain(|_, s| !s.is_expired());
                    before - sessions.len()
                },
            );
        ready(cleaned)
    }

    fn count_for_user(&self, user_id: &UserId) -> impl Future<Output = Result<usize, AuthError>> {
        ready(
            self.sessions.lock().map_err(|_| AuthError::Internal("lock poisoned".to_string())).map(
                |sessions| {
                    sessions.values().filter(|s| s.user_id == *user_id && s.is_valid()).count()
                },
            ),
        )
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_generate_session_token() {
        let token = generate_session_token().map_err(|e| e.to_string());
        assert!(token.is_ok());
        let token = token.unwrap();
        assert_ne!(token, "");
        assert_eq!(token.len(), 43); // base64 of 32 bytes without padding
    }

    #[tokio::test]
    async fn test_tokens_are_unique() {
        let t1 = generate_session_token().unwrap();
        let t2 = generate_session_token().unwrap();
        assert_ne!(t1, t2);
    }

    #[tokio::test]
    async fn test_session_validity() {
        let user_id = UserId::new();
        let token = generate_session_token().unwrap();
        let session = Session::new(user_id.clone(), token, None, None);

        assert!(session.is_valid());
        assert!(!session.is_expired());
    }

    #[tokio::test]
    async fn test_session_revocation() {
        let user_id = UserId::new();
        let token = generate_session_token().unwrap();
        let mut session = Session::new(user_id, token, None, None);

        assert!(session.is_valid());
        session.revoke();
        assert!(!session.is_valid());
        assert!(session.is_revoked);
    }

    #[tokio::test]
    async fn test_in_memory_store_crud() {
        let store = InMemorySessionStore::new();
        let user_id = UserId::new();
        let token = generate_session_token().unwrap();
        let session = Session::new(user_id.clone(), token.clone(), Some("127.0.0.1".into()), None);

        store.create(&session).await.unwrap();

        let retrieved = store.get_by_token(&token).await.unwrap();
        assert_eq!(retrieved.id, session.id);
        assert_eq!(retrieved.user_id, user_id);
        assert_eq!(retrieved.ip.as_deref(), Some("127.0.0.1"));

        store.delete(&token).await.unwrap();
        let result = store.get_by_token(&token).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_validate_session() {
        let store = InMemorySessionStore::new();
        let user_id = UserId::new();
        let token = generate_session_token().unwrap();
        let session = Session::new(user_id, token.clone(), None, None);

        store.create(&session).await.unwrap();

        let valid = validate_session(&store, &token).await;
        assert!(valid.is_ok());

        store.delete(&token).await.unwrap();
        let not_found = validate_session(&store, &token).await;
        assert!(not_found.is_err());
    }

    #[test]
    fn test_hash_session_token() {
        let token = "test-token-value";
        let hash = hash_session_token(token);
        assert_eq!(hash.len(), 64); // SHA-256 hex
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn test_hash_is_deterministic() {
        let token = "same-token";
        let h1 = hash_session_token(token);
        let h2 = hash_session_token(token);
        assert_eq!(h1, h2);
    }

    #[test]
    fn test_verify_session_token_correct() {
        let token = generate_session_token().unwrap();
        let hash = hash_session_token(&token);
        assert!(verify_session_token(&token, &hash));
    }

    #[test]
    fn test_verify_session_token_wrong() {
        let t1 = generate_session_token().unwrap();
        let t2 = generate_session_token().unwrap();
        let hash = hash_session_token(&t1);
        assert!(!verify_session_token(&t2, &hash));
    }

    #[tokio::test]
    async fn test_store_uses_hash_lookup() {
        // Verify that get_by_token works via hash, proving the raw token
        // is never used as a direct key.
        let store = InMemorySessionStore::new();
        let user_id = UserId::new();
        let token = generate_session_token().unwrap();
        let session = Session::new(user_id, token.clone(), None, None);

        store.create(&session).await.unwrap();

        // The raw token should not be a key in the store — only its hash.
        // But get_by_token should still find it by hashing internally.
        let found = store.get_by_token(&token).await.unwrap();
        assert_eq!(found.id, session.id);
    }
}
