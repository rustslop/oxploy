//! Soft Serve webhook parsing utilities.
//!
//! Maps to: dokploy/apps/dokploy/pages/api/deploy/[refreshToken].ts
//!   - `getProviderByHeader`  (soft-serve branch)
//!   - `extractCommitMessage` (soft-serve branch)
//!   - `extractHash`          (soft-serve branch)
//!   - `extractBranchName`    (soft-serve branch)
//!
//! Soft Serve sends `X-SoftServe-Event: push` with a body shaped like
//! GitHub's push (`ref`, `before`, `after`, `commits`), as read from its
//! `pkg/webhook/{webhook,push}.go`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// A parsed Soft Serve webhook payload.
///
/// Extracts branch name, commit hash, commit message, and repository
/// from the JSON body that Soft Serve sends on push events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoftServeWebhookPayload {
    /// The branch that was pushed to (without the `refs/heads/` prefix).
    pub branch: Option<String>,
    /// The commit hash (SHA) of the push.
    pub commit_hash: String,
    /// The first commit message from the push.
    pub commit_message: String,
    /// The repository name.
    pub repository: Option<String>,
}

/// Detect whether incoming webhook headers indicate a Soft Serve provider.
///
/// Returns `true` if the headers contain the `x-softserve-event` key.
pub fn detect_soft_serve_provider<S: std::hash::BuildHasher>(
    headers: &HashMap<String, String, S>,
) -> bool {
    headers.iter().any(|(k, _)| k.to_lowercase() == "x-softserve-event")
}

/// Parse Soft Serve webhook headers and JSON body into a structured payload.
///
/// The headers must contain `x-softserve-event`. The body should contain
/// the standard Soft Serve push event fields (`ref`, `after`, `commits`).
///
/// Returns [`SoftServeWebhookPayload`] with extracted fields, falling back
/// to sensible defaults (`"NEW COMMIT"` for missing commit info) when the
/// body is incomplete.
pub fn parse_soft_serve_headers<S: std::hash::BuildHasher>(
    headers: &HashMap<String, String, S>,
    body: &serde_json::Value,
) -> Option<SoftServeWebhookPayload> {
    let is_soft_serve = detect_soft_serve_provider(headers);
    if !is_soft_serve {
        return None;
    }

    let branch = extract_branch(headers, body);
    let commit_hash = extract_hash(body);
    let commit_message = extract_commit_message(body);
    let repository = body
        .get("repository")
        .and_then(|r| r.get("name"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_owned());

    Some(SoftServeWebhookPayload { branch, commit_hash, commit_message, repository })
}

/// Extract the branch name from a Soft Serve push event body.
///
/// Strips the `refs/heads/` prefix from the `ref` field.
/// Returns `None` if the `x-softserve-event` header is not a push event
/// or the body has no `ref` field.
fn extract_branch<S: std::hash::BuildHasher>(
    headers: &HashMap<String, String, S>,
    body: &serde_json::Value,
) -> Option<String> {
    let is_push = headers.get("x-softserve-event").is_some_and(|v| v.contains("push"));
    if !is_push {
        return None;
    }

    body.get("ref")
        .and_then(|v| v.as_str())
        .map(|r| r.strip_prefix("refs/heads/").unwrap_or(r).to_owned())
}

/// Extract the commit hash from a Soft Serve push event body.
///
/// Falls back to `"NEW COMMIT"` when `after` is missing.
fn extract_hash(body: &serde_json::Value) -> String {
    body.get("after").and_then(|v| v.as_str()).unwrap_or("NEW COMMIT").to_owned()
}

/// Extract the first commit message from a Soft Serve push event body.
///
/// Falls back to `"NEW COMMIT"` when the commits array is empty or missing.
fn extract_commit_message(body: &serde_json::Value) -> String {
    body.get("commits")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"))
        .and_then(|v| v.as_str())
        .unwrap_or("NEW COMMIT")
        .to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// Build a header map from key-value pairs (lower-cased keys).
    fn make_headers(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_lowercase(), (*v).to_owned())).collect()
    }

    /// Build a Soft Serve push body with sensible defaults.
    fn make_body(message: &str, hash: &str, branch: &str) -> serde_json::Value {
        serde_json::json!({
            "event": "push",
            "ref": format!("refs/heads/{branch}"),
            "after": hash,
            "commits": [{ "message": message }],
            "repository": { "name": "test-repo" }
        })
    }

    // -----------------------------------------------------------------------
    // detect_soft_serve_provider
    // -----------------------------------------------------------------------

    #[test]
    fn detect_soft_serve_provider_true() {
        let headers = make_headers(&[("x-softserve-event", "push")]);
        assert!(detect_soft_serve_provider(&headers));
    }

    #[test]
    fn detect_soft_serve_provider_false_no_header() {
        let headers = make_headers(&[("x-github-event", "push")]);
        assert!(!detect_soft_serve_provider(&headers));
    }

    #[test]
    fn detect_soft_serve_provider_false_empty() {
        let headers = HashMap::new();
        assert!(!detect_soft_serve_provider(&headers));
    }

    #[test]
    fn detect_soft_serve_provider_case_insensitive() {
        let headers = make_headers(&[("X-SoftServe-Event", "push")]);
        assert!(detect_soft_serve_provider(&headers));
    }

    // -----------------------------------------------------------------------
    // parse_soft_serve_headers
    // -----------------------------------------------------------------------

    #[test]
    fn parse_full_push_payload() {
        let headers = make_headers(&[("x-softserve-event", "push")]);
        let body = make_body(
            "feat: add new feature",
            "3c91c24ef9560bddc695bce138bf8a7094ec3df5",
            "feat/add-new",
        );
        let payload = parse_soft_serve_headers(&headers, &body).unwrap();
        assert_eq!(payload.branch.as_deref(), Some("feat/add-new"));
        assert_eq!(payload.commit_hash, "3c91c24ef9560bddc695bce138bf8a7094ec3df5");
        assert_eq!(payload.commit_message, "feat: add new feature");
        assert_eq!(payload.repository.as_deref(), Some("test-repo"));
    }

    #[test]
    fn parse_returns_none_for_non_soft_serve() {
        let headers = make_headers(&[("x-github-event", "push")]);
        let body = make_body("msg", "abc123", "main");
        assert!(parse_soft_serve_headers(&headers, &body).is_none());
    }

    #[test]
    fn parse_missing_body_fields_use_defaults() {
        let headers = make_headers(&[("x-softserve-event", "push")]);
        let body = serde_json::json!({});
        let payload = parse_soft_serve_headers(&headers, &body).unwrap();
        assert!(payload.branch.is_none());
        assert_eq!(payload.commit_hash, "NEW COMMIT");
        assert_eq!(payload.commit_message, "NEW COMMIT");
        assert!(payload.repository.is_none());
    }

    #[test]
    fn parse_non_push_event_no_branch() {
        let headers = make_headers(&[("x-softserve-event", "delete")]);
        let body = make_body("msg", "abc123", "main");
        let payload = parse_soft_serve_headers(&headers, &body).unwrap();
        // Non-push events should not extract a branch
        assert!(payload.branch.is_none());
        assert_eq!(payload.commit_hash, "abc123");
    }

    #[test]
    fn parse_empty_commits_array() {
        let headers = make_headers(&[("x-softserve-event", "push")]);
        let body = serde_json::json!({
            "event": "push",
            "ref": "refs/heads/main",
            "after": "deadbeef",
            "commits": []
        });
        let payload = parse_soft_serve_headers(&headers, &body).unwrap();
        assert_eq!(payload.commit_message, "NEW COMMIT");
        assert_eq!(payload.commit_hash, "deadbeef");
    }

    #[test]
    fn parse_missing_commits_field() {
        let headers = make_headers(&[("x-softserve-event", "push")]);
        let body = serde_json::json!({
            "event": "push",
            "ref": "refs/heads/main",
            "after": "abcdef"
        });
        let payload = parse_soft_serve_headers(&headers, &body).unwrap();
        assert_eq!(payload.commit_message, "NEW COMMIT");
    }

    #[test]
    fn parse_ref_without_prefix() {
        let headers = make_headers(&[("x-softserve-event", "push")]);
        let body = serde_json::json!({
            "ref": "main",
            "after": "sha123"
        });
        let payload = parse_soft_serve_headers(&headers, &body).unwrap();
        assert_eq!(payload.branch.as_deref(), Some("main"));
    }

    // -----------------------------------------------------------------------
    // Serialization
    // -----------------------------------------------------------------------

    #[test]
    fn payload_serialize_roundtrip() {
        let payload = SoftServeWebhookPayload {
            branch: Some("main".to_owned()),
            commit_hash: "abc123".to_owned(),
            commit_message: "init".to_owned(),
            repository: Some("myrepo".to_owned()),
        };
        let json = serde_json::to_string(&payload).unwrap();
        let deserialized: SoftServeWebhookPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized, payload);
    }

    #[test]
    fn payload_with_none_fields_serialize() {
        let payload = SoftServeWebhookPayload {
            branch: None,
            commit_hash: "NEW COMMIT".to_owned(),
            commit_message: "NEW COMMIT".to_owned(),
            repository: None,
        };
        let json = serde_json::to_string(&payload).unwrap();
        let deserialized: SoftServeWebhookPayload = serde_json::from_str(&json).unwrap();
        assert!(deserialized.branch.is_none());
        assert!(deserialized.repository.is_none());
    }
}
