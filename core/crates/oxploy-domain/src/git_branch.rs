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
    // The character class alone would still pass `-upload-pack=...`-shaped
    // and `../` names, which a git command line could read as an option or
    // a path outside the refs: a leading dash or dot, a `..` component, an
    // empty component, or a trailing slash or dot is refused as well
    // (P18.S01).
    !name.is_empty()
        && VALID_BRANCH_RE.is_match(name)
        && !name.starts_with('-')
        && !name.starts_with('.')
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.split('/').any(|component| {
            component.is_empty()
                || std::path::Path::new(component)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lock"))
        })
}

/// Validate a git branch name, returning an error with context on failure.
#[instrument(skip_all)]
pub fn validate_branch_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("branch name must not be empty".into());
    }
    if !is_valid_branch_name(name) {
        return Err(format!(
            "branch name {name:?} contains invalid characters or an unsafe shape; \
             only alphanumeric, '.', '_', '-', '/' are allowed, with no leading \
             '-' or '.', no '..' component and no trailing '/' or '.'"
        ));
    }
    Ok(())
}

/// Shortest abbreviated commit SHA Git accepts.
const MIN_COMMIT_SHA_LEN: usize = 4;

/// Longest commit SHA: the 64 hex digits of a SHA-256 repository.
const MAX_COMMIT_SHA_LEN: usize = 64;

/// Validate a commit SHA a deploy is pinned to (SRC-010), returning it in
/// lower case.
///
/// Accepts an abbreviated or a full SHA: 4 to 64 hex digits. Nothing else is
/// allowed, so the value can never be read as a revision expression, an
/// option or a ref (P05.S05).
#[instrument(skip_all)]
pub fn validate_commit_sha(sha: &str) -> Result<String, String> {
    let sha = sha.trim();
    if !(MIN_COMMIT_SHA_LEN..=MAX_COMMIT_SHA_LEN).contains(&sha.len()) {
        return Err(format!(
            "commit SHA must be {MIN_COMMIT_SHA_LEN} to {MAX_COMMIT_SHA_LEN} hex digits"
        ));
    }
    if !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("commit SHA must contain only hex digits".into());
    }
    Ok(sha.to_ascii_lowercase())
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
    fn security_branch_names_cannot_be_options_or_traversals() {
        // Passed to a git command line as an argument by callers, so a
        // leading dash would be read as an option and `..` as a ref path
        // outside refs/heads.
        assert!(!is_valid_branch_name("--upload-pack=touch"));
        assert!(!is_valid_branch_name("-x"));
        assert!(!is_valid_branch_name("../escape"));
        assert!(!is_valid_branch_name("a/../b"));
        assert!(!is_valid_branch_name("a//b"));
        assert!(!is_valid_branch_name("/absolute"));
        assert!(!is_valid_branch_name(".hidden"));
        assert!(!is_valid_branch_name("trailing/"));
        assert!(!is_valid_branch_name("trailing."));
        assert!(!is_valid_branch_name("release.lock"));
        assert!(validate_branch_name("--upload-pack=touch").is_err());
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
