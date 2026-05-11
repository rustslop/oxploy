//! Maps to: dokploy/apps/dokploy/server/auth.ts (OAuth provider stubs)
//!
//! Provider types and configuration for external auth.
//! Actual HTTP flows will be implemented in `oxploy-providers`.

use serde::{Deserialize, Serialize};

/// Supported OAuth/OIDC providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OAuthProvider {
    /// Google provider.
    Google,
    /// GitHub provider.
    Github,
    /// GitLab provider.
    Gitlab,
    /// Generic OIDC provider.
    Oidc,
}

/// Configuration for an OAuth provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthConfig {
    /// The OAuth provider type.
    pub provider: OAuthProvider,
    /// Client ID from the provider.
    pub client_id: String,
    /// Client secret from the provider.
    pub client_secret: String,
    /// Redirect URI registered with the provider.
    pub redirect_uri: String,
    /// OAuth authorization endpoint URL.
    pub authorize_url: String,
    /// OAuth token exchange endpoint URL.
    pub token_url: String,
    /// OIDC user info endpoint URL (if applicable).
    pub userinfo_url: Option<String>,
    /// OAuth scopes to request.
    pub scopes: Vec<String>,
}

/// Result of a successful OAuth token exchange.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthTokenResponse {
    /// The access token.
    pub access_token: String,
    /// The refresh token (if provided).
    pub refresh_token: Option<String>,
    /// Token type (usually "Bearer").
    pub token_type: String,
    /// Seconds until the token expires.
    pub expires_in: Option<u64>,
}

/// User info extracted from an OAuth provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthUserInfo {
    /// Provider-specific user ID.
    pub provider_id: String,
    /// User email (if available).
    pub email: Option<String>,
    /// Display name.
    pub name: Option<String>,
    /// Avatar URL.
    pub avatar_url: Option<String>,
}
