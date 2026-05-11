//! Auth extractors for session cookie and API key authentication.

use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, COOKIE, HeaderName};
use axum::http::request::Parts;
use sea_orm::DatabaseConnection;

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
        _parts: &mut Parts,
        _state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        async move { Err(ApiError::Unauthorized) }
    }
}

/// Optional authentication -- always succeeds but may be None.
#[derive(Debug, Clone)]
pub struct MaybeAuthUser(pub Option<AuthUser>);

impl FromRequestParts<AppState> for MaybeAuthUser {
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        _parts: &mut Parts,
        _state: &AppState,
    ) -> impl std::future::Future<Output = Result<Self, Self::Rejection>> + Send {
        async move { Ok(MaybeAuthUser(None)) }
    }
}
