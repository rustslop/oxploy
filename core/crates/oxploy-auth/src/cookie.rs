//! Maps to: dokploy/apps/dokploy/server/auth.ts (session cookie handling)
//!
//! Session cookie management for the `__Host-oxploy_session` cookie.

use cookie::{Cookie, SameSite};

/// The session cookie name. Always `__Host-`-prefixed (CLAUDE.md binding
/// rule): the `__Host-` prefix forces Secure, `Path=/`, and no Domain.
///
/// Browsers treat `localhost` as trustworthy, so the Secure cookie also works
/// for plain-HTTP local dev (e.g. via the Vite proxy); only real http-on-LAN
/// deployments cannot use it — that is the accepted security tradeoff.
pub const SESSION_COOKIE_NAME: &str = "__Host-oxploy_session";

/// Default session duration in seconds (3 days).
pub const SESSION_DURATION_SECS: u64 = 3 * 24 * 60 * 60;

/// Rolling refresh window in seconds (24 hours).
pub const SESSION_REFRESH_WINDOW_SECS: u64 = 24 * 60 * 60;

/// Create a session cookie with the given token.
///
/// Always `__Host-oxploy_session` with Secure + HttpOnly + SameSite=Lax +
/// Path=/ (no Domain) — the `__Host-` requirements, per CLAUDE.md.
#[must_use]
pub fn create_session_cookie(token: &str) -> Cookie<'_> {
    build_session_cookie(
        SESSION_COOKIE_NAME,
        token,
        cookie::time::Duration::seconds(SESSION_DURATION_SECS.try_into().unwrap_or(i64::MAX)),
    )
}

/// Create a cleared (expired) session cookie for logout.
#[must_use]
pub fn create_clear_cookie() -> Cookie<'static> {
    build_session_cookie(SESSION_COOKIE_NAME, "", cookie::time::Duration::ZERO)
}

fn build_session_cookie<'a>(
    name: &'a str,
    value: &'a str,
    max_age: cookie::time::Duration,
) -> Cookie<'a> {
    Cookie::build((name, value))
        .secure(true)
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .max_age(max_age)
        .build()
}

/// Extract the session token from a Cookie header string.
/// The name is derived from [`SESSION_COOKIE_NAME`] — a single constant, no
/// string duplication across read/lookup sites.
#[must_use]
pub fn extract_session_token(cookie_header: &str) -> Option<&str> {
    let prefix = format!("{SESSION_COOKIE_NAME}=");
    cookie_header.split(';').map(str::trim).find_map(|pair| pair.strip_prefix(&prefix))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn create_session_cookie_properties() {
        let cookie = create_session_cookie("test-token");
        assert_eq!(cookie.name(), SESSION_COOKIE_NAME);
        assert_eq!(cookie.value(), "test-token");
        // __Host- prefix mandates all of these.
        assert_eq!(cookie.secure(), Some(true));
        assert!(cookie.http_only().unwrap_or(false));
        assert_eq!(cookie.same_site(), Some(SameSite::Lax));
        assert_eq!(cookie.path(), Some("/"));
        assert!(cookie.domain().is_none());
        assert!(cookie.name().starts_with("__Host-"));
    }

    #[test]
    fn create_clear_cookie_expires() {
        let cookie = create_clear_cookie();
        assert_eq!(cookie.name(), SESSION_COOKIE_NAME);
        assert_eq!(cookie.value(), "");
        assert!(cookie.max_age().is_some());
        assert_eq!(cookie.secure(), Some(true));
    }

    #[test]
    fn extract_token_from_header() {
        let header = format!("other=value; {SESSION_COOKIE_NAME}=my-token; foo=bar");
        assert_eq!(extract_session_token(&header), Some("my-token"));
    }

    #[test]
    fn extract_token_first_among_duplicates() {
        let header = format!("{SESSION_COOKIE_NAME}=first; {SESSION_COOKIE_NAME}=second");
        assert_eq!(extract_session_token(&header), Some("first"));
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
