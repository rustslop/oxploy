//! Auth extractors for session cookie and API key authentication.
//!
//! Supports two authentication methods:
//! 1. Session cookie (`__Host-oxploy_session`) — for browser clients
//! 2. API key via `Sec-WebSocket-Protocol: bearer.{key}` or `Authorization: Bearer {key}` — for API clients

#![allow(clippy::use_self)]

use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, COOKIE, SEC_WEBSOCKET_PROTOCOL};
use axum::http::request::Parts;
use oxploy_auth::{extract_session_token, hash_session_token};
use oxploy_infra::db::services::auth as auth_service;

use crate::error::ApiError;
use crate::state::AppState;

/// Authenticated user extracted from session cookie or API key.
#[derive(Debug, Clone)]
pub struct AuthUser {
    /// User ID.
    pub user_id: String,
    /// Whether the user is an admin.
    pub is_admin: bool,
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let db = state.db.clone();
        async move {
            // Try API key from Sec-WebSocket-Protocol header first (for WebSocket auth)
            if let Some(auth_user) = try_api_key_from_ws_protocol(parts, &db).await? {
                return Ok(auth_user);
            }

            // Try API key from Authorization header
            if let Some(auth_user) = try_api_key_from_auth_header(parts, &db).await? {
                return Ok(auth_user);
            }

            // Try session cookie
            if let Some(auth_user) = try_session_cookie(parts, &db).await? {
                return Ok(auth_user);
            }

            Err(ApiError::Unauthorized)
        }
    }
}

/// Optional authentication — always succeeds but may be `None`.
#[derive(Debug, Clone)]
pub struct MaybeAuthUser(pub Option<AuthUser>);

impl FromRequestParts<AppState> for MaybeAuthUser {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        let db = state.db.clone();
        async move {
            let auth_user = async {
                // Try all auth methods, return None if all fail
                if let Some(user) = try_api_key_from_ws_protocol(parts, &db).await.ok().flatten() {
                    return Some(user);
                }
                if let Some(user) = try_api_key_from_auth_header(parts, &db).await.ok().flatten() {
                    return Some(user);
                }
                if let Some(user) = try_session_cookie(parts, &db).await.ok().flatten() {
                    return Some(user);
                }
                None
            };
            Ok(MaybeAuthUser(auth_user.await))
        }
    }
}

/// Try to extract an API key from the `Sec-WebSocket-Protocol: bearer.{key}` header.
async fn try_api_key_from_ws_protocol(
    parts: &Parts,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<AuthUser>, ApiError> {
    let header = parts.headers.get(SEC_WEBSOCKET_PROTOCOL).and_then(|v| v.to_str().ok());

    let Some(header_value) = header else { return Ok(None) };

    let key = header_value
        .strip_prefix("bearer.")
        .or_else(|| header_value.strip_prefix("Bearer."));

    let Some(key) = key else { return Ok(None) };

    authenticate_api_key(db, key).await
}

/// Try to extract an API key from the `Authorization: Bearer {key}` header.
async fn try_api_key_from_auth_header(
    parts: &Parts,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<AuthUser>, ApiError> {
    let header = parts.headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());

    let Some(header_value) = header else { return Ok(None) };

    let key = header_value
        .strip_prefix("Bearer ")
        .or_else(|| header_value.strip_prefix("bearer "));

    let Some(key) = key else { return Ok(None) };

    authenticate_api_key(db, key).await
}

/// Look up an API key in the database and return the associated user.
async fn authenticate_api_key(
    db: &sea_orm::DatabaseConnection,
    raw_key: &str,
) -> Result<Option<AuthUser>, ApiError> {
    // Extract prefix (first 8 chars after "oxploy_" prefix)
    let prefix = raw_key
        .strip_prefix("oxploy_")
        .map(|s| {
            if s.len() >= 8 {
                &s[..8]
            } else {
                s
            }
        })
        .unwrap_or(raw_key);

    let Some(api_key_model) = auth_service::find_api_key_by_prefix(db, prefix).await? else {
        return Ok(None);
    };

    // Verify the key hash
    let key_hash = oxploy_auth::hash_api_key(raw_key);
    if key_hash != api_key_model.key {
        return Ok(None);
    }

    // Check if key is enabled
    if api_key_model.enabled == Some(false) {
        return Ok(None);
    }

    // Look up the user
    let user_id = api_key_model.reference_id;
    let is_admin = is_user_admin(db, &user_id).await?;

    Ok(Some(AuthUser { user_id, is_admin }))
}

/// Try to extract a session token from cookies and look it up in the DB.
///
/// Validates: expiration, revocation status. Performs rolling refresh of
/// `last_active_at` on every successful request.
async fn try_session_cookie(
    parts: &Parts,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<AuthUser>, ApiError> {
    let cookie_header = parts
        .headers
        .get(COOKIE)
        .and_then(|v| v.to_str().ok());

    let Some(cookie_header) = cookie_header else { return Ok(None) };

    let Some(token) = extract_session_token(cookie_header) else {
        return Ok(None);
    };

    // Hash the token before DB lookup — the DB stores only the SHA-256 hash.
    let token_hash = hash_session_token(token);
    let Some(session) = auth_service::find_session_by_token(db, &token_hash).await? else {
        return Ok(None);
    };

    // Check revocation.
    if session.is_revoked {
        return Ok(None);
    }

    // Check expiration.
    let now = chrono::Utc::now().naive_utc();
    if session.expires_at <= now {
        return Ok(None);
    }

    // Rolling refresh: touch last_active_at in the background (fire-and-forget).
    let db_clone = db.clone();
    let session_id = session.id.clone();
    tokio::spawn(async move {
        let _ = auth_service::touch_session_last_active(&db_clone, &session_id).await;
    });

    let is_admin = is_user_admin(db, &session.user_id).await?;

    Ok(Some(AuthUser {
        user_id: session.user_id,
        is_admin,
    }))
}

/// Check if a user has admin role.
async fn is_user_admin(
    db: &sea_orm::DatabaseConnection,
    user_id: &str,
) -> Result<bool, ApiError> {
    let user = auth_service::find_user_by_id(db, user_id).await?;
    Ok(user.is_some_and(|u| u.role == "admin"))
}
