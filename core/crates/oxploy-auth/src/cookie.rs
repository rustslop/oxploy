//! Maps to: dokploy/apps/dokploy/server/auth.ts (session cookie handling)
//!
//! Session cookie management for the `__Host-oxploy_session` cookie.

use cookie::{Cookie, SameSite};

/// The session cookie name.
pub const SESSION_COOKIE_NAME: &str = "__Host-oxploy_session";

/// Default session duration in seconds (3 days).
pub const SESSION_DURATION_SECS: u64 = 3 * 24 * 60 * 60;

/// Rolling refresh window in seconds (24 hours).
pub const SESSION_REFRESH_WINDOW_SECS: u64 = 24 * 60 * 60;

/// Create a session cookie with the given token.
#[must_use]
pub fn create_session_cookie(token: &str, secure: bool) -> Cookie<'_> {
    Cookie::build((SESSION_COOKIE_NAME, token))
        .secure(secure)
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .max_age(cookie::time::Duration::seconds(SESSION_DURATION_SECS.try_into().unwrap_or(i64::MAX)))
        .build()
}

/// Create a cleared (expired) session cookie for logout.
#[must_use]
pub fn create_clear_cookie() -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE_NAME, ""))
        .secure(true)
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .max_age(cookie::time::Duration::ZERO)
        .build()
}

/// Extract the session token from a Cookie header string.
#[must_use]
pub fn extract_session_token(cookie_header: &str) -> Option<&str> {
    for pair in cookie_header.split(';') {
        let pair = pair.trim();
        if let Some(token) = pair.strip_prefix(&format!("{SESSION_COOKIE_NAME}=")) {
            return Some(token);
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn create_session_cookie_properties() {
        let cookie = create_session_cookie("test-token", true);
        assert_eq!(cookie.name(), SESSION_COOKIE_NAME);
        assert_eq!(cookie.value(), "test-token");
        assert!(cookie.secure().unwrap_or(false));
        assert!(cookie.http_only().unwrap_or(false));
        assert_eq!(cookie.same_site(), Some(SameSite::Lax));
        assert_eq!(cookie.path(), Some("/"));
    }

    #[test]
    fn create_clear_cookie_expires() {
        let cookie = create_clear_cookie();
        assert_eq!(cookie.value(), "");
        assert!(cookie.max_age().is_some());
    }

    #[test]
    fn extract_token_from_header() {
        let header = format!("other=value; {SESSION_COOKIE_NAME}=my-token; foo=bar");
        assert_eq!(extract_session_token(&header), Some("my-token"));
    }

    #[test]
    fn extract_token_missing() {
        let header = "other=value; foo=bar";
        assert_eq!(extract_session_token(header), None);
    }

    #[test]
    fn extract_token_empty_header() {
        assert_eq!(extract_session_token(""), None);
    }
}
