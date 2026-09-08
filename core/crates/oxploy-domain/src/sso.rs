//! Maps to: dokploy/packages/server/src/db/schema/sso.ts (OIDC config shape)
//!
//! Pure types for durable SSO provider configuration and the OIDC
//! authorization-URL construction used by the sign-in redirect flow.

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

/// OIDC provider configuration, persisted as JSON on `sso_provider.oidc_config`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SsoOidcConfig {
    /// OAuth client id issued by the identity provider.
    pub client_id: String,
    /// OAuth client secret (stored encrypted-at-rest by the caller if desired).
    pub client_secret: String,
    /// Authorization endpoint URL.
    pub authorization_url: String,
    /// Token endpoint URL (code exchange).
    pub token_url: String,
    /// Optional userinfo endpoint URL; defaults to OIDC discovery heuristics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userinfo_url: Option<String>,
    /// Space-separated scopes to request.
    #[serde(default = "default_scopes")]
    pub scopes: String,
}

fn default_scopes() -> String {
    "openid email profile".to_owned()
}

impl SsoOidcConfig {
    /// Scope list split on whitespace.
    #[must_use]
    pub fn scope_list(&self) -> Vec<&str> {
        self.scopes.split_whitespace().collect()
    }
}

/// Build an OIDC authorization redirect URL.
///
/// Uses `response_type=code` and URL-encodes every query component so a
/// hostile issuer/redirect value cannot inject extra parameters.
#[must_use]
pub fn build_oidc_authorize_url(config: &SsoOidcConfig, redirect_uri: &str, state: &str) -> String {
    let mut url = format!(
        "{}{}client_id={}&redirect_uri={}&response_type=code&state={}",
        config.authorization_url,
        if config.authorization_url.contains('?') { '&' } else { '?' },
        urlencode(&config.client_id),
        urlencode(redirect_uri),
        urlencode(state),
    );
    if !config.scopes.trim().is_empty() {
        url.push_str("&scope=");
        url.push_str(&urlencode(&config.scopes));
    }
    url
}

/// Percent-encode a query component per `application/x-www-form-urlencoded`.
fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn config() -> SsoOidcConfig {
        SsoOidcConfig {
            client_id: "cid 1".into(),
            client_secret: "secret".into(),
            authorization_url: "https://idp.example/authorize".into(),
            token_url: "https://idp.example/token".into(),
            userinfo_url: Some("https://idp.example/userinfo".into()),
            scopes: "openid email".into(),
        }
    }

    #[test]
    fn authorize_url_contains_required_params() {
        let url = build_oidc_authorize_url(&config(), "https://app/cb", "st&ate");
        assert!(url.starts_with("https://idp.example/authorize?"));
        assert!(url.contains("client_id=cid%201"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("state=st%26ate"));
        assert!(url.contains("scope=openid%20email"));
    }

    #[test]
    fn authorize_url_uses_ampersand_when_issuer_has_query() {
        let mut cfg = config();
        cfg.authorization_url = "https://idp.example/authorize?tenant=t1".into();
        let url = build_oidc_authorize_url(&cfg, "https://app/cb", "s");
        assert!(url.starts_with("https://idp.example/authorize?tenant=t1&"));
    }

    #[test]
    fn authorize_url_omits_empty_scope() {
        let mut cfg = config();
        cfg.scopes = "   ".into();
        let url = build_oidc_authorize_url(&cfg, "https://app/cb", "s");
        assert!(!url.contains("scope="));
    }

    #[test]
    fn default_scopes_applied_on_deserialize() {
        let json = r#"{"client_id":"a","client_secret":"b","authorization_url":"https://x","token_url":"https://y"}"#;
        let cfg: SsoOidcConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.scopes, "openid email profile");
        assert_eq!(cfg.userinfo_url, None);
    }

    #[test]
    fn scope_list_splits_whitespace() {
        assert_eq!(config().scope_list(), vec!["openid", "email"]);
    }

    #[test]
    fn urlencode_keeps_unreserved_and_encodes_specials() {
        assert_eq!(urlencode("aZ09-_.~"), "aZ09-_.~");
        assert_eq!(urlencode("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(urlencode("é"), "%C3%A9");
    }
}
