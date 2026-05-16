//! Pure utility functions for webhook payload parsing.
//!
//! Maps to: `dokploy/apps/dokploy/pages/api/deploy/[refreshToken].ts`
//! (the `extractCommitMessage`, `extractImageTag`, `extractImageName`,
//! `extractImageTagFromRequest` exports).

/// Skip-CI keywords recognized in commit messages.
///
/// Matches GitHub's documented list:
/// <https://docs.github.com/en/actions/managing-workflow-runs-and-deployments/managing-workflow-runs/skipping-workflow-runs>
const SKIP_CI_KEYWORDS: &[&str] =
    &["[skip ci]", "[ci skip]", "[no ci]", "[skip actions]", "[actions skip]"];

/// Default message returned when no commit message can be extracted.
const DEFAULT_COMMIT_MESSAGE: &str = "NEW COMMIT";

/// Extract the commit message from a webhook payload based on the provider
/// indicated by the request headers.
///
/// This is a pure function that operates on `(headers, body)` key-value pairs.
/// The caller is responsible for mapping actual HTTP headers / JSON body into
/// the [`&str`] / [`serde_json::Value`] slices passed here.
///
/// # Provider detection
///
/// - **GitHub Packages** (`registry_package` event): returns a GHCR push message.
/// - **GitHub**: `head_commit.message`.
/// - **GitLab**: first commit message in `commits[]`.
/// - **Bitbucket**: `push.changes[0].new.target.message`.
/// - **Gitea**: first commit message in `commits[]`.
/// - **Soft Serve**: first commit message in `commits[]`.
pub fn extract_commit_message(
    github_event: Option<&str>,
    gitlab_event: Option<&str>,
    event_key: Option<&str>,
    gitea_event: Option<&str>,
    softserve_event: Option<&str>,
    body: &serde_json::Value,
) -> String {
    // GitHub Packages: registry_package events (container tags)
    if let Some(event) = github_event {
        if event == "registry_package" {
            if let Some(package_url) = body
                .pointer("/registry_package/package_version/package_url")
                .and_then(|v| v.as_str())
            {
                return format!("Docker GHCR image pushed: {package_url}");
            }
            return "Docker GHCR image pushed".to_owned();
        }
        // Regular GitHub: head_commit.message
        return body
            .pointer("/head_commit/message")
            .and_then(|v| v.as_str())
            .unwrap_or(DEFAULT_COMMIT_MESSAGE)
            .to_owned();
    }

    // GitLab
    if gitlab_event.is_some() {
        return body
            .pointer("/commits/0/message")
            .and_then(|v| v.as_str())
            .unwrap_or(DEFAULT_COMMIT_MESSAGE)
            .to_owned();
    }

    // Bitbucket
    if let Some(key) = event_key {
        if key.contains("repo:push") {
            return body
                .pointer("/push/changes/0/new/target/message")
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_COMMIT_MESSAGE)
                .to_owned();
        }
    }

    // Gitea
    if gitea_event.is_some() {
        return body
            .pointer("/commits/0/message")
            .and_then(|v| v.as_str())
            .unwrap_or(DEFAULT_COMMIT_MESSAGE)
            .to_owned();
    }

    // Soft Serve
    if softserve_event.is_some() {
        return body
            .pointer("/commits/0/message")
            .and_then(|v| v.as_str())
            .unwrap_or(DEFAULT_COMMIT_MESSAGE)
            .to_owned();
    }

    DEFAULT_COMMIT_MESSAGE.to_owned()
}

/// Check whether a commit message contains any recognized skip-CI keyword.
///
/// Returns `true` if any keyword in [`SKIP_CI_KEYWORDS`] is found as a
/// case-sensitive substring of `commit_message`.
pub fn should_skip_ci(commit_message: &str) -> bool {
    SKIP_CI_KEYWORDS.iter().any(|kw| commit_message.contains(kw))
}

/// Extract the Docker image **name** (without tag) from an image reference.
///
/// Handles registry hostnames with port numbers (e.g. `registry:5000/image`)
/// correctly by checking whether the part after the last colon is a pure
/// numeric port (1-5 digits).
///
/// # Examples
///
/// - `"my-image:latest"` -> `"my-image"`
/// - `"ghcr.io/owner/repo:v1.0.0"` -> `"ghcr.io/owner/repo"`
/// - `"registry:5000/image:tag"` -> `"registry:5000/image"`
/// - `"my-image"` -> `"my-image"`
/// - `""` or `None` -> `None`
pub fn extract_image_name(image: Option<&str>) -> Option<String> {
    let image = image?.trim();
    if image.is_empty() {
        return None;
    }

    let Some(last_colon) = image.rfind(':') else {
        return Some(image.to_owned());
    };

    let after_colon = &image[last_colon + 1..];
    let is_port = after_colon.len() <= 5 && after_colon.bytes().all(|b| b.is_ascii_digit());

    if is_port { Some(image.to_owned()) } else { Some(image[..last_colon].to_owned()) }
}

/// Extract the Docker image **tag** from an image reference.
///
/// If no tag is present (or the last colon is part of a port number), returns
/// `"latest"`.
///
/// # Examples
///
/// - `"my-image:latest"` -> `"latest"`
/// - `"my-image"` -> `"latest"`
/// - `"registry:5000/image:tag"` -> `"tag"`
/// - `"registry:5000/image"` -> `"latest"`
/// - `""` or `None` -> `None`
pub fn extract_image_tag(image: Option<&str>) -> Option<String> {
    let image = image?.trim();
    if image.is_empty() {
        return None;
    }

    let Some(last_colon) = image.rfind(':') else {
        return Some("latest".to_owned());
    };

    let after_colon = &image[last_colon + 1..];
    // If the colon is part of a port number (digits followed by `/`), it's not
    // a tag separator. E.g. "registry:5000/myimage" -> port "5000/" -> no tag.
    // This matches the Dokploy behaviour: /^\d{1,5}\//.test(afterColon).
    let is_port_with_path = after_colon.len() > 1
        && after_colon.as_bytes()[0].is_ascii_digit()
        && after_colon.chars().take_while(|c| c.is_ascii_digit()).count() <= 5
        && after_colon.contains('/');

    if is_port_with_path { Some("latest".to_owned()) } else { Some(after_colon.to_owned()) }
}

/// Extract the Docker image tag from a `registry_package` webhook payload.
///
/// This handles the GitHub Packages `registry_package` event format:
///
/// 1. If `container_metadata.tag.name` is present, non-empty, and differs from
///    the version (i.e. not a sha256 digest), use it.
/// 2. Otherwise, fall back to extracting the tag from `package_url`.
/// 3. Returns `None` for non-`registry_package` events or missing data.
pub fn extract_image_tag_from_request(
    github_event: Option<&str>,
    body: &serde_json::Value,
) -> Option<String> {
    // Only handle registry_package events
    if github_event != Some("registry_package") {
        return None;
    }

    let version = body.pointer("/registry_package/package_version")?;

    // Try container_metadata.tag.name first
    let tag_name = version
        .pointer("/container_metadata/tag/name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    let version_str = version.get("version").and_then(|v| v.as_str()).unwrap_or("");

    if !tag_name.is_empty() && tag_name != version_str && !tag_name.starts_with("sha256:") {
        return Some(tag_name.to_owned());
    }

    // Fallback: extract from package_url
    let package_url = version.get("package_url").and_then(|v| v.as_str())?;

    if package_url.ends_with(':') {
        return None;
    }

    // Extract everything after the last colon
    if let Some(pos) = package_url.rfind(':') {
        let tag = package_url[pos + 1..].trim();
        if tag.is_empty() {
            return None;
        }
        return Some(tag.to_owned());
    }

    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // =========================================================================
    // extract_commit_message
    // =========================================================================

    #[test]
    fn github_head_commit_message() {
        let body = serde_json::json!({ "head_commit": { "message": "fix: typo" } });
        assert_eq!(
            extract_commit_message(Some("push"), None, None, None, None, &body),
            "fix: typo"
        );
    }

    #[test]
    fn github_missing_head_commit_returns_default() {
        let body = serde_json::json!({});
        assert_eq!(
            extract_commit_message(Some("push"), None, None, None, None, &body),
            "NEW COMMIT"
        );
    }

    #[test]
    fn gitlab_first_commit_message() {
        let body = serde_json::json!({ "commits": [{ "message": "init" }] });
        assert_eq!(
            extract_commit_message(None, Some("Push Hook"), None, None, None, &body),
            "init"
        );
    }

    #[test]
    fn gitlab_missing_commits_returns_default() {
        let body = serde_json::json!({});
        assert_eq!(
            extract_commit_message(None, Some("push"), None, None, None, &body),
            "NEW COMMIT"
        );
    }

    #[test]
    fn bitbucket_push_message() {
        let body = serde_json::json!({
            "push": { "changes": [{ "new": { "target": { "message": "update" } } }] }
        });
        assert_eq!(
            extract_commit_message(None, None, Some("repo:push"), None, None, &body),
            "update"
        );
    }

    #[test]
    fn bitbucket_empty_changes_returns_default() {
        let body = serde_json::json!({ "push": { "changes": [] } });
        assert_eq!(
            extract_commit_message(None, None, Some("repo:push"), None, None, &body),
            "NEW COMMIT"
        );
    }

    #[test]
    fn gitea_first_commit_message() {
        let body = serde_json::json!({ "commits": [{ "message": "feat" }] });
        assert_eq!(extract_commit_message(None, None, None, Some("push"), None, &body), "feat");
    }

    #[test]
    fn soft_serve_first_commit_message() {
        let body = serde_json::json!({ "commits": [{ "message": "start" }] });
        assert_eq!(extract_commit_message(None, None, None, None, Some("push"), &body), "start");
    }

    #[test]
    fn registry_package_with_package_url() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "package_url": "ghcr.io/owner/repo:latest"
                }
            }
        });
        assert_eq!(
            extract_commit_message(Some("registry_package"), None, None, None, None, &body),
            "Docker GHCR image pushed: ghcr.io/owner/repo:latest"
        );
    }

    #[test]
    fn registry_package_without_package_url() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc"
                }
            }
        });
        assert_eq!(
            extract_commit_message(Some("registry_package"), None, None, None, None, &body),
            "Docker GHCR image pushed"
        );
    }

    #[test]
    fn registry_package_missing_package_version_falls_through() {
        let body = serde_json::json!({ "registry_package": {} });
        // No package_version -> no package_url -> "Docker GHCR image pushed"
        assert_eq!(
            extract_commit_message(Some("registry_package"), None, None, None, None, &body),
            "Docker GHCR image pushed"
        );
    }

    #[test]
    fn no_matching_provider_returns_new_commit() {
        let body = serde_json::json!({});
        assert_eq!(extract_commit_message(None, None, None, None, None, &body), "NEW COMMIT");
    }

    // =========================================================================
    // should_skip_ci
    // =========================================================================

    #[test]
    fn skip_ci_keywords_detected() {
        let keywords = ["[skip ci]", "[ci skip]", "[no ci]", "[skip actions]", "[actions skip]"];
        for kw in keywords {
            let message = format!("feat: add something {kw}");
            assert!(should_skip_ci(&message), "expected keyword {kw} to trigger skip");
        }
    }

    #[test]
    fn normal_message_does_not_skip() {
        let message = "feat: add new feature";
        assert!(!should_skip_ci(message));
    }

    #[test]
    fn case_sensitive_keyword_detection() {
        // Lowercase variants should NOT match (GitHub keywords are case-sensitive)
        assert!(!should_skip_ci("feat: add [Skip CI] feature"));
        assert!(!should_skip_ci("feat: add [SKIP CI] feature"));
        assert!(!should_skip_ci("feat: add [CI SKIP] feature"));
    }

    #[test]
    fn empty_message_does_not_skip() {
        assert!(!should_skip_ci(""));
    }

    #[test]
    fn keyword_at_start_of_message() {
        assert!(should_skip_ci("[skip ci] initial commit"));
    }

    #[test]
    fn keyword_on_its_own() {
        assert!(should_skip_ci("[no ci]"));
    }

    // =========================================================================
    // extract_image_name
    // =========================================================================

    #[test]
    fn image_name_with_tag() {
        assert_eq!(extract_image_name(Some("my-image:latest")), Some("my-image".to_owned()));
        assert_eq!(extract_image_name(Some("my-image:1.0.0")), Some("my-image".to_owned()));
        assert_eq!(
            extract_image_name(Some("ghcr.io/owner/repo:latest")),
            Some("ghcr.io/owner/repo".to_owned())
        );
    }

    #[test]
    fn image_name_without_tag() {
        assert_eq!(extract_image_name(Some("my-image")), Some("my-image".to_owned()));
        assert_eq!(
            extract_image_name(Some("ghcr.io/owner/repo")),
            Some("ghcr.io/owner/repo".to_owned())
        );
    }

    #[test]
    fn image_name_with_port() {
        assert_eq!(
            extract_image_name(Some("registry:5000/image:tag")),
            Some("registry:5000/image".to_owned())
        );
        assert_eq!(
            extract_image_name(Some("localhost:5000/my-app:latest")),
            Some("localhost:5000/my-app".to_owned())
        );
    }

    #[test]
    fn image_name_complex_paths() {
        assert_eq!(
            extract_image_name(Some("myregistryhost:5000/fedora/httpd:version1.0")),
            Some("myregistryhost:5000/fedora/httpd".to_owned())
        );
        assert_eq!(
            extract_image_name(Some("registry.example.com:8080/ns/app:v1.2.3")),
            Some("registry.example.com:8080/ns/app".to_owned())
        );
    }

    #[test]
    fn image_name_null_and_empty() {
        assert_eq!(extract_image_name(None), None);
        assert_eq!(extract_image_name(Some("")), None);
    }

    #[test]
    fn image_name_multiple_colons() {
        assert_eq!(extract_image_name(Some("image:tag:extra")), Some("image:tag".to_owned()));
        // registry:5000 is a port, so "invalid" is treated as a tag
        // Wait: "registry:5000:invalid" -> last colon at position for ":invalid",
        // after colon = "invalid" which is NOT a port number -> split there
        // But "registry:5000:invalid" is unusual. The rfind finds ":invalid",
        // "invalid" is not all digits, so it's treated as a tag -> returns "registry:5000"
        assert_eq!(
            extract_image_name(Some("registry:5000:invalid")),
            Some("registry:5000".to_owned())
        );
    }

    // =========================================================================
    // extract_image_tag
    // =========================================================================

    #[test]
    fn image_tag_with_tag() {
        assert_eq!(extract_image_tag(Some("my-image:latest")), Some("latest".to_owned()));
        assert_eq!(extract_image_tag(Some("my-image:1.0.0")), Some("1.0.0".to_owned()));
        assert_eq!(extract_image_tag(Some("ghcr.io/owner/repo:v1.2.3")), Some("v1.2.3".to_owned()));
    }

    #[test]
    fn image_tag_without_tag_returns_latest() {
        assert_eq!(extract_image_tag(Some("my-image")), Some("latest".to_owned()));
        assert_eq!(extract_image_tag(Some("ghcr.io/owner/repo")), Some("latest".to_owned()));
    }

    #[test]
    fn image_tag_complex_paths() {
        assert_eq!(
            extract_image_tag(Some("myregistryhost:5000/fedora/httpd:version1.0")),
            Some("version1.0".to_owned())
        );
        assert_eq!(
            extract_image_tag(Some("registry.example.com:8080/ns/app:v1.2.3")),
            Some("v1.2.3".to_owned())
        );
    }

    #[test]
    fn image_tag_null_and_empty() {
        assert_eq!(extract_image_tag(None), None);
        assert_eq!(extract_image_tag(Some("")), None);
    }

    #[test]
    fn image_tag_multiple_colons() {
        assert_eq!(extract_image_tag(Some("image:tag:extra")), Some("extra".to_owned()));
        assert_eq!(extract_image_tag(Some("registry:5000/image:tag")), Some("tag".to_owned()));
    }

    #[test]
    fn image_tag_numeric() {
        assert_eq!(extract_image_tag(Some("my-image:123")), Some("123".to_owned()));
        assert_eq!(extract_image_tag(Some("my-image:1")), Some("1".to_owned()));
    }

    #[test]
    fn image_tag_registry_port_no_tag_returns_latest() {
        assert_eq!(
            extract_image_tag(Some("registry.example.com:5000/myimage")),
            Some("latest".to_owned())
        );
        assert_eq!(
            extract_image_tag(Some("registry:5000/fedora/httpd")),
            Some("latest".to_owned())
        );
        assert_eq!(extract_image_tag(Some("localhost:5000/myapp")), Some("latest".to_owned()));
        assert_eq!(
            extract_image_tag(Some("my-registry.io:443/org/app")),
            Some("latest".to_owned())
        );
    }

    #[test]
    fn image_tag_registry_port_with_tag() {
        assert_eq!(extract_image_tag(Some("registry:5000/image:tag")), Some("tag".to_owned()));
        assert_eq!(
            extract_image_tag(Some("registry.example.com:5000/myimage:v2.0")),
            Some("v2.0".to_owned())
        );
        assert_eq!(
            extract_image_tag(Some("localhost:5000/app:sha-abc123")),
            Some("sha-abc123".to_owned())
        );
    }

    // =========================================================================
    // extract_image_tag_from_request
    // =========================================================================

    #[test]
    fn tag_from_container_metadata() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc123...",
                    "container_metadata": {
                        "tag": { "name": "v1.0.0", "digest": "sha256:abc123..." }
                    },
                    "package_url": "ghcr.io/owner/repo:v1.0.0"
                }
            }
        });
        assert_eq!(
            extract_image_tag_from_request(Some("registry_package"), &body),
            Some("v1.0.0".to_owned())
        );
    }

    #[test]
    fn tag_from_package_url_when_metadata_tag_is_digest() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc123...",
                    "container_metadata": {
                        "tag": { "name": "sha256:abc123...", "digest": "sha256:abc123..." }
                    },
                    "package_url": "ghcr.io/owner/repo:latest"
                }
            }
        });
        assert_eq!(
            extract_image_tag_from_request(Some("registry_package"), &body),
            Some("latest".to_owned())
        );
    }

    #[test]
    fn tag_from_package_url_when_metadata_missing() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc123...",
                    "package_url": "ghcr.io/owner/repo:1.2.3"
                }
            }
        });
        assert_eq!(
            extract_image_tag_from_request(Some("registry_package"), &body),
            Some("1.2.3".to_owned())
        );
    }

    #[test]
    fn tag_different_formats_in_package_url() {
        let cases = [
            ("ghcr.io/owner/repo:latest", "latest"),
            ("ghcr.io/owner/repo:v1.0.0", "v1.0.0"),
            ("ghcr.io/owner/repo:1.2.3", "1.2.3"),
            ("ghcr.io/owner/repo:dev", "dev"),
        ];
        for (url, expected) in cases {
            let body = serde_json::json!({
                "registry_package": {
                    "package_version": {
                        "version": "sha256:abc123...",
                        "package_url": url
                    }
                }
            });
            assert_eq!(
                extract_image_tag_from_request(Some("registry_package"), &body),
                Some(expected.to_owned()),
                "failed for {url}"
            );
        }
    }

    #[test]
    fn tag_non_registry_event_returns_none() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": { "package_url": "ghcr.io/owner/repo:latest" }
            }
        });
        assert_eq!(extract_image_tag_from_request(Some("push"), &body), None);
    }

    #[test]
    fn tag_missing_package_version_returns_none() {
        let body = serde_json::json!({ "registry_package": {} });
        assert_eq!(extract_image_tag_from_request(Some("registry_package"), &body), None);
    }

    #[test]
    fn tag_package_url_without_tag_returns_none() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc123...",
                    "package_url": "ghcr.io/owner/repo"
                }
            }
        });
        assert_eq!(extract_image_tag_from_request(Some("registry_package"), &body), None);
    }

    #[test]
    fn tag_package_url_ends_with_colon_returns_none() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc123...",
                    "package_url": "ghcr.io/owner/repo:",
                    "container_metadata": {
                        "tag": { "name": "", "digest": "sha256:abc123..." }
                    }
                }
            }
        });
        assert_eq!(extract_image_tag_from_request(Some("registry_package"), &body), None);
    }

    #[test]
    fn tag_empty_name_returns_none_from_url() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc123...",
                    "container_metadata": {
                        "tag": { "name": "", "digest": "sha256:abc123..." }
                    },
                    "package_url": "ghcr.io/owner/repo:"
                }
            }
        });
        assert_eq!(extract_image_tag_from_request(Some("registry_package"), &body), None);
    }

    #[test]
    fn tag_metadata_same_as_version_falls_through_to_url() {
        let body = serde_json::json!({
            "registry_package": {
                "package_version": {
                    "version": "sha256:abc123...",
                    "container_metadata": {
                        "tag": { "name": "sha256:abc123...", "digest": "sha256:abc123..." }
                    },
                    "package_url": "ghcr.io/owner/repo:latest"
                }
            }
        });
        assert_eq!(
            extract_image_tag_from_request(Some("registry_package"), &body),
            Some("latest".to_owned())
        );
    }
}
