//! Zip upload source ("drop", SRC-006): the path checks an archive entry has
//! to pass, and an extractor that refuses to write outside its directory.
//!
//! Every entry is checked before the upload is stored and again as it is
//! extracted. A name that leaves the extraction directory, a null byte, a
//! symlink or any other special file, an encrypted entry and a compression
//! method this build cannot decode each refuse the whole archive. Nothing the
//! extractor writes is a symlink, so no later entry can be led out of the
//! directory through one an earlier entry made.

use std::collections::HashSet;
use std::io::{Read, Seek};
use std::path::{Component, Path, PathBuf};

use zip::CompressionMethod;

/// Largest archive one upload may hold, in MiB, when no setting says otherwise.
pub const DEFAULT_MAX_UPLOAD_SIZE_MB: i32 = 500;

/// Largest value the `max_upload_size_mb` setting accepts, in MiB. The route
/// that receives uploads sizes its body limit from it.
pub const MAX_UPLOAD_SIZE_MB_CAP: i32 = 4096;

/// The directory under the data directory that holds the stored archives.
pub const UPLOADS_DIR: &str = "uploads";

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

    /// The entry is a device, FIFO or socket.
    #[error("special file entry rejected: {path}")]
    SpecialFileEntry {
        /// The path that was rejected.
        path: PathBuf,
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

    /// The entry is encrypted, so it cannot be extracted.
    #[error("encrypted entry rejected: {path}")]
    EncryptedEntry {
        /// The path that was rejected.
        path: PathBuf,
    },

    /// The entry uses a compression method this build cannot decode.
    #[error("entry {path} uses an unsupported compression method ({method})")]
    UnsupportedCompression {
        /// The path that was rejected.
        path: PathBuf,
        /// What the archive calls the method.
        method: String,
    },
}

/// What went wrong with an uploaded archive, beyond its entry names.
#[derive(Debug, thiserror::Error)]
pub enum UploadError {
    /// An entry failed [`UploadValidationError`].
    #[error(transparent)]
    Validation(#[from] UploadValidationError),

    /// The file is not a zip archive this build can read.
    #[error("invalid zip archive: {0}")]
    Zip(#[from] zip::result::ZipError),

    /// The archive holds no entry.
    #[error("the archive is empty")]
    EmptyArchive,

    /// Two entries of the archive have the same name.
    #[error("the archive lists {path} more than once")]
    DuplicateEntry {
        /// The name listed twice.
        path: PathBuf,
    },

    /// One name is listed as a file and, elsewhere, as a directory.
    #[error("the archive lists {path} both as a file and as a directory")]
    FileDirectoryConflict {
        /// The name in conflict.
        path: PathBuf,
    },

    /// The application id cannot name a file.
    #[error("application id cannot be used in a path")]
    UnsafeApplicationId,

    /// Reading the archive or writing the tree failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// What an archive holds, once every entry passed the checks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UploadSummary {
    /// Number of file entries.
    pub files: u64,
    /// Number of directory entries.
    pub directories: u64,
    /// Sum of the entries' uncompressed sizes.
    pub uncompressed_bytes: u64,
}

/// Where the archive uploaded for `application_id` is stored, under `data_dir`.
///
/// # Errors
///
/// Returns [`UploadError::UnsafeApplicationId`] for an id that is not a single
/// plain file name.
pub fn stored_upload_path(data_dir: &str, application_id: &str) -> Result<PathBuf, UploadError> {
    let plain = !application_id.is_empty()
        && application_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !plain {
        return Err(UploadError::UnsafeApplicationId);
    }
    Ok(Path::new(data_dir).join(UPLOADS_DIR).join(format!("{application_id}.zip")))
}

/// Validate that a path from a zip entry stays within the output directory.
///
/// This prevents GHSA-66v7-g3fh-47h3 (Remote Code Execution through Path
/// Traversal). An absolute path and any `..` component are refused, whichever
/// directory they would resolve to, and a backslash counts as a separator, so
/// `..\x` is read as `../x`.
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
    let unified = entry_path.replace('\\', "/");
    let target = output_dir.join(&unified);

    if Path::new(&unified).components().any(|component| {
        matches!(component, Component::Prefix(_) | Component::RootDir | Component::ParentDir)
    }) {
        return Err(UploadValidationError::PathTraversal { path: target });
    }

    // Verify the normalized path starts with the normalized output directory
    let normalized = normalize_path(&target);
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

/// Characters a file name of an upload may not keep.
const UPLOAD_UNSAFE_CHARS: &[char] = &['\0', '/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// Longest file name an upload may keep, in bytes.
const UPLOAD_MAX_FILENAME: usize = 255;

/// Check whether a path of an upload is safe under the directory it is written to (DCK-014).
///
/// The path is relative to that directory. It is refused when it is empty, holds a null byte or a
/// backslash, starts with `/`, or has `..` as one of its parts.
#[must_use]
pub fn is_safe_upload_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\0') || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    !path.split('/').any(|part| part == "..")
}

/// Reduce a file name given by a client to one that is safe on the filesystem (DCK-014).
///
/// Only the last part of the name is kept, and each unsafe character in it becomes `_`. `None`
/// comes back when nothing usable is left: the name was empty, only dots, only whitespace, or
/// longer than 255 bytes.
#[must_use]
pub fn sanitize_upload_filename(filename: &str) -> Option<String> {
    let basename = filename.rsplit('/').next().unwrap_or(filename);
    let basename = basename.rsplit('\\').next().unwrap_or(basename);
    if basename.is_empty() || basename.chars().all(|c| c == '.') {
        return None;
    }

    let sanitized: String =
        basename.chars().map(|c| if UPLOAD_UNSAFE_CHARS.contains(&c) { '_' } else { c }).collect();
    let sanitized = sanitized.trim();
    let sanitized = sanitized.trim_end_matches('.');
    if sanitized.is_empty() || sanitized.len() > UPLOAD_MAX_FILENAME {
        return None;
    }

    Some(sanitized.to_owned())
}

/// Normalize a path by resolving `.` and `..` components without touching the filesystem.
fn normalize_path(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !components.is_empty() {
                    components.pop();
                }
            }
            c => components.push(c),
        }
    }
    components.iter().collect()
}

/// What one entry of an archive asks the extractor to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    /// A directory.
    Directory,
    /// A regular file, and whether the archive marks it executable.
    File { executable: bool },
}

/// Where an entry lands relative to the output directory and what it asks
/// the extractor to make. Every entry passes these checks in the validation
/// pass and again in the extraction pass.
fn checked_entry(
    entry: &zip::read::ZipFileEntry<'_>,
    output_dir: &Path,
) -> Result<(PathBuf, EntryKind), UploadError> {
    let name = entry.name()?.into_owned();
    validate_upload_path(&name, output_dir)?;

    let path = output_dir.join(name.replace('\\', "/"));
    let relative = sanitize_extracted_path(&path, output_dir)
        .ok_or_else(|| UploadValidationError::PathTraversal { path: path.clone() })?;

    if entry.encrypted() {
        return Err(UploadValidationError::EncryptedEntry { path }.into());
    }
    if !matches!(entry.compression(), CompressionMethod::Stored | CompressionMethod::Deflated) {
        return Err(UploadValidationError::UnsupportedCompression {
            path,
            method: format!("{:?}", entry.compression()),
        }
        .into());
    }

    let mode = entry.unix_mode();
    let kind = match mode.map(|mode| mode & 0o170_000) {
        Some(0o120_000) => return Err(UploadValidationError::SymlinkEntry { path }.into()),
        Some(0o040_000) => EntryKind::Directory,
        Some(0o100_000 | 0) | None => {
            EntryKind::File { executable: mode.is_some_and(|mode| mode & 0o111 != 0) }
        }
        Some(_) => return Err(UploadValidationError::SpecialFileEntry { path }.into()),
    };

    // An entry with no name of its own would be the output directory itself.
    if relative.as_os_str().is_empty() {
        return Err(UploadValidationError::EmptyPath.into());
    }

    // A directory is whatever the archive says is one, by its name or mode.
    let kind = if entry.is_dir() { EntryKind::Directory } else { kind };
    Ok((relative, kind))
}

/// Track the names an archive lists, so that one name is never written twice
/// and no file is also a directory.
#[derive(Debug, Default)]
struct Seen {
    files: HashSet<PathBuf>,
    directories: HashSet<PathBuf>,
}

impl Seen {
    /// Record `relative` as a file, after checking nothing it needs is a file.
    fn insert_file(&mut self, relative: PathBuf) -> Result<(), UploadError> {
        if self.files.contains(&relative) {
            return Err(UploadError::DuplicateEntry { path: relative });
        }
        if self.directories.contains(&relative) {
            return Err(UploadError::FileDirectoryConflict { path: relative });
        }
        let mut ancestor = relative.as_path();
        while let Some(parent) = ancestor.parent() {
            if self.files.contains(parent) {
                return Err(UploadError::FileDirectoryConflict { path: relative });
            }
            if parent.as_os_str().is_empty() {
                break;
            }
            ancestor = parent;
        }
        self.files.insert(relative);
        Ok(())
    }

    /// Record `relative` as a directory.
    fn insert_directory(&mut self, relative: PathBuf) -> Result<(), UploadError> {
        if self.files.contains(&relative) {
            return Err(UploadError::FileDirectoryConflict { path: relative });
        }
        self.directories.insert(relative);
        Ok(())
    }
}

/// Check every entry of the archive on `reader` without writing anything.
///
/// # Errors
///
/// Returns [`UploadError`] for an archive that is not readable, holds no
/// entry, or lists an entry the extractor would refuse.
pub fn validate_archive<R: Read + Seek>(reader: R) -> Result<UploadSummary, UploadError> {
    let mut archive = zip::ZipArchive::new(reader)?;
    if archive.is_empty() {
        return Err(UploadError::EmptyArchive);
    }
    let output_dir = Path::new("");
    let mut seen = Seen::default();
    let mut summary = UploadSummary::default();
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        let meta = entry.entry();
        let (relative, kind) = checked_entry(&meta, output_dir)?;
        record(&mut seen, &relative, kind)?;
        summary.record(kind, meta.size());
    }
    Ok(summary)
}

/// Extract the archive on `reader` into the empty directory `output_dir`.
///
/// Each entry passes the checks of [`validate_archive`] again as it is
/// extracted, and a file is only ever created new, never over what exists.
///
/// # Errors
///
/// Returns [`UploadError`] for anything [`validate_archive`] refuses, and for
/// an entry that cannot be read or written.
pub fn extract_archive<R: Read + Seek>(
    reader: R,
    output_dir: &Path,
) -> Result<UploadSummary, UploadError> {
    let mut archive = zip::ZipArchive::new(reader)?;
    if archive.is_empty() {
        return Err(UploadError::EmptyArchive);
    }
    let mut seen = Seen::default();
    let mut summary = UploadSummary::default();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let (relative, kind) = checked_entry(&entry.entry(), output_dir)?;
        record(&mut seen, &relative, kind)?;
        let target = output_dir.join(&relative);
        match kind {
            EntryKind::Directory => {
                std::fs::create_dir_all(&target)?;
                summary.directories += 1;
            }
            EntryKind::File { executable } => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let written = write_new_file(&mut entry, &target, executable)?;
                summary.files += 1;
                summary.uncompressed_bytes += written;
            }
        }
    }
    Ok(summary)
}

/// Record an entry in `seen` under its kind.
fn record(seen: &mut Seen, relative: &Path, kind: EntryKind) -> Result<(), UploadError> {
    match kind {
        EntryKind::Directory => seen.insert_directory(relative.to_path_buf()),
        EntryKind::File { .. } => seen.insert_file(relative.to_path_buf()),
    }
}

impl UploadSummary {
    /// Count one entry.
    fn record(&mut self, kind: EntryKind, uncompressed: u64) {
        match kind {
            EntryKind::Directory => self.directories += 1,
            EntryKind::File { .. } => {
                self.files += 1;
                self.uncompressed_bytes += uncompressed;
            }
        }
    }
}

/// Write `entry` to `path`, which must not exist, as a regular file.
fn write_new_file(
    entry: &mut impl Read,
    path: &Path,
    executable: bool,
) -> Result<u64, UploadError> {
    use std::os::unix::fs::OpenOptionsExt;

    // `create_new` neither follows a symlink left at `path` nor replaces a
    // file, so an entry can only ever make a file of its own.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if executable { 0o755 } else { 0o644 })
        .open(path)?;
    let written = std::io::copy(entry, &mut file)?;
    Ok(written)
}

#[cfg(test)]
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
    // pure functions). The path containment checks here are the last line of
    // defense: if a symlink caused extraction to resolve outside base_dir,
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
        // A zip symlink entry path containing null byte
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
            Path::new("/var/lib/oxploy/applications/my-app/code"),
        );
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("path traversal"), "error: {err}");
    }

    #[test]
    fn sanitize_rejects_sandbox_escape_traefik() {
        // Resolved path inside BASE_PATH but outside the app's code dir
        let base = Path::new("/var/lib/oxploy/applications/my-app/code");
        let escaped = PathBuf::from("/var/lib/oxploy/traefik/dynamic/evil.yml");
        let result = sanitize_extracted_path(&escaped, base);
        assert!(result.is_none(), "sandbox escape to traefik should be rejected");
    }

    #[test]
    fn sanitize_rejects_sandbox_escape_to_monitoring() {
        // Escape from app code dir to monitoring data
        let base = Path::new("/var/lib/oxploy/applications/my-app/code");
        let escaped = PathBuf::from("/var/lib/oxploy/monitoring/other-app/stats.json");
        let result = sanitize_extracted_path(&escaped, base);
        assert!(result.is_none(), "sandbox escape to monitoring should be rejected");
    }

    #[test]
    fn sanitize_allows_path_within_sandbox() {
        // A legitimate deep path that stays within the app's code dir
        let base = Path::new("/var/lib/oxploy/applications/my-app/code");
        let safe =
            PathBuf::from("/var/lib/oxploy/applications/my-app/code/src/components/App.svelte");
        let result = sanitize_extracted_path(&safe, base);
        assert_eq!(
            result,
            Some(PathBuf::from("src/components/App.svelte")),
            "legitimate path within sandbox should be allowed"
        );
    }

    // -----------------------------------------------------------------------
    // whole archives: `upload_` (P05.S04 acceptance)
    // -----------------------------------------------------------------------

    /// Build an archive the way a client would, entry by entry.
    fn archive_with(entries: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
        use std::io::Write as _;
        use zip::write::SimpleFileOptions;

        let mut writer = zip::ZipWriter::new_stream(std::io::Cursor::new(Vec::new()));
        for (name, body, mode) in entries {
            let mut options = SimpleFileOptions::default();
            if let Some(mode) = mode {
                options = options.external_attributes(mode << 16);
            }
            writer.start_file(name, options).expect("entry starts");
            writer.write_all(body).expect("entry body");
        }
        writer.finish().expect("archive finishes").into_inner().into_inner()
    }

    #[test]
    fn upload_rejects_traversal_entry_names() {
        for name in ["../evil.txt", "a/../../evil.txt", "/etc/evil.txt"] {
            let archive = archive_with(&[(name, b"x", None)]);
            let error = validate_archive(std::io::Cursor::new(archive)).err().expect("rejected");
            assert!(
                error.to_string().contains("traversal")
                    || error.to_string().contains("escapes")
                    || error.to_string().contains("outside"),
                "{name}: {error}"
            );
        }
    }

    #[test]
    fn upload_rejects_symlink_that_escapes() {
        // A symlink entry (unix mode 0o120777) pointing outside the tree.
        let archive = archive_with(&[("link", b"/etc", Some(0o120777))]);
        let error = validate_archive(std::io::Cursor::new(archive)).err().expect("rejected");
        assert!(error.to_string().contains("symlink"), "{error}");
    }

    #[test]
    fn upload_rejects_special_and_null_byte_entries() {
        let archive = archive_with(&[("device", b"", Some(0o020644))]);
        assert!(
            validate_archive(std::io::Cursor::new(archive)).is_err(),
            "a special file entry is refused"
        );
        let archive = archive_with(&[("bad\0name", b"x", None)]);
        let error = validate_archive(std::io::Cursor::new(archive)).err().expect("rejected");
        assert!(error.to_string().contains("null"), "{error}");
    }

    /// A unique empty directory under the temp dir, removed first: this
    /// crate has no tempfile in dev-dependencies.
    fn temp_output_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("oxploy-upload-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp output dir");
        dir
    }

    #[test]
    fn upload_accepts_and_extracts_a_plain_archive() {
        let archive = archive_with(&[
            ("index.html", b"<h1>hi</h1>\n", None),
            ("src/app.txt", b"body", Some(0o100755)),
        ]);
        let summary = validate_archive(std::io::Cursor::new(archive.clone())).expect("valid");
        assert_eq!(summary.files, 2);
        let dir = temp_output_dir("plain");
        let extracted = extract_archive(std::io::Cursor::new(archive), &dir).expect("extracted");
        assert_eq!(extracted.files, 2);
        assert_eq!(std::fs::read_to_string(dir.join("index.html")).unwrap(), "<h1>hi</h1>\n");
        assert_eq!(std::fs::read_to_string(dir.join("src/app.txt")).unwrap(), "body");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn upload_extract_refuses_traversal_without_writing_outside() {
        let base = temp_output_dir("escape");
        let dir = base.join("out");
        std::fs::create_dir_all(&dir).expect("output dir");
        let archive = archive_with(&[("good.txt", b"x", None), ("../evil.txt", b"y", None)]);
        let error = extract_archive(std::io::Cursor::new(archive), &dir).err().expect("rejected");
        assert!(error.to_string().contains("traversal"), "{error}");
        assert!(!base.join("evil.txt").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn validate_allows_path_within_sandbox() {
        // A legitimate path that stays within the app's code dir
        let result = validate_upload_path(
            "src/components/App.svelte",
            Path::new("/var/lib/oxploy/applications/my-app/code"),
        );
        assert!(result.is_ok());
    }
}
