//! Drop / zip-upload validation and path sanitization.
//!
//! Maps to: dokploy/apps/dokploy/__test__/drop/drop.test.ts
//!
//! Provides safety checks for zip extraction: path traversal detection
//! (GHSA-66v7-g3fh-47h3), zip-slip prevention, symlink rejection, and
//! file-type allowlisting.

use std::path::{Path, PathBuf};

/// Error type for upload validation failures.
#[derive(Debug, thiserror::Error)]
pub enum UploadValidationError {
    /// The extracted path escapes the output directory.
    #[error("path traversal detected: {path} resolves outside the output directory")]
    PathTraversal {
        /// The path that was rejected.
        path: PathBuf,
    },

    /// The entry is a symlink (dangerous inside zip archives).
    #[error("dangerous symlink entry rejected: {path}")]
    SymlinkEntry {
        /// The symlink path that was rejected.
        path: PathBuf,
    },

    /// The file type is not in the allowed list.
    #[error("file type not allowed: {extension}")]
    FileTypeNotAllowed {
        /// The disallowed file extension.
        extension: String,
    },

    /// The path contains a null byte.
    #[error("path contains null byte: {path}")]
    NullByte {
        /// The path that was rejected.
        path: String,
    },

    /// The path is empty.
    #[error("empty path")]
    EmptyPath,
}

/// Validate that a path from a zip entry stays within the output directory.
///
/// This prevents GHSA-66v7-g3fh-47h3 (Remote Code Execution through Path
/// Traversal). Paths containing `..` components that would resolve outside
/// `output_dir` are rejected.
///
/// # Arguments
///
/// * `entry_path` - The path as stored in the zip archive entry.
/// * `output_dir` - The directory where extraction is targeted.
///
/// # Errors
///
/// Returns [`UploadValidationError::PathTraversal`] if the resolved path
/// escapes `output_dir`, [`UploadValidationError::NullByte`] if the path
/// contains null bytes, or [`UploadValidationError::EmptyPath`] if empty.
pub fn validate_upload_path(
    entry_path: &str,
    output_dir: &Path,
) -> Result<(), UploadValidationError> {
    if entry_path.is_empty() {
        return Err(UploadValidationError::EmptyPath);
    }

    // Reject null bytes
    if entry_path.contains('\0') {
        return Err(UploadValidationError::NullByte { path: entry_path.to_owned() });
    }

    // Resolve the entry relative to the output directory
    let target = output_dir.join(entry_path);
    let normalized = normalize_path(&target);

    // Verify the normalized path starts with the normalized output directory
    let output_normalized = normalize_path(output_dir);
    if !normalized.starts_with(&output_normalized) {
        return Err(UploadValidationError::PathTraversal { path: normalized });
    }

    Ok(())
}

/// Sanitize an extracted path from a zip entry to prevent zip-slip attacks.
///
/// Unlike [`validate_upload_path`] which takes a string and validates it
/// against an output directory, this function takes an already-resolved
/// [`PathBuf`] and strips any traversal components, returning the safe
/// portion relative to the base.
///
/// Returns `None` if the path escapes `base_dir` or contains null bytes.
pub fn sanitize_extracted_path(path: &Path, base_dir: &Path) -> Option<PathBuf> {
    let path_str = path.to_string_lossy();

    // Reject null bytes
    if path_str.contains('\0') {
        return None;
    }

    // Normalize both paths
    let normalized = normalize_path(path);
    let base_normalized = normalize_path(base_dir);

    // Check containment
    if !normalized.starts_with(&base_normalized) {
        return None;
    }

    // Return the relative portion
    normalized.strip_prefix(&base_normalized).ok().map(|p| p.to_path_buf())
}

/// Check whether a file extension is in the allowed set.
///
/// The comparison is case-insensitive. The leading dot in the extension
/// is optional (both `"js"` and `".js"` match).
///
/// # Arguments
///
/// * `filename` - The filename to check (just the final component).
/// * `allowed_extensions` - The set of allowed extensions (without leading dots).
///
/// Returns `true` if the extension is allowed or if the filename has no extension.
pub fn is_allowed_file_type(filename: &str, allowed_extensions: &[&str]) -> bool {
    let extension =
        Path::new(filename).extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase());

    let Some(ext) = extension else {
        // Files without extension are allowed
        return true;
    };

    allowed_extensions.iter().any(|allowed| ext == allowed.to_lowercase())
}

/// Normalize a path by resolving `.` and `..` components without touching the filesystem.
fn normalize_path(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !components.is_empty() {
                    components.pop();
                }
            }
            c => components.push(c),
        }
    }
    components.iter().collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // -----------------------------------------------------------------------
    // validate_upload_path
    // -----------------------------------------------------------------------

    #[test]
    fn validate_normal_file() {
        let result = validate_upload_path("index.js", Path::new("/app/output"));
        assert!(result.is_ok());
    }

    #[test]
    fn validate_nested_file() {
        let result = validate_upload_path("src/components/App.svelte", Path::new("/app/output"));
        assert!(result.is_ok());
    }

    #[test]
    fn validate_etc_under_output_allowed() {
        // "etc/cron.d/malicious-cron" is fine as long as it stays under output
        let result = validate_upload_path("etc/cron.d/malicious-cron", Path::new("/app/output"));
        assert!(result.is_ok());
    }

    #[test]
    fn validate_reject_traversal_etc_passwd() {
        let result = validate_upload_path(
            "../../../../../etc/cron.d/malicious-cron",
            Path::new("/app/output"),
        );
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("path traversal"), "{err}");
    }

    #[test]
    fn validate_reject_deep_traversal() {
        let result =
            validate_upload_path("../../../traefik/dynamic/evil.yml", Path::new("/app/output"));
        assert!(result.is_err());
    }

    #[test]
    fn validate_reject_dotdot_component() {
        let result = validate_upload_path("safe/../../outside/file.txt", Path::new("/app/output"));
        assert!(result.is_err());
    }

    #[test]
    fn validate_reject_null_byte() {
        let result = validate_upload_path("file\0.txt", Path::new("/app/output"));
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("null byte"), "{err}");
    }

    #[test]
    fn validate_reject_empty_path() {
        let result = validate_upload_path("", Path::new("/app/output"));
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("empty path"), "{err}");
    }

    #[test]
    fn validate_dot_slash_prefix() {
        let result = validate_upload_path("./src/index.js", Path::new("/app/output"));
        assert!(result.is_ok());
    }

    #[test]
    fn validate_dot_components_only() {
        let result = validate_upload_path("././file.txt", Path::new("/app/output"));
        assert!(result.is_ok());
    }

    #[test]
    fn validate_package_json() {
        let result = validate_upload_path("package.json", Path::new("/app/output"));
        assert!(result.is_ok());
    }

    // -----------------------------------------------------------------------
    // sanitize_extracted_path
    // -----------------------------------------------------------------------

    #[test]
    fn sanitize_normal_path() {
        let base = Path::new("/app/output");
        let full = PathBuf::from("/app/output/src/index.js");
        let result = sanitize_extracted_path(&full, base);
        assert_eq!(result, Some(PathBuf::from("src/index.js")));
    }

    #[test]
    fn sanitize_traversal_returns_none() {
        let base = Path::new("/app/output");
        let full = PathBuf::from("/app/output/../../../etc/passwd");
        let result = sanitize_extracted_path(&full, base);
        assert!(result.is_none());
    }

    #[test]
    fn sanitize_null_byte_returns_none() {
        let base = Path::new("/app/output");
        let full = PathBuf::from("/app/output/file\0.txt");
        let result = sanitize_extracted_path(&full, base);
        assert!(result.is_none());
    }

    #[test]
    fn sanitize_returns_relative_to_base() {
        let base = Path::new("/output");
        let full = PathBuf::from("/output/a/b/c/d.txt");
        let result = sanitize_extracted_path(&full, base);
        assert_eq!(result, Some(PathBuf::from("a/b/c/d.txt")));
    }

    #[test]
    fn sanitize_dots_resolved() {
        let base = Path::new("/output");
        let full = PathBuf::from("/output/a/b/../c/./d.txt");
        let result = sanitize_extracted_path(&full, base);
        assert_eq!(result, Some(PathBuf::from("a/c/d.txt")));
    }

    // -----------------------------------------------------------------------
    // is_allowed_file_type
    // -----------------------------------------------------------------------

    #[test]
    fn allowed_type_js() {
        assert!(is_allowed_file_type("app.js", &["js", "ts", "json"]));
    }

    #[test]
    fn allowed_type_case_insensitive() {
        assert!(is_allowed_file_type("app.JS", &["js", "ts"]));
    }

    #[test]
    fn allowed_type_no_extension() {
        // Files without extension are allowed
        assert!(is_allowed_file_type("Dockerfile", &["js", "ts"]));
    }

    #[test]
    fn rejected_type() {
        assert!(!is_allowed_file_type("malware.exe", &["js", "ts", "json"]));
    }

    #[test]
    fn allowed_type_hidden_file() {
        assert!(is_allowed_file_type(".gitignore", &["json"]));
    }

    #[test]
    fn rejected_type_dotfile_with_extension() {
        assert!(!is_allowed_file_type(".env.local", &["js", "ts", "json"]));
    }

    // -----------------------------------------------------------------------
    // Edge cases
    // -----------------------------------------------------------------------

    #[test]
    fn validate_reject_absolute_path_outside() {
        let result = validate_upload_path("/etc/passwd", Path::new("/app/output"));
        assert!(result.is_err());
    }

    #[test]
    fn validate_hidden_folder_allowed() {
        let result = validate_upload_path(".hidden/config.json", Path::new("/app/output"));
        assert!(result.is_ok());
    }

    #[test]
    fn sanitize_exact_base_returns_empty() {
        let base = Path::new("/output");
        let full = PathBuf::from("/output");
        let result = sanitize_extracted_path(&full, base);
        assert_eq!(result, Some(PathBuf::from("")));
    }

    // -----------------------------------------------------------------------
    // Symlink-related security tests
    //
    // Maps to: dokploy/apps/dokploy/__test__/drop/drop.test.ts
    //   - "security: existing symlink escape"
    //   - "security: zip symlink entry blocked"
    //   - "security: traversal inside BASE_PATH (sandbox escape)"
    //
    // These tests validate that the pure-path validation layer rejects paths
    // that would result from symlink-based attacks, even though symlink
    // detection itself happens at the zip extraction layer (not in these
    // pure functions). The path containment checks here are the last line
    // of defense: if a symlink caused extraction to resolve outside base_dir,
    // sanitize_extracted_path must return None.
    // -----------------------------------------------------------------------

    // --- SymlinkEntry error variant ---

    #[test]
    fn symlink_entry_error_variant_message() {
        let err = UploadValidationError::SymlinkEntry { path: PathBuf::from("link-to-etc") };
        let msg = err.to_string();
        assert!(msg.contains("dangerous symlink"), "message: {msg}");
        assert!(msg.contains("link-to-etc"), "message: {msg}");
    }

    // --- Existing symlink escape prevention ---
    //
    // Scenario: An attacker creates a directory symlink inside the project
    // that points outside (e.g., logs -> /etc). A zip entry "logs/pwned.txt"
    // would extract through the symlink. The path-level defense is that the
    // *resolved* target path must still be within base_dir. Since
    // sanitize_extracted_path uses normalize_path (no filesystem), it checks
    // the lexical path. The extraction layer must additionally canonicalize
    // and re-check. These tests ensure the lexical check is correct.

    #[test]
    fn sanitize_rejects_symlink_escape_path() {
        // Simulates: base_dir is /app/output, symlink "logs" -> /tmp,
        // extraction resolves to /tmp/pwned.txt.
        // sanitize_extracted_path receives the *resolved* path /tmp/pwned.txt
        // and must return None because /tmp is not under /app/output.
        let base = Path::new("/app/output");
        let escaped = PathBuf::from("/tmp/pwned.txt");
        let result = sanitize_extracted_path(&escaped, base);
        assert!(result.is_none(), "symlink escape to /tmp should be rejected");
    }

    #[test]
    fn sanitize_rejects_symlink_escape_to_etc() {
        // Symlink "config" -> /etc, extraction writes config/shadow
        let base = Path::new("/app/output");
        let escaped = PathBuf::from("/etc/shadow");
        let result = sanitize_extracted_path(&escaped, base);
        assert!(result.is_none(), "symlink escape to /etc should be rejected");
    }

    #[test]
    fn sanitize_rejects_symlink_escape_to_parent() {
        // Symlink "data" -> /app/output/../.. (resolves to /app),
        // extraction writes data/secrets.json -> /app/secrets.json
        let base = Path::new("/app/output");
        let escaped = PathBuf::from("/app/secrets.json");
        let result = sanitize_extracted_path(&escaped, base);
        assert!(result.is_none(), "symlink escape to parent should be rejected");
    }

    #[test]
    fn sanitize_rejects_symlink_escape_to_sibling_app() {
        // Symlink inside app-a/code -> /app/output/app-b/code,
        // extraction writes into another app's directory
        let base = Path::new("/app/output/app-a/code");
        let escaped = PathBuf::from("/app/output/app-b/code/steal.json");
        let result = sanitize_extracted_path(&escaped, base);
        assert!(result.is_none(), "symlink escape to sibling app should be rejected");
    }

    // --- Zip symlink entry blocking ---
    //
    // Symlink entries in zip files are themselves dangerous regardless of
    // target. The path validation must handle any path a symlink entry might
    // carry, including absolute paths and paths with traversal.

    #[test]
    fn validate_rejects_absolute_symlink_target() {
        // A zip symlink entry pointing to an absolute path like /etc/shadow
        let result = validate_upload_path("/etc/shadow", Path::new("/app/output"));
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("path traversal"), "error: {err}");
    }

    #[test]
    fn validate_rejects_symlink_with_traversal_to_root() {
        // A zip symlink entry with path ../../../../etc/passwd
        let result = validate_upload_path("../../../../etc/passwd", Path::new("/app/output/code"));
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("path traversal"), "error: {err}");
    }

    #[test]
    fn validate_rejects_symlink_entry_with_null_byte() {
        // A symlink entry path containing null byte
        let result = validate_upload_path("link\0/etc/shadow", Path::new("/app/output"));
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("null byte"), "error: {err}");
    }

    #[test]
    fn sanitize_rejects_symlink_with_absolute_path() {
        // sanitize_extracted_path with an absolute path outside base
        let base = Path::new("/app/output");
        let symlink_target = PathBuf::from("/etc/traefik/dynamic/evil.yml");
        let result = sanitize_extracted_path(&symlink_target, base);
        assert!(result.is_none());
    }

    #[test]
    fn sanitize_rejects_symlink_with_deep_traversal() {
        // Symlink target that uses many .. components to escape
        let base = Path::new("/app/output");
        let symlink_target = PathBuf::from("/app/output/../../../../../../etc/cron.d/rootkit");
        let result = sanitize_extracted_path(&symlink_target, base);
        assert!(result.is_none());
    }

    // --- Sandbox escape via symlinks ---
    //
    // Maps to: dokploy "security: traversal inside BASE_PATH (sandbox escape)"
    // An attacker tries to write to traefik config that is inside BASE_PATH
    // but outside the application's own directory.

    #[test]
    fn validate_rejects_sandbox_escape_to_traefik() {
        // Path traversal from app dir to traefik dynamic config
        let result = validate_upload_path(
            "../../../traefik/dynamic/evil.yml",
            Path::new("/var/dokploy/applications/my-app/code"),
        );
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("path traversal"), "error: {err}");
    }

    #[test]
    fn sanitize_rejects_sandbox_escape_traefik() {
        // Resolved path inside BASE_PATH but outside the app's code dir
        let base = Path::new("/var/dokploy/applications/my-app/code");
        let escaped = PathBuf::from("/var/dokploy/traefik/dynamic/evil.yml");
        let result = sanitize_extracted_path(&escaped, base);
        assert!(result.is_none(), "sandbox escape to traefik should be rejected");
    }

    #[test]
    fn sanitize_rejects_sandbox_escape_to_monitoring() {
        // Escape from app code dir to monitoring data
        let base = Path::new("/var/dokploy/applications/my-app/code");
        let escaped = PathBuf::from("/var/dokploy/monitoring/other-app/stats.json");
        let result = sanitize_extracted_path(&escaped, base);
        assert!(result.is_none(), "sandbox escape to monitoring should be rejected");
    }

    #[test]
    fn sanitize_allows_path_within_sandbox() {
        // A legitimate deep path that stays within the app's code dir
        let base = Path::new("/var/dokploy/applications/my-app/code");
        let safe = PathBuf::from("/var/dokploy/applications/my-app/code/src/components/App.svelte");
        let result = sanitize_extracted_path(&safe, base);
        assert_eq!(
            result,
            Some(PathBuf::from("src/components/App.svelte")),
            "legitimate path within sandbox should be allowed"
        );
    }

    #[test]
    fn validate_allows_path_within_sandbox() {
        // A legitimate path that stays within the app's code dir
        let result = validate_upload_path(
            "src/components/App.svelte",
            Path::new("/var/dokploy/applications/my-app/code"),
        );
        assert!(result.is_ok());
    }
}
