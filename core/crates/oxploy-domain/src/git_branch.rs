//! Maps to: dokploy/packages/server/src/utils/git-branch-validation.ts
//!
//! Git branch name validation.

use regex::Regex;
use std::sync::LazyLock;
use tracing::instrument;

/// Valid git branch names per git-check-ref-format rules.
///
/// Rejects shell metacharacters that would enable command injection.
/// Allows: alphanumeric, dots, underscores, hyphens, forward slashes.
#[allow(clippy::expect_used)]
static VALID_BRANCH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-zA-Z0-9._\-/]+$").expect("regex literal is known-valid"));

/// Validate a git branch name.
///
/// Returns `true` if the branch name contains only safe characters
/// (alphanumeric, `.`, `_`, `-`, `/`) and is non-empty.
///
/// This prevents command injection via branch names passed to git
/// operations.
#[must_use]
#[instrument(skip_all)]
pub fn is_valid_branch_name(name: &str) -> bool {
    !name.is_empty() && VALID_BRANCH_RE.is_match(name)
}

/// Validate a git branch name, returning an error with context on failure.
#[instrument(skip_all)]
pub fn validate_branch_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("branch name must not be empty".into());
    }
    if !VALID_BRANCH_RE.is_match(name) {
        return Err(format!(
            "branch name {name:?} contains invalid characters; \
             only alphanumeric, '.', '_', '-', '/' are allowed"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_branch_names() {
        assert!(is_valid_branch_name("main"));
        assert!(is_valid_branch_name("feature/my-feature"));
        assert!(is_valid_branch_name("release-1.0"));
        assert!(is_valid_branch_name("bugfix_123"));
        assert!(is_valid_branch_name("v2.0.1"));
        assert!(is_valid_branch_name("a/b/c/d"));
    }

    #[test]
    fn test_invalid_branch_names() {
        assert!(!is_valid_branch_name(""));
        assert!(!is_valid_branch_name("branch; rm -rf /"));
        assert!(!is_valid_branch_name("$(evil)"));
        assert!(!is_valid_branch_name("branch`code`"));
        assert!(!is_valid_branch_name("branch name"));
        assert!(!is_valid_branch_name("branch\tname"));
    }

    #[test]
    fn test_validate_ok() {
        assert!(validate_branch_name("main").is_ok());
        assert!(validate_branch_name("feature/x").is_ok());
    }

    #[test]
    fn test_validate_err() {
        assert!(validate_branch_name("").is_err());
        assert!(validate_branch_name("a;b").is_err());
        assert!(validate_branch_name("a b").is_err());
    }
}
