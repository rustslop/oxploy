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
    /// Microsoft Entra ID (Azure) provider.
    Azure,
    /// Authentik provider.
    Authentik,
    /// Clerk provider.
    Clerk,
    /// Zitadel provider.
    Zitadel,
    /// GitLab provider.
    Gitlab,
    /// Bitbucket provider.
    Bitbucket,
    /// Discord provider.
    Discord,
    /// Infomaniak provider.
    Infomaniak,
    /// Gitea provider.
    Gitea,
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn oauth_provider_serde_roundtrip() {
        for provider in [
            OAuthProvider::Github,
            OAuthProvider::Gitlab,
            OAuthProvider::Bitbucket,
            OAuthProvider::Gitea,
        ] {
            let json = serde_json::to_string(&provider).unwrap();
            let back: OAuthProvider = serde_json::from_str(&json).unwrap();
            assert_eq!(back, provider);
        }
        assert_eq!(serde_json::to_string(&OAuthProvider::Bitbucket).unwrap(), "\"bitbucket\"");
        assert_eq!(serde_json::to_string(&OAuthProvider::Gitea).unwrap(), "\"gitea\"");
    }

    #[test]
    fn oauth_config_serde_roundtrip() {
        let config = OAuthConfig {
            provider: OAuthProvider::Google,
            client_id: "cid".into(),
            client_secret: "csecret".into(),
            redirect_uri: "https://example.com/callback".into(),
            authorize_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            userinfo_url: Some("https://openidconnect.googleapis.com/v1/userinfo".into()),
            scopes: vec!["openid".into(), "email".into()],
        };
        let json = serde_json::to_string(&config).unwrap();
        let back: OAuthConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back.provider, OAuthProvider::Google);
        assert_eq!(back.client_id, "cid");
        assert_eq!(back.scopes.len(), 2);
    }

    #[test]
    fn oauth_token_response_deserialize() {
        let json =
            r#"{"access_token":"at","refresh_token":"rt","token_type":"Bearer","expires_in":3600}"#;
        let resp: OAuthTokenResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.access_token, "at");
        assert_eq!(resp.refresh_token, Some("rt".into()));
    }

    #[test]
    fn oauth_user_info_deserialize() {
        let json = r#"{"provider_id":"123","email":"user@example.com","name":"Test User","avatar_url":null}"#;
        let info: OAuthUserInfo = serde_json::from_str(json).unwrap();
        assert_eq!(info.provider_id, "123");
        assert_eq!(info.email, Some("user@example.com".into()));
        assert!(info.avatar_url.is_none());
    }
}
