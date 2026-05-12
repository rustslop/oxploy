//! WebSocket authentication helpers.
//!
//! Extracts authentication credentials from WebSocket upgrade requests.
//! Supports two methods:
//! - Session cookie (`__Host-oxploy_session`)
//! - `Sec-WebSocket-Protocol: bearer.{api_key}` subprotocol

/// The prefix used in the `Sec-WebSocket-Protocol` header for bearer tokens.
const BEARER_PREFIX: &str = "bearer.";

/// Extract a bearer token from a `Sec-WebSocket-Protocol` header value.
///
/// WebSocket clients can authenticate by setting the subprotocol to
/// `bearer.{api_key}`. This function extracts the API key portion.
///
/// Returns `Some(token)` if a valid bearer subprotocol is found, `None` otherwise.
#[must_use]
pub fn extract_ws_bearer(sec_ws_protocol: &str) -> Option<&str> {
    for proto in sec_ws_protocol.split(',') {
        let trimmed = proto.trim();
        if let Some(token) = trimmed.strip_prefix(BEARER_PREFIX) {
            if !token.is_empty() {
                return Some(token);
            }
        }
    }
    None
}

/// Extract the session token from a `Cookie` header for WebSocket auth.
///
/// Looks for the `__Host-oxploy_session` cookie.
#[must_use]
pub fn extract_ws_session_cookie(cookie_header: &str) -> Option<&str> {
    crate::cookie::extract_session_token(cookie_header)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn extract_bearer_simple() {
        let token = extract_ws_bearer("bearer.oxp_abc123");
        assert_eq!(token, Some("oxp_abc123"));
    }

    #[test]
    fn extract_bearer_multiple_protocols() {
        let token = extract_ws_bearer("graphql-ws, bearer.oxp_secret_key");
        assert_eq!(token, Some("oxp_secret_key"));
    }

    #[test]
    fn extract_bearer_no_match() {
        assert_eq!(extract_ws_bearer("graphql-ws"), None);
        assert_eq!(extract_ws_bearer(""), None);
    }

    #[test]
    fn extract_bearer_empty_token() {
        assert_eq!(extract_ws_bearer("bearer."), None);
    }

    #[test]
    fn extract_session_from_cookie() {
        let result = extract_ws_session_cookie("__Host-oxploy_session=abc123");
        assert_eq!(result, Some("abc123"));
    }

    #[test]
    fn extract_session_missing() {
        let result = extract_ws_session_cookie("other=value");
        assert_eq!(result, None);
    }
}
