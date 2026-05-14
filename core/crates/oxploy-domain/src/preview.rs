//! Maps to: dokploy/packages/server/src/services/preview-deployment.ts
//!
//! Preview deployment lifecycle types and logic.
//!
//! Preview deployments are ephemeral environments created from pull requests.
//! Each PR gets an isolated subdomain, and previews are automatically cleaned
//! up when the corresponding branch is closed or the PR is merged.

#![deny(unsafe_code)]
#![warn(missing_docs)]

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// PreviewDeploymentConfig
// ---------------------------------------------------------------------------

/// Configuration for creating a preview deployment.
///
/// Captures all the context needed to spin up an ephemeral environment
/// from a pull request, including the parent application, the PR metadata,
/// and the generated subdomain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewDeploymentConfig {
    /// The parent application ID this preview is derived from.
    pub base_application_id: String,
    /// The ephemeral environment ID for this preview.
    pub environment_id: String,
    /// The pull request number (e.g., `42`).
    pub pull_request_number: u64,
    /// The branch name being previewed (e.g., `feature/add-auth`).
    pub branch: String,
    /// The full commit SHA being deployed.
    pub commit_sha: String,
    /// Auto-generated subdomain for the preview (e.g., `pr-42-myapplic`).
    pub subdomain: String,
    /// Whether to automatically destroy this preview when the PR is closed.
    ///
    /// Defaults to `true`.
    #[serde(default = "default_auto_destroy")]
    pub auto_destroy: bool,
}

fn default_auto_destroy() -> bool {
    true
}

impl PreviewDeploymentConfig {
    /// Create a new preview deployment configuration.
    ///
    /// The subdomain is auto-generated from the app name and PR number.
    pub fn new(
        base_application_id: String,
        environment_id: String,
        pull_request_number: u64,
        branch: String,
        commit_sha: String,
        app_name: &str,
    ) -> Self {
        let subdomain = generate_preview_subdomain(app_name, pull_request_number);
        Self {
            base_application_id,
            environment_id,
            pull_request_number,
            branch,
            commit_sha,
            subdomain,
            auto_destroy: true,
        }
    }

    /// Create a preview deployment configuration with an explicit auto-destroy setting.
    pub fn with_auto_destroy(
        base_application_id: String,
        environment_id: String,
        pull_request_number: u64,
        branch: String,
        commit_sha: String,
        app_name: &str,
        auto_destroy: bool,
    ) -> Self {
        let subdomain = generate_preview_subdomain(app_name, pull_request_number);
        Self {
            base_application_id,
            environment_id,
            pull_request_number,
            branch,
            commit_sha,
            subdomain,
            auto_destroy,
        }
    }
}

// ---------------------------------------------------------------------------
// PreviewLifecycle
// ---------------------------------------------------------------------------

/// Lifecycle states for a preview deployment.
///
/// Follows the state machine:
///
/// ```text
/// Created -> Deploying -> Running -> Destroying -> Destroyed
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewLifecycle {
    /// The preview deployment record has been created but not yet deployed.
    Created,
    /// The preview deployment is currently being built and deployed.
    Deploying,
    /// The preview deployment is running and accessible.
    Running,
    /// The preview deployment is being torn down.
    Destroying,
    /// The preview deployment has been fully removed.
    Destroyed,
}

impl PreviewLifecycle {
    /// Returns `true` if this lifecycle state is terminal (no further transitions).
    pub fn is_terminal(self) -> bool {
        matches!(self, PreviewLifecycle::Destroyed)
    }

    /// Returns `true` if the preview is currently active (deploying or running).
    pub fn is_active(self) -> bool {
        matches!(self, PreviewLifecycle::Created | PreviewLifecycle::Deploying | PreviewLifecycle::Running)
    }

    /// Returns the string label for display purposes.
    pub fn as_str(self) -> &'static str {
        match self {
            PreviewLifecycle::Created => "created",
            PreviewLifecycle::Deploying => "deploying",
            PreviewLifecycle::Running => "running",
            PreviewLifecycle::Destroying => "destroying",
            PreviewLifecycle::Destroyed => "destroyed",
        }
    }
}

impl std::fmt::Display for PreviewLifecycle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Subdomain generation
// ---------------------------------------------------------------------------

/// Generate a preview subdomain from an app name and PR number.
///
/// Format: `pr-{pr_number}-{first_8_chars_of_app_name_lowercased}`
///
/// The app name suffix is taken as the first 8 characters of the
/// lowercased app name, with only alphanumeric and hyphen characters
/// preserved. Underscores are converted to hyphens, and all other
/// characters are stripped.
///
/// # Examples
///
/// ```
/// use oxploy_domain::preview::generate_preview_subdomain;
///
/// assert_eq!(
///     generate_preview_subdomain("my-web-app", 42),
///     "pr-42-my-web-a"
/// );
/// assert_eq!(
///     generate_preview_subdomain("short", 1),
///     "pr-1-short"
/// );
/// ```
pub fn generate_preview_subdomain(app_name: &str, pr_number: u64) -> String {
    // Sanitize the app name: lowercase, replace underscores with hyphens,
    // strip non-alphanumeric/non-hyphen characters, take first 8 chars.
    let sanitized: String = app_name
        .chars()
        .map(|c| {
            if c == '_' {
                '-'
            } else if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '\0' // sentinel for characters to strip
            }
        })
        .filter(|&c| c != '\0')
        .collect();

    // Collapse consecutive hyphens into one
    let collapsed = collapse_hyphens(&sanitized);

    // Take at most 8 characters, then strip any trailing hyphen introduced by truncation
    let mut suffix: String = collapsed.chars().take(8).collect();
    while suffix.ends_with('-') {
        suffix.pop();
    }

    format!("pr-{pr_number}-{suffix}")
}

/// Collapse consecutive hyphens into a single hyphen and strip leading/trailing hyphens.
fn collapse_hyphens(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut prev_was_hyphen = false;
    for c in s.chars() {
        if c == '-' {
            if !prev_was_hyphen {
                result.push(c);
            }
            prev_was_hyphen = true;
        } else {
            result.push(c);
            prev_was_hyphen = false;
        }
    }
    // Strip trailing hyphen
    if result.ends_with('-') {
        result.pop();
    }
    // Strip leading hyphen
    let trimmed = result.trim_start_matches('-').to_string();
    // If all chars were hyphens/special, fall back to "app"
    if trimmed.is_empty() {
        "app".to_string()
    } else {
        trimmed
    }
}

// ---------------------------------------------------------------------------
// Branch cleanup logic
// ---------------------------------------------------------------------------

/// Determine whether a preview deployment should be destroyed.
///
/// Returns `true` if the branch name is in the list of closed branches.
/// This is used by the cleanup job to garbage-collect previews for merged
/// or closed pull requests.
///
/// # Examples
///
/// ```
/// use oxploy_domain::preview::should_destroy_preview;
///
/// let closed = vec!["feature/old-thing", "bugfix/stale"];
///
/// assert!(should_destroy_preview("feature/old-thing", &closed));
/// assert!(should_destroy_preview("bugfix/stale", &closed));
/// assert!(!should_destroy_preview("main", &closed));
/// assert!(!should_destroy_preview("feature/new", &closed));
/// assert!(!should_destroy_preview("feature/new", &[]));
/// ```
pub fn should_destroy_preview(branch: &str, closed_branches: &[&str]) -> bool {
    closed_branches.iter().any(|closed| *closed == branch)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    // ----- PreviewDeploymentConfig -----

    #[test]
    fn config_new_generates_subdomain() {
        let config = PreviewDeploymentConfig::new(
            "app-123".into(),
            "env-456".into(),
            42,
            "feature/auth".into(),
            "abc123def456".into(),
            "my-web-app",
        );
        assert_eq!(config.subdomain, "pr-42-my-web-a");
        assert!(config.auto_destroy);
        assert_eq!(config.pull_request_number, 42);
        assert_eq!(config.branch, "feature/auth");
        assert_eq!(config.commit_sha, "abc123def456");
        assert_eq!(config.base_application_id, "app-123");
        assert_eq!(config.environment_id, "env-456");
    }

    #[test]
    fn config_with_auto_destroy_false() {
        let config = PreviewDeploymentConfig::with_auto_destroy(
            "app-123".into(),
            "env-456".into(),
            7,
            "fix/bug".into(),
            "sha".into(),
            "testapp",
            false,
        );
        assert!(!config.auto_destroy);
    }

    #[test]
    fn config_with_auto_destroy_true() {
        let config = PreviewDeploymentConfig::with_auto_destroy(
            "app-123".into(),
            "env-456".into(),
            7,
            "fix/bug".into(),
            "sha".into(),
            "testapp",
            true,
        );
        assert!(config.auto_destroy);
    }

    #[test]
    fn config_serde_roundtrip() {
        let config = PreviewDeploymentConfig::new(
            "app-123".into(),
            "env-456".into(),
            42,
            "feature/auth".into(),
            "abc123".into(),
            "myapp",
        );
        let json = serde_json::to_string(&config).unwrap();
        let deserialized: PreviewDeploymentConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.subdomain, config.subdomain);
        assert_eq!(deserialized.auto_destroy, config.auto_destroy);
    }

    #[test]
    fn config_serde_default_auto_destroy() {
        let json = r#"{
            "base_application_id": "a",
            "environment_id": "b",
            "pull_request_number": 1,
            "branch": "main",
            "commit_sha": "sha",
            "subdomain": "pr-1-app"
        }"#;
        let config: PreviewDeploymentConfig = serde_json::from_str(json).unwrap();
        assert!(config.auto_destroy);
    }

    // ----- PreviewLifecycle -----

    #[test]
    fn lifecycle_is_terminal() {
        assert!(!PreviewLifecycle::Created.is_terminal());
        assert!(!PreviewLifecycle::Deploying.is_terminal());
        assert!(!PreviewLifecycle::Running.is_terminal());
        assert!(!PreviewLifecycle::Destroying.is_terminal());
        assert!(PreviewLifecycle::Destroyed.is_terminal());
    }

    #[test]
    fn lifecycle_is_active() {
        assert!(PreviewLifecycle::Created.is_active());
        assert!(PreviewLifecycle::Deploying.is_active());
        assert!(PreviewLifecycle::Running.is_active());
        assert!(!PreviewLifecycle::Destroying.is_active());
        assert!(!PreviewLifecycle::Destroyed.is_active());
    }

    #[test]
    fn lifecycle_as_str() {
        assert_eq!(PreviewLifecycle::Created.as_str(), "created");
        assert_eq!(PreviewLifecycle::Deploying.as_str(), "deploying");
        assert_eq!(PreviewLifecycle::Running.as_str(), "running");
        assert_eq!(PreviewLifecycle::Destroying.as_str(), "destroying");
        assert_eq!(PreviewLifecycle::Destroyed.as_str(), "destroyed");
    }

    #[test]
    fn lifecycle_display() {
        assert_eq!(format!("{}", PreviewLifecycle::Running), "running");
        assert_eq!(format!("{}", PreviewLifecycle::Destroyed), "destroyed");
    }

    #[test]
    fn lifecycle_serde_roundtrip() {
        for state in [
            PreviewLifecycle::Created,
            PreviewLifecycle::Deploying,
            PreviewLifecycle::Running,
            PreviewLifecycle::Destroying,
            PreviewLifecycle::Destroyed,
        ] {
            let json = serde_json::to_string(&state).unwrap();
            let deserialized: PreviewLifecycle = serde_json::from_str(&json).unwrap();
            assert_eq!(state, deserialized);
        }
    }

    #[test]
    fn lifecycle_serde_snake_case() {
        let json = serde_json::to_string(&PreviewLifecycle::Running).unwrap();
        assert_eq!(json, "\"running\"");
    }

    #[test]
    fn lifecycle_equality_and_hash() {
        let a = PreviewLifecycle::Created;
        let b = PreviewLifecycle::Created;
        let c = PreviewLifecycle::Destroyed;
        assert_eq!(a, b);
        assert_ne!(a, c);
        // Hash consistency (same value must produce same hash)
        use std::collections::HashSet;
        let set: HashSet<PreviewLifecycle> = [a, b, c].into_iter().collect();
        assert_eq!(set.len(), 2); // Created and Destroyed
    }

    // ----- generate_preview_subdomain -----

    #[test]
    fn subdomain_basic() {
        assert_eq!(generate_preview_subdomain("my-web-app", 42), "pr-42-my-web-a");
    }

    #[test]
    fn subdomain_short_name() {
        assert_eq!(generate_preview_subdomain("short", 1), "pr-1-short");
    }

    #[test]
    fn subdomain_truncates_to_8_chars() {
        assert_eq!(
            generate_preview_subdomain("very-long-application-name", 10),
            "pr-10-very-lon"
        );
    }

    #[test]
    fn subdomain_lowercases() {
        assert_eq!(generate_preview_subdomain("MyApp", 5), "pr-5-myapp");
    }

    #[test]
    fn subdomain_underscores_to_hyphens() {
        assert_eq!(generate_preview_subdomain("my_app_name", 3), "pr-3-my-app-n");
    }

    #[test]
    fn subdomain_strips_special_chars() {
        assert_eq!(
            generate_preview_subdomain("my@app!name", 7),
            "pr-7-myappnam"
        );
    }

    #[test]
    fn subdomain_collapse_consecutive_hyphens() {
        assert_eq!(
            generate_preview_subdomain("my--app", 2),
            "pr-2-my-app"
        );
    }

    #[test]
    fn subdomain_no_leading_hyphen() {
        assert_eq!(
            generate_preview_subdomain("---leading", 4),
            "pr-4-leading"
        );
    }

    #[test]
    fn subdomain_no_trailing_hyphen_after_truncation() {
        assert_eq!(
            generate_preview_subdomain("a-b-c-d-e", 1),
            "pr-1-a-b-c-d"
        );
    }

    #[test]
    fn subdomain_fallback_for_all_special() {
        // If app name has no valid chars, fall back to "app"
        assert_eq!(generate_preview_subdomain("!!!", 9), "pr-9-app");
    }

    #[test]
    fn subdomain_empty_app_name_fallback() {
        assert_eq!(generate_preview_subdomain("", 1), "pr-1-app");
    }

    #[test]
    fn subdomain_pr_zero() {
        assert_eq!(generate_preview_subdomain("test", 0), "pr-0-test");
    }

    #[test]
    fn subdomain_large_pr_number() {
        assert_eq!(
            generate_preview_subdomain("app", 99999),
            "pr-99999-app"
        );
    }

    #[test]
    fn subdomain_with_numbers() {
        assert_eq!(generate_preview_subdomain("app-v2-3", 15), "pr-15-app-v2-3");
    }

    #[test]
    fn subdomain_exact_8_chars() {
        assert_eq!(
            generate_preview_subdomain("abcdefgh", 1),
            "pr-1-abcdefgh"
        );
    }

    #[test]
    fn subdomain_spaces_stripped() {
        assert_eq!(generate_preview_subdomain("my app", 5), "pr-5-myapp");
    }

    // ----- should_destroy_preview -----

    #[test]
    fn destroy_matching_branch() {
        let closed = vec!["feature/old", "bugfix/stale"];
        assert!(should_destroy_preview("feature/old", &closed));
        assert!(should_destroy_preview("bugfix/stale", &closed));
    }

    #[test]
    fn destroy_non_matching_branch() {
        let closed = vec!["feature/old"];
        assert!(!should_destroy_preview("main", &closed));
        assert!(!should_destroy_preview("feature/new", &closed));
    }

    #[test]
    fn destroy_empty_closed_list() {
        assert!(!should_destroy_preview("any-branch", &[]));
    }

    #[test]
    fn destroy_empty_branch_not_in_list() {
        let closed = vec!["main"];
        assert!(!should_destroy_preview("", &closed));
    }

    #[test]
    fn destroy_empty_branch_in_list() {
        let closed = vec![""];
        assert!(should_destroy_preview("", &closed));
    }

    #[test]
    fn destroy_large_closed_list() {
        let branches: Vec<String> = (0..1000).map(|i| format!("branch-{i}")).collect();
        let closed: Vec<&str> = branches.iter().map(|s| s.as_str()).collect();
        assert!(should_destroy_preview("branch-500", &closed));
        assert!(!should_destroy_preview("branch-1000", &closed));
    }

    #[test]
    fn destroy_case_sensitive() {
        let closed = vec!["Feature/Branch"];
        assert!(should_destroy_preview("Feature/Branch", &closed));
        assert!(!should_destroy_preview("feature/branch", &closed));
    }

    #[test]
    fn destroy_slashes_in_branch_names() {
        let closed = vec!["feature/some/deep/nested/branch"];
        assert!(should_destroy_preview("feature/some/deep/nested/branch", &closed));
        assert!(!should_destroy_preview("feature/some/deep/nested", &closed));
    }
}
