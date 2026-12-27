//! Shared webhook types and parsing utilities.

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::error::ProviderError;

/// Identifies the git provider that sent a webhook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum GitProvider {
    /// GitHub.
    Github,
    /// GitLab.
    Gitlab,
    /// Gitea.
    Gitea,
    /// Bitbucket.
    Bitbucket,
    /// Azure DevOps.
    Azure,
}

impl std::fmt::Display for GitProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Github => write!(f, "github"),
            Self::Gitlab => write!(f, "gitlab"),
            Self::Gitea => write!(f, "gitea"),
            Self::Bitbucket => write!(f, "bitbucket"),
            Self::Azure => write!(f, "azure"),
        }
    }
}

impl GitProvider {
    /// Detect the git provider from incoming webhook headers.
    pub fn from_headers(headers: &reqwest::header::HeaderMap) -> Result<Self, ProviderError> {
        if headers.contains_key("x-github-event") || headers.contains_key("x-github-delivery") {
            return Ok(Self::Github);
        }
        if headers.contains_key("x-gitlab-event") || headers.contains_key("x-gitlab-token") {
            return Ok(Self::Gitlab);
        }
        if headers.contains_key("x-gitea-event") || headers.contains_key("x-gogs-event") {
            return Ok(Self::Gitea);
        }
        if headers.contains_key("x-event-key") {
            return Ok(Self::Bitbucket);
        }
        Err(ProviderError::InvalidSignature {
            provider: "unknown".to_owned(),
            reason: "no recognised webhook signature headers found".to_owned(),
        })
    }
}

/// The kind of webhook event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WebhookEventKind {
    /// A push to one or more refs.
    Push,
    /// A pull/merge request was opened, updated, or merged.
    PullRequest,
    /// A tag was created or deleted.
    Tag,
    /// A deployment was created (GitHub-specific).
    Deployment,
}

/// A parsed webhook event payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookEvent {
    /// Which provider sent this event.
    pub provider: GitProvider,
    /// The kind of event.
    pub kind: WebhookEventKind,
    /// The repository full name (e.g. `owner/repo`).
    pub repository: String,
    /// The ref that was pushed / targeted (branch or tag).
    pub r#ref: Option<String>,
    /// The commit SHA, if available.
    pub commit_sha: Option<String>,
    /// Raw JSON body for further processing.
    pub raw_body: serde_json::Value,
}

/// A webhook configuration record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Webhook {
    /// Provider-specific webhook ID.
    pub id: i64,
    /// The URL the webhook delivers to.
    pub url: String,
    /// The events the webhook is subscribed to.
    pub events: Vec<String>,
}

pub(crate) fn header_value_str(headers: &reqwest::header::HeaderMap, key: &str) -> Option<String> {
    headers.get(key).and_then(|v| v.to_str().ok()).map(|s| s.to_owned())
}

// ---------------------------------------------------------------------------
// Shared-secret signatures (P10.S04, GIT-014 and GIT-021)
// ---------------------------------------------------------------------------

/// The hash a webhook signature is an HMAC of the body with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureHash {
    /// HMAC-SHA1, as Bitbucket writes it (`sha1=`).
    Sha1,
    /// HMAC-SHA256, as GitHub, Gitea, Bitbucket and Soft Serve write it.
    Sha256,
}

impl SignatureHash {
    /// The hash a `sha1=` or `sha256=` prefix names, as Bitbucket writes in
    /// `X-Hub-Signature`. `None` for any other method.
    #[must_use]
    pub fn from_method(method: &str) -> Option<Self> {
        match method {
            "sha1" => Some(Self::Sha1),
            "sha256" => Some(Self::Sha256),
            _ => None,
        }
    }

    /// The signature of `body` under `secret`, as hex: what a host sends, so
    /// a test or a client can sign a delivery. `None` when the hash takes no
    /// key of this length, which no hash here does.
    #[must_use]
    pub fn sign(self, secret: &str, body: &[u8]) -> Option<String> {
        match self.mac(secret)? {
            SignatureMac::Sha1(mut mac) => {
                mac.update(body);
                Some(hex::encode(mac.finalize().into_bytes()))
            }
            SignatureMac::Sha256(mut mac) => {
                mac.update(body);
                Some(hex::encode(mac.finalize().into_bytes()))
            }
        }
    }

    /// An HMAC under `secret` with this hash, ready for the body.
    fn mac(self, secret: &str) -> Option<SignatureMac> {
        match self {
            Self::Sha1 => {
                Hmac::<sha1::Sha1>::new_from_slice(secret.as_bytes()).ok().map(SignatureMac::Sha1)
            }
            Self::Sha256 => {
                Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok().map(SignatureMac::Sha256)
            }
        }
    }
}

/// An HMAC under a secret, with one of the two hashes.
enum SignatureMac {
    /// HMAC-SHA1.
    Sha1(Hmac<sha1::Sha1>),
    /// HMAC-SHA256.
    Sha256(Hmac<Sha256>),
}

/// Whether `signature` is the HMAC of `body` under `secret` with `hash`.
///
/// `signature` is the hex digest, written with or without the `<method>=`
/// prefix: GitHub, Bitbucket and Soft Serve send `sha256=<hex>`, Gitea sends
/// the hex alone. The comparison is made on the digest's bytes in constant
/// time.
#[must_use]
pub fn hmac_signature_matches(
    signature: &str,
    secret: &str,
    body: &[u8],
    hash: SignatureHash,
) -> bool {
    let hex = signature.trim();
    let hex = hex
        .split_once('=')
        .filter(|(method, _)| SignatureHash::from_method(method) == Some(hash))
        .map_or(hex, |(_, digest)| digest)
        .trim();
    let Some(expected) = hex::decode(hex).ok().filter(|bytes| !bytes.is_empty()) else {
        return false;
    };
    match hash.mac(secret) {
        Some(SignatureMac::Sha1(mut mac)) => {
            mac.update(body);
            mac.verify_slice(&expected).is_ok()
        }
        Some(SignatureMac::Sha256(mut mac)) => {
            mac.update(body);
            mac.verify_slice(&expected).is_ok()
        }
        None => false,
    }
}

/// Whether two secrets are equal, in time that does not depend on where they
/// differ: for a host that sends its secret whole, as GitLab does in
/// `X-Gitlab-Token`.
#[must_use]
pub fn secret_matches(sent: &str, secret: &str) -> bool {
    let difference = u8::from(sent.len() != secret.len())
        | sent.bytes().zip(secret.bytes()).fold(0, |difference, (a, b)| difference | (a ^ b));
    difference == 0
}

/// An image a registry webhook says was pushed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryPush {
    /// The image without its tag, as the registry names it (`user/repo` for
    /// Docker Hub, `registry.example.com/project/repo` elsewhere).
    pub image: String,
    /// The tag pushed.
    pub tag: String,
}

/// The image and tag a registry webhook payload names (GIT-017).
///
/// Three shapes are read. Docker Hub sends `repository.repo_name` and
/// `push_data.tag`. Harbor sends `type: PUSH_ARTIFACT` with
/// `event_data.repository.repo_full_name` and the tag in
/// `event_data.resources[].tag`. Any other registry is read through two
/// top-level strings, `repository` (or `image`) and `tag`. A payload of none
/// of these names nothing.
#[must_use]
pub fn registry_push(payload: &serde_json::Value) -> Option<RegistryPush> {
    let string_at = |keys: &[&str]| {
        keys.iter()
            .try_fold(payload, |value, key| value.get(key))
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    if let (Some(image), Some(tag)) =
        (string_at(&["repository", "repo_name"]), string_at(&["push_data", "tag"]))
    {
        return Some(RegistryPush { image, tag });
    }
    if payload.get("type").and_then(|t| t.as_str()) == Some("PUSH_ARTIFACT")
        && let (Some(image), Some(tag)) = (
            string_at(&["event_data", "repository", "repo_full_name"]),
            payload
                .get("event_data")
                .and_then(|e| e.get("resources"))
                .and_then(|r| r.as_array())
                .and_then(|resources| resources.first())
                .and_then(|resource| resource.get("tag"))
                .and_then(|tag| tag.as_str())
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned),
        )
    {
        return Some(RegistryPush { image, tag });
    }
    let image = string_at(&["repository"]).or_else(|| string_at(&["image"]));
    image.zip(string_at(&["tag"])).map(|(image, tag)| RegistryPush { image, tag })
}

// ---------------------------------------------------------------------------
// Push payload extraction helpers (notifications-git tasks 2–3)
// ---------------------------------------------------------------------------

/// Skip keywords that suppress a webhook-triggered deploy, mirroring the
/// GitHub Actions skip list plus the dokploy-specific pair
/// (dokploy pages/api/deploy/github.ts + [refreshToken].ts).
pub const SKIP_CI_KEYWORDS: [&str; 7] = [
    "[skip ci]",
    "[ci skip]",
    "[no ci]",
    "[skip actions]",
    "[actions skip]",
    "[skip oxploy]",
    "[oxploy skip]",
];

/// Returns `true` when a commit message requests the deploy to be skipped.
#[must_use]
pub fn has_skip_keyword(commit_message: &str) -> bool {
    let lower = commit_message.to_lowercase();
    SKIP_CI_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// Extract the changed file paths from a push webhook payload.
///
/// Shape per provider:
/// - GitHub / Gitea: `commits[].{added,modified,removed}`
/// - GitLab: `commits[].{added,modified,removed}`
/// - Bitbucket: `push.changes[].new.paths[{path}]` (server sends it when the
///   webhook subscribes to path info)
///
/// Returns an empty list when the payload carries no file list — callers
/// treat "no changed files" as "deploy" (matching upstream).
#[must_use]
pub fn push_changed_files(provider: GitProvider, payload: &serde_json::Value) -> Vec<String> {
    if provider == GitProvider::Bitbucket {
        return payload
            .get("push")
            .and_then(|p| p.get("changes"))
            .and_then(|c| c.as_array())
            .map_or_default(|arr| {
                arr.iter()
                    .filter_map(|change| {
                        change
                            .get("new")
                            .and_then(|n| n.get("paths"))
                            .and_then(|p| p.as_array())
                            .map(|paths| {
                                paths
                                    .iter()
                                    .filter_map(|p| p.get("path").and_then(|p| p.as_str()))
                                    .map(str::to_owned)
                                    .collect::<Vec<_>>()
                            })
                    })
                    .flatten()
                    .collect()
            });
    }

    // GitHub / GitLab / Gitea share the commits[].{added,modified,removed} shape.
    payload.get("commits").and_then(|c| c.as_array()).map_or_default(|commits| {
        commits
            .iter()
            .flat_map(|commit| {
                ["added", "modified", "removed"].into_iter().flat_map(|key| {
                    commit.get(key).and_then(|v| v.as_array()).map_or_default(|arr| {
                        arr.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect::<Vec<_>>()
                    })
                })
            })
            .collect()
    })
}

/// Whether a GitHub `pull_request` payload is for a pull request whose head
/// is another repository than its base: one from a fork.
///
/// The ids of the two repositories decide. A payload without them is read
/// through the `fork` flag of the head repository, then through the two names;
/// and a head the payload names no repository of counts as a fork.
#[must_use]
pub fn github_pull_request_from_fork(payload: &serde_json::Value) -> bool {
    let pr = payload.get("pull_request").unwrap_or(payload);
    let at = |keys: &[&str]| keys.iter().try_fold(pr, |value, key| value.get(key));
    let head_id = at(&["head", "repo", "id"]).and_then(|v| v.as_i64());
    let base_id = at(&["base", "repo", "id"])
        .or_else(|| payload.get("repository").and_then(|r| r.get("id")))
        .and_then(|v| v.as_i64());
    if let (Some(head_id), Some(base_id)) = (head_id, base_id) {
        return head_id != base_id;
    }
    if at(&["head", "repo", "fork"]).and_then(|v| v.as_bool()) == Some(true) {
        return true;
    }
    let name = |keys: &[&str]| at(keys).and_then(|v| v.as_str()).map(str::to_ascii_lowercase);
    match (name(&["head", "repo", "full_name"]), name(&["base", "repo", "full_name"])) {
        (Some(head), Some(base)) => head != base,
        _ => true,
    }
}

/// Extract the head commit message from a push webhook payload.
#[must_use]
pub fn push_commit_message(provider: GitProvider, payload: &serde_json::Value) -> String {
    if provider == GitProvider::Bitbucket {
        return payload
            .get("push")
            .and_then(|p| p.get("changes"))
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("new"))
            .and_then(|n| n.get("target"))
            .and_then(|t| t.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or_default()
            .to_owned();
    }

    payload
        .get("head_commit")
        .and_then(|c| c.get("message"))
        .or_else(|| {
            payload
                .get("commits")
                .and_then(|c| c.as_array())
                .and_then(|arr| arr.last())
                .and_then(|c| c.get("message"))
        })
        .and_then(|m| m.as_str())
        .unwrap_or_default()
        .to_owned()
}

/// One branch a Bitbucket push moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchChange {
    /// The bare branch name.
    pub branch: String,
    /// The commit at its new head.
    pub commit_sha: Option<String>,
    /// The message of that commit.
    pub message: String,
    /// The files the change names.
    pub files: Vec<String>,
}

/// Every branch a Bitbucket push moved. Tags and deleted references are left
/// out.
#[must_use]
pub fn bitbucket_branch_changes(payload: &serde_json::Value) -> Vec<BranchChange> {
    let changes = payload["push"]["changes"].as_array().map_or_default(Vec::as_slice);
    changes
        .iter()
        .filter_map(|change| {
            let new = change.get("new")?;
            if new.get("type").and_then(|t| t.as_str()).is_some_and(|t| t != "branch") {
                return None;
            }
            let files = new["paths"]
                .as_array()
                .map_or_default(Vec::as_slice)
                .iter()
                .filter_map(|path| path["path"].as_str().map(str::to_owned))
                .collect();
            Some(BranchChange {
                branch: new["name"].as_str()?.to_owned(),
                commit_sha: new["target"]["hash"].as_str().map(str::to_owned),
                message: new["target"]["message"].as_str().unwrap_or_default().to_owned(),
                files,
            })
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn a_bitbucket_push_names_every_branch_and_no_tag() {
        let payload = serde_json::json!({"push": {"changes": [
            {"new": {"type": "tag", "name": "main"}},
            {"new": null},
            {"new": {"type": "branch", "name": "a", "target": {"hash": "h", "message": "m"}}},
            {"new": {"type": "branch", "name": "b"}},
        ]}});
        let branches: Vec<String> =
            super::bitbucket_branch_changes(&payload).into_iter().map(|c| c.branch).collect();
        assert_eq!(branches, ["a", "b"]);
    }

    use super::*;

    fn make_headers(pairs: &[(&str, &str)]) -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        for (key, value) in pairs {
            headers.insert(
                reqwest::header::HeaderName::from_bytes(key.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        headers
    }

    #[test]
    fn detect_github_from_event_header() {
        let headers = make_headers(&[("x-github-event", "push")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Github);
    }

    #[test]
    fn detect_github_from_delivery_header() {
        let headers = make_headers(&[("x-github-delivery", "abc-123")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Github);
    }

    #[test]
    fn detect_gitlab_from_event_header() {
        let headers = make_headers(&[("x-gitlab-event", "Push Hook")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Gitlab);
    }

    #[test]
    fn detect_gitlab_from_token_header() {
        let headers = make_headers(&[("x-gitlab-token", "secret")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Gitlab);
    }

    #[test]
    fn detect_gitea_from_event_header() {
        let headers = make_headers(&[("x-gitea-event", "push")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Gitea);
    }

    #[test]
    fn detect_gitea_from_gogs_header() {
        let headers = make_headers(&[("x-gogs-event", "push")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Gitea);
    }

    #[test]
    fn detect_bitbucket_from_event_key() {
        let headers = make_headers(&[("x-event-key", "repo:push")]);
        assert_eq!(GitProvider::from_headers(&headers).unwrap(), GitProvider::Bitbucket);
    }

    #[test]
    fn unknown_headers_return_error() {
        let headers = make_headers(&[("content-type", "application/json")]);
        assert!(GitProvider::from_headers(&headers).is_err());
    }

    #[test]
    fn empty_headers_return_error() {
        let headers = reqwest::header::HeaderMap::new();
        assert!(GitProvider::from_headers(&headers).is_err());
    }

    #[test]
    fn git_provider_display() {
        assert_eq!(GitProvider::Github.to_string(), "github");
        assert_eq!(GitProvider::Gitlab.to_string(), "gitlab");
        assert_eq!(GitProvider::Gitea.to_string(), "gitea");
        assert_eq!(GitProvider::Bitbucket.to_string(), "bitbucket");
    }

    #[test]
    fn header_value_str_extracts_present_key() {
        let headers = make_headers(&[("x-custom", "hello")]);
        assert_eq!(header_value_str(&headers, "x-custom"), Some("hello".to_string()));
    }

    #[test]
    fn header_value_str_returns_none_for_missing() {
        let headers = reqwest::header::HeaderMap::new();
        assert_eq!(header_value_str(&headers, "x-missing"), None);
    }

    #[test]
    fn webhook_event_serialization() {
        let event = WebhookEvent {
            provider: GitProvider::Github,
            kind: WebhookEventKind::Push,
            repository: "owner/repo".to_string(),
            r#ref: Some("main".to_string()),
            commit_sha: Some("abc123".to_string()),
            raw_body: serde_json::json!({}),
        };
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"github\""));
        assert!(json.contains("\"push\""));
    }

    #[test]
    fn skip_keywords_detected_case_insensitive() {
        assert!(has_skip_keyword("feat: thing [skip ci]"));
        assert!(has_skip_keyword("mixing [CI SKIP] case"));
        assert!(has_skip_keyword("[skip oxploy]"));
        assert!(has_skip_keyword("no deploy please\n[oxploy skip]"));
        assert!(!has_skip_keyword("normal commit"));
        assert!(!has_skip_keyword(""));
    }

    #[test]
    fn github_changed_files_from_commits() {
        let payload = serde_json::json!({
            "commits": [
                {"added": ["a.txt"], "modified": ["b.txt"], "removed": ["c.txt"]},
                {"modified": ["d.txt"]}
            ]
        });
        let files = push_changed_files(GitProvider::Github, &payload);
        assert_eq!(files, vec!["a.txt", "b.txt", "c.txt", "d.txt"]);
    }

    #[test]
    fn changed_files_empty_when_no_commits() {
        let files = push_changed_files(GitProvider::Gitlab, &serde_json::json!({}));
        assert_eq!(files, [] as [String; 0]);
    }

    #[test]
    fn bitbucket_changed_files_from_paths() {
        let payload = serde_json::json!({
            "push": {"changes": [{"new": {"paths": [{"path": "src/x.rs"}, {"path": "y.toml"}]}}]}
        });
        let files = push_changed_files(GitProvider::Bitbucket, &payload);
        assert_eq!(files, vec!["src/x.rs", "y.toml"]);
    }

    #[test]
    fn head_commit_message_preferred_over_last_commit() {
        let payload = serde_json::json!({
            "head_commit": {"message": "head msg"},
            "commits": [{"message": "older"}]
        });
        assert_eq!(push_commit_message(GitProvider::Github, &payload), "head msg");
    }

    #[test]
    fn commit_message_falls_back_to_last_commit() {
        let payload = serde_json::json!({
            "commits": [{"message": "first"}, {"message": "last"}]
        });
        assert_eq!(push_commit_message(GitProvider::Gitlab, &payload), "last");
    }

    #[test]
    fn bitbucket_commit_message_from_target() {
        let payload = serde_json::json!({
            "push": {"changes": [{"new": {"target": {"message": "bb msg"}}}]}
        });
        assert_eq!(push_commit_message(GitProvider::Bitbucket, &payload), "bb msg");
    }

    #[test]
    fn commit_message_empty_when_absent() {
        let payload = serde_json::json!({});
        assert_eq!(push_commit_message(GitProvider::Gitea, &payload), "");
    }
}
