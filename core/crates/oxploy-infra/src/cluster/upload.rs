//! Upload path safety validation for cluster file uploads.
//!
//! Maps to: dokploy/apps/dokploy/__test__/cluster/upload.test.ts
//!
//! Validates and sanitizes filenames and paths from user uploads to prevent
//! path traversal, null byte injection, and other filesystem attacks.

/// Characters considered dangerous in filenames.
const DANGEROUS_CHARS: &[char] = &['\0', '/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// Maximum allowed filename length (bytes).
const MAX_FILENAME_LENGTH: usize = 255;

/// Check whether a file upload path is safe to use within the given base directory.
///
/// Rejects paths that:
/// - Contain null bytes
/// - Contain path traversal sequences (`..`)
/// - Are absolute paths (start with `/`)
/// - Contain backslash directory separators
///
/// Returns `true` if the path is safe, `false` otherwise.
pub fn is_safe_upload_path(path: &str) -> bool {
    // Reject empty paths
    if path.is_empty() {
        return false;
    }

    // Reject null bytes
    if path.contains('\0') {
        return false;
    }

    // Reject absolute paths
    if path.starts_with('/') {
        return false;
    }

    // Reject backslash separators (Windows-style traversal on Unix)
    if path.contains('\\') {
        return false;
    }

    // Reject path traversal
    let components: Vec<&str> = path.split('/').collect();
    for component in &components {
        if *component == ".." {
            return false;
        }
    }

    true
}

/// Sanitize a user-provided filename for safe use on the filesystem.
///
/// - Strips directory components (keeps only the final path segment)
/// - Removes or replaces dangerous characters
/// - Rejects empty results, names that are only dots, or names exceeding
///   [`MAX_FILENAME_LENGTH`]
/// - Replaces dangerous characters with underscores
///
/// Returns `Some(sanitized_filename)` if a valid name can be produced,
/// or `None` if the input is entirely unusable.
pub fn sanitize_upload_filename(filename: &str) -> Option<String> {
    if filename.is_empty() {
        return None;
    }

    // Extract the final path component (strip directory traversal)
    let basename = filename.rsplit('/').next().unwrap_or(filename);
    let basename = basename.rsplit('\\').next().unwrap_or(basename);

    if basename.is_empty() {
        return None;
    }

    // Reject names that are only dots (., .., ...)
    if basename.chars().all(|c| c == '.') {
        return None;
    }

    // Replace dangerous characters with underscores
    let sanitized: String =
        basename.chars().map(|c| if DANGEROUS_CHARS.contains(&c) { '_' } else { c }).collect();

    // Strip leading/trailing whitespace, and trailing dots only
    let sanitized = sanitized.trim();
    let sanitized = sanitized.trim_end_matches('.');

    if sanitized.is_empty() {
        return None;
    }

    // Enforce max length
    if sanitized.len() > MAX_FILENAME_LENGTH {
        return None;
    }

    Some(sanitized.to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // is_safe_upload_path
    // -----------------------------------------------------------------------

    #[test]
    fn safe_simple_filename() {
        assert!(is_safe_upload_path("document.pdf"));
    }

    #[test]
    fn safe_nested_path() {
        assert!(is_safe_upload_path("uploads/2024/report.pdf"));
    }

    #[test]
    fn safe_deep_nested_path() {
        assert!(is_safe_upload_path("a/b/c/d/e/file.txt"));
    }

    #[test]
    fn safe_hidden_file() {
        assert!(is_safe_upload_path(".gitignore"));
    }

    #[test]
    fn safe_dot_start_path() {
        assert!(is_safe_upload_path(".config/settings.json"));
    }

    #[test]
    fn reject_null_byte() {
        assert!(!is_safe_upload_path("file\0.txt"));
    }

    #[test]
    fn reject_null_byte_in_path() {
        assert!(!is_safe_upload_path("dir\0/file.txt"));
    }

    #[test]
    fn reject_traversal_dotdot() {
        assert!(!is_safe_upload_path("../etc/passwd"));
    }

    #[test]
    fn reject_traversal_mixed() {
        assert!(!is_safe_upload_path("safe/../etc/passwd"));
    }

    #[test]
    fn reject_traversal_trailing() {
        assert!(!is_safe_upload_path("safe/.."));
    }

    #[test]
    fn reject_absolute_path() {
        assert!(!is_safe_upload_path("/etc/passwd"));
    }

    #[test]
    fn reject_backslash_separator() {
        assert!(!is_safe_upload_path("dir\\file.txt"));
    }

    #[test]
    fn reject_backslash_traversal() {
        assert!(!is_safe_upload_path("..\\windows\\system32"));
    }

    #[test]
    fn reject_empty_path() {
        assert!(!is_safe_upload_path(""));
    }

    // -----------------------------------------------------------------------
    // sanitize_upload_filename
    // -----------------------------------------------------------------------

    #[test]
    fn sanitize_simple_filename() {
        assert_eq!(sanitize_upload_filename("photo.jpg"), Some("photo.jpg".to_owned()));
    }

    #[test]
    fn sanitize_strips_directory() {
        assert_eq!(sanitize_upload_filename("path/to/file.txt"), Some("file.txt".to_owned()));
    }

    #[test]
    fn sanitize_strips_traversal() {
        assert_eq!(sanitize_upload_filename("../../../etc/passwd"), Some("passwd".to_owned()));
    }

    #[test]
    fn sanitize_replaces_dangerous_chars() {
        assert_eq!(sanitize_upload_filename("file<>name?.txt"), Some("file__name_.txt".to_owned()));
    }

    #[test]
    fn sanitize_replaces_null_byte() {
        assert_eq!(sanitize_upload_filename("file\0name.txt"), Some("file_name.txt".to_owned()));
    }

    #[test]
    fn sanitize_replaces_colon() {
        assert_eq!(sanitize_upload_filename("drive:file.txt"), Some("drive_file.txt".to_owned()));
    }

    #[test]
    fn sanitize_replaces_slash() {
        assert_eq!(sanitize_upload_filename("path/file.txt"), Some("file.txt".to_owned()));
    }

    #[test]
    fn sanitize_empty_returns_none() {
        assert!(sanitize_upload_filename("").is_none());
    }

    #[test]
    fn sanitize_only_dots_returns_none() {
        assert!(sanitize_upload_filename("...").is_none());
    }

    #[test]
    fn sanitize_dotdot_returns_none() {
        assert!(sanitize_upload_filename("..").is_none());
    }

    #[test]
    fn sanitize_single_dot_returns_none() {
        assert!(sanitize_upload_filename(".").is_none());
    }

    #[test]
    fn sanitize_whitespace_only_returns_none() {
        assert!(sanitize_upload_filename("   ").is_none());
    }

    #[test]
    fn sanitize_trailing_dots_stripped() {
        assert_eq!(sanitize_upload_filename("file..."), Some("file".to_owned()));
    }

    #[test]
    fn sanitize_leading_dots_preserved() {
        // Leading dots are part of hidden files; after trimming, if result is non-empty, keep it
        let result = sanitize_upload_filename(".hidden");
        assert_eq!(result, Some(".hidden".to_owned()));
    }

    #[test]
    fn sanitize_long_filename_rejected() {
        let long_name = "a".repeat(256);
        assert!(sanitize_upload_filename(&long_name).is_none());
    }

    #[test]
    fn sanitize_max_length_accepted() {
        let name = "a".repeat(255);
        assert!(sanitize_upload_filename(&name).is_some());
    }

    #[test]
    fn sanitize_strips_windows_directory() {
        assert_eq!(sanitize_upload_filename("C:\\Windows\\system32"), Some("system32".to_owned()));
    }

    #[test]
    fn sanitize_preserves_hyphens_and_underscores() {
        assert_eq!(
            sanitize_upload_filename("my-file_name.txt"),
            Some("my-file_name.txt".to_owned())
        );
    }
}
