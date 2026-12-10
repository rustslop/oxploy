//! Maps to: dokploy/packages/server/src/utils/watch-paths/should-deploy.ts
//!
//! File-pattern-based redeploy logic. When specific files change in a git push,
//! this module determines whether a redeploy should be triggered based on
//! configured watch paths (glob patterns).
//!
//! If no watch paths are configured, deployment always proceeds. If watch paths
//! are configured, at least one changed file must match a pattern to trigger
//! a redeploy.

#![deny(unsafe_code)]
#![warn(missing_docs)]

use tracing::instrument;

/// Check if any changed files match the watch paths patterns.
///
/// If `watch_paths` is empty, always returns `true` (deploy unconditionally).
/// Otherwise, returns `true` only if at least one file in `changed_files`
/// matches at least one glob pattern in `watch_paths`.
///
/// # Arguments
///
/// * `watch_paths` - Glob patterns to match against (e.g., `"src/**"`, `"*.rs"`, `"config/*.toml"`)
/// * `changed_files` - List of files that changed in the git push
///
/// # Examples
///
/// ```
/// use oxploy_domain::watch_paths::should_deploy;
///
/// // No watch paths configured — always deploy
/// assert!(should_deploy(&[], &["src/main.rs".to_string()]));
///
/// // Watch path matches a changed file
/// assert!(should_deploy(
///     &["src/**".to_string()],
///     &["src/main.rs".to_string(), "docs/README.md".to_string()],
/// ));
///
/// // Watch path does not match any changed file
/// assert!(!should_deploy(
///     &["src/**".to_string()],
///     &["docs/README.md".to_string()],
/// ));
/// ```
#[must_use]
#[instrument(skip_all)]
pub fn should_deploy(watch_paths: &[String], changed_files: &[String]) -> bool {
    if watch_paths.is_empty() {
        return true;
    }
    changed_files.iter().any(|file| watch_paths.iter().any(|pattern| glob_match(pattern, file)))
}

/// Parse the raw `watchPaths` jsonb column value into glob patterns.
///
/// Accepts a JSON array of strings (`["src/**", "lib/**"]`). Any other shape
/// (null, object, array of non-strings) parses to an empty list, which means
/// "deploy unconditionally" — matching upstream's default behavior.
///
/// Shared helper for webhook handlers and deploy-by-token (apps-builds task 3).
#[must_use]
#[instrument(skip_all)]
pub fn parse_watch_paths(raw: &Option<serde_json::Value>) -> Vec<String> {
    let Some(serde_json::Value::Array(items)) = raw else {
        return Vec::new();
    };
    items.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()
}

/// Watch-path decision from the raw `watchPaths` jsonb column value.
///
/// Convenience wrapper combining [`parse_watch_paths`] and [`should_deploy`].
/// Webhook handlers (all 4 git providers) and the public deploy-by-token
/// endpoint use this to skip deploys whose changed files do not match.
#[must_use]
#[instrument(skip_all)]
pub fn should_deploy_json(
    raw_watch_paths: &Option<serde_json::Value>,
    changed_files: &[String],
) -> bool {
    should_deploy(&parse_watch_paths(raw_watch_paths), changed_files)
}

/// Match a single glob pattern against a file path.
///
/// Supports:
/// - `**` — matches any number of path segments (including zero)
/// - `*` — matches any characters within a single path segment
/// - `?` — matches any single character within a path segment
/// - Literal characters match themselves
///
/// This is a minimal glob implementation that covers the common patterns
/// used in watch paths configuration. No external crate is needed.
fn glob_match(pattern: &str, path: &str) -> bool {
    // Fast path: exact match
    if pattern == path {
        return true;
    }

    // Fast path: match entire pattern if no glob metacharacters
    if !pattern.contains('*') && !pattern.contains('?') {
        return pattern == path;
    }

    // Normalize both to use forward slashes
    let pattern = pattern.replace('\\', "/");
    let path = path.replace('\\', "/");

    let p: Vec<char> = pattern.chars().collect();
    let f: Vec<char> = path.chars().collect();

    let (matched, _) = dp_match(&p, &f, 0, 0, &mut None);
    matched
}

#[allow(clippy::used_underscore_binding)]
/// Dynamic programming glob matcher.
///
/// Returns `(matched, star_segment)` where `star_segment` is `Some(idx)` if the
/// match consumed a `**` that spanned to the end of the pattern (used for
/// optimization).
fn dp_match(
    pattern: &[char],
    path: &[char],
    pi: usize,
    fi: usize,
    _cache: &mut Option<()>,
) -> (bool, Option<usize>) {
    let plen = pattern.len();
    let flen = path.len();

    // Both exhausted — full match
    if pi == plen && fi == flen {
        return (true, None);
    }

    // Pattern exhausted but path remains — no match unless trailing **
    if pi == plen {
        return (false, None);
    }

    // Path exhausted — match only if remaining pattern is all ** segments
    if fi == flen {
        let mut remaining = pi;
        while remaining < plen {
            if pattern[remaining] == '*' && remaining + 1 < plen && pattern[remaining + 1] == '*' {
                remaining += 2;
                // Skip optional separator after **
                if remaining < plen && pattern[remaining] == '/' {
                    remaining += 1;
                }
            } else {
                return (false, None);
            }
        }
        return (true, None);
    }

    // Check for ** (double star)
    if pattern[pi] == '*' && pi + 1 < plen && pattern[pi + 1] == '*' {
        // Skip optional separator after **
        let next_pi = if pi + 2 < plen && pattern[pi + 2] == '/' { pi + 3 } else { pi + 2 };

        // ** can match zero characters (try advancing pattern)
        let (matched, star) = dp_match(pattern, path, next_pi, fi, _cache);
        if matched {
            return (true, star);
        }

        // ** can match one or more characters including /
        let (matched, star) = dp_match(pattern, path, pi, fi + 1, _cache);
        if matched {
            return (true, star);
        }

        return (false, None);
    }

    // Check for * (single star) — matches any chars within segment (no /)
    if pattern[pi] == '*' {
        // * matches zero characters
        let (matched, star) = dp_match(pattern, path, pi + 1, fi, _cache);
        if matched {
            return (true, star);
        }

        // * matches one more character, but not /
        if path[fi] != '/' {
            return dp_match(pattern, path, pi, fi + 1, _cache);
        }

        return (false, None);
    }

    // Check for ? (matches any single character except /)
    if pattern[pi] == '?' {
        if path[fi] != '/' {
            return dp_match(pattern, path, pi + 1, fi + 1, _cache);
        }
        return (false, None);
    }

    // Literal character match
    if pattern[pi] == path[fi] {
        return dp_match(pattern, path, pi + 1, fi + 1, _cache);
    }

    (false, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_watch_paths_always_deploys() {
        assert!(should_deploy(&[], &[]));
        assert!(should_deploy(&[], &["any_file.txt".to_string()]));
    }

    #[test]
    fn exact_match() {
        assert!(should_deploy(&["src/main.rs".to_string()], &["src/main.rs".to_string()],));
        assert!(!should_deploy(&["src/main.rs".to_string()], &["src/lib.rs".to_string()],));
    }

    #[test]
    fn single_star_matches_within_segment() {
        assert!(should_deploy(
            &["*.rs".to_string()],
            &["main.rs".to_string(), "lib.rs".to_string()],
        ));
        assert!(!should_deploy(&["*.rs".to_string()], &["src/main.rs".to_string()],));
    }

    #[test]
    fn double_star_matches_subpaths() {
        assert!(should_deploy(&["src/**".to_string()], &["src/main.rs".to_string()],));
        assert!(
            should_deploy(&["src/**".to_string()], &["src/deeply/nested/file.rs".to_string()],)
        );
        assert!(!should_deploy(&["src/**".to_string()], &["docs/README.md".to_string()],));
    }

    #[test]
    fn double_star_with_extension() {
        assert!(should_deploy(&["**/*.rs".to_string()], &["src/main.rs".to_string()],));
        assert!(
            should_deploy(&["**/*.rs".to_string()], &["src/deeply/nested/mod.rs".to_string()],)
        );
        assert!(!should_deploy(&["**/*.rs".to_string()], &["src/config.toml".to_string()],));
    }

    #[test]
    fn multiple_patterns_any_match() {
        assert!(should_deploy(
            &["src/**".to_string(), "docs/**".to_string()],
            &["docs/guide.md".to_string()],
        ));
        assert!(should_deploy(
            &["src/**".to_string(), "docs/**".to_string()],
            &["src/main.rs".to_string()],
        ));
        assert!(!should_deploy(
            &["src/**".to_string(), "docs/**".to_string()],
            &["assets/logo.png".to_string()],
        ));
    }

    #[test]
    fn pattern_with_directory_prefix() {
        assert!(should_deploy(&["config/*.toml".to_string()], &["config/app.toml".to_string()],));
        assert!(!should_deploy(
            &["config/*.toml".to_string()],
            &["config/sub/app.toml".to_string()],
        ));
    }

    #[test]
    fn question_mark_matches_single_char() {
        assert!(should_deploy(&["file?.txt".to_string()], &["file1.txt".to_string()],));
        assert!(!should_deploy(&["file?.txt".to_string()], &["file12.txt".to_string()],));
    }

    #[test]
    fn no_matching_changed_files() {
        assert!(!should_deploy(
            &["Cargo.toml".to_string()],
            &["README.md".to_string(), "LICENSE".to_string()],
        ));
    }

    #[test]
    fn empty_changed_files() {
        assert!(!should_deploy(&["src/**".to_string()], &[],));
    }

    #[test]
    fn glob_match_trailing_slash_star_star() {
        assert!(glob_match("src/**", "src/"));
        assert!(glob_match("src/**", "src/a"));
        assert!(glob_match("src/**", "src/a/b/c"));
    }

    #[test]
    fn glob_match_double_star_mid_pattern() {
        assert!(glob_match("src/**/test.rs", "src/test.rs"));
        assert!(glob_match("src/**/test.rs", "src/foo/test.rs"));
        assert!(glob_match("src/**/test.rs", "src/foo/bar/test.rs"));
        assert!(!glob_match("src/**/test.rs", "src/foo/bar.rs"));
    }

    #[test]
    fn glob_match_literal_no_globs() {
        assert!(glob_match("src/main.rs", "src/main.rs"));
        assert!(!glob_match("src/main.rs", "src/lib.rs"));
    }

    #[test]
    fn glob_match_star_does_not_cross_slash() {
        assert!(glob_match("src/*.rs", "src/main.rs"));
        assert!(!glob_match("src/*.rs", "src/sub/main.rs"));
    }

    #[test]
    fn parse_watch_paths_array_of_strings() {
        let raw = Some(serde_json::json!(["src/**", "lib/**"]));
        assert_eq!(parse_watch_paths(&raw), vec!["src/**".to_string(), "lib/**".to_string()]);
    }

    #[test]
    fn parse_watch_paths_non_array_shapes_are_empty() {
        assert_eq!(parse_watch_paths(&None), [] as [std::string::String; 0]);
        assert_eq!(
            parse_watch_paths(&Some(serde_json::json!(null))),
            [] as [std::string::String; 0]
        );
        assert_eq!(
            parse_watch_paths(&Some(serde_json::json!({"include": ["src/"]}))),
            [] as [std::string::String; 0]
        );
        // Non-string items are filtered out.
        assert_eq!(
            parse_watch_paths(&Some(serde_json::json!([1, 2]))),
            [] as [std::string::String; 0]
        );
    }

    #[test]
    fn should_deploy_json_matches_via_raw_column_value() {
        let raw = Some(serde_json::json!(["src/**"]));
        let changed = vec!["docs/readme.md".to_string()];
        assert!(!should_deploy_json(&raw, &changed));
        let changed = vec!["src/main.rs".to_string()];
        assert!(should_deploy_json(&raw, &changed));
        // No watch paths configured -> always deploy.
        assert!(should_deploy_json(&None, &changed));
    }
}
