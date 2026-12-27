//! Patch application for application and compose repositories.
//!
//! Maps to: dokploy/packages/server/src/services/patch.ts
//!           dokploy/packages/server/src/services/patch-repo.ts
//!
//! Patches are stored in the `patch` database table and can be of three types:
//! - **Create**: write a new file (or overwrite) with the given content.
//! - **Update**: overwrite an existing file with the given content.
//! - **Delete**: remove the file at the given path.
//!
//! During deployment, after the git repository is cloned into the build
//! directory, `apply_patches` is called to overlay all enabled patches for
//! that application before the build step runs.

use std::path::{Component, Path, PathBuf};

use oxploy_domain::path::OxployPath;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Serialize;
use tracing::{info, instrument, warn};

use crate::db::entities::enums::PatchType;
use crate::db::entities::patch::{self, Entity as PatchEntity};
use crate::error::InfraError;

/// Maximum directory recursion depth when browsing a patch working copy.
const MAX_REPO_WALK_DEPTH: usize = 64;

/// Which kind of service owns a patch working copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchEntityKind {
    /// An application service.
    Application,
    /// A Docker Compose service.
    Compose,
}

impl PatchEntityKind {
    /// Lowercase wire and directory name (`"application"` or `"compose"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Compose => "compose",
        }
    }
}

/// An entry in a patch working copy directory listing.
#[derive(Debug, Clone, Serialize)]
pub struct RepoDirectoryEntry {
    /// Base file or directory name.
    pub name: String,
    /// Forward-slash relative path from the repository root.
    pub path: String,
    /// Entry kind (`"directory"` or `"file"`).
    pub entry_type: String,
    /// Convenience flag indicating whether this entry is a directory.
    pub is_directory: bool,
    /// Nested entries when a recursive listing was requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<Self>>,
}

/// Root directory under `data_dir` that holds all patch working copies.
///
/// # Errors
///
/// Returns [`InfraError::InvalidPath`] if `data_dir` fails [`OxployPath`]
/// validation.
pub fn patch_repos_root(data_dir: &str) -> Result<PathBuf, InfraError> {
    OxployPath::new(data_dir)
        .and_then(|base| base.resolve("patch-repos"))
        .map_err(|_| InfraError::InvalidPath(PathBuf::from(data_dir)))
}

/// Validate that a resource `app_name` is a single normal path segment.
fn validate_app_name_segment(app_name: &str) -> Result<&str, InfraError> {
    if app_name.is_empty()
        || app_name.contains('\0')
        || app_name.contains('/')
        || app_name.contains('\\')
    {
        return Err(InfraError::InvalidPath(PathBuf::from(app_name)));
    }
    let mut components = Path::new(app_name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(app_name),
        _ => Err(InfraError::InvalidPath(PathBuf::from(app_name))),
    }
}

/// Entity directory holding a service's patch working copy (`{data_dir}/patch-repos/{kind}/{app_name}`).
///
/// # Errors
///
/// Returns [`InfraError::InvalidPath`] if `data_dir` or `app_name` escapes containment.
pub fn patch_repo_entity_dir(
    data_dir: &str,
    kind: PatchEntityKind,
    app_name: &str,
) -> Result<PathBuf, InfraError> {
    let safe_name = validate_app_name_segment(app_name)?;
    let root = patch_repos_root(data_dir)?;
    OxployPath::new(&root)
        .and_then(|base| base.resolve(&format!("{}/{safe_name}", kind.as_str())))
        .map_err(|_| InfraError::InvalidPath(PathBuf::from(app_name)))
}

/// Checked-out working copy directory for a service (`{data_dir}/patch-repos/{kind}/{app_name}/code`).
///
/// # Errors
///
/// Returns [`InfraError::InvalidPath`] if `data_dir` or `app_name` escapes containment.
pub fn patch_repo_code_dir(
    data_dir: &str,
    kind: PatchEntityKind,
    app_name: &str,
) -> Result<PathBuf, InfraError> {
    let entity_dir = patch_repo_entity_dir(data_dir, kind, app_name)?;
    OxployPath::new(&entity_dir)
        .and_then(|base| base.resolve("code"))
        .map_err(|_| InfraError::InvalidPath(PathBuf::from(app_name)))
}

/// Validate and normalize a relative file path inside a repository.
///
/// Rejects empty paths, NUL bytes, leading slashes or backslashes, any `..`
/// component, dot-only paths (`.`, `./`), and anything under `.git`.
///
/// # Errors
///
/// Returns [`InfraError::InvalidPath`] for any rejected path.
pub fn normalize_patch_file_path(file_path: &str) -> Result<String, InfraError> {
    if file_path.is_empty()
        || file_path.contains('\0')
        || file_path.contains('\\')
        || file_path.starts_with('/')
    {
        return Err(InfraError::InvalidPath(PathBuf::from(file_path)));
    }

    let mut parts = Vec::new();
    for component in Path::new(file_path).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(segment) => {
                let s = segment
                    .to_str()
                    .ok_or_else(|| InfraError::InvalidPath(PathBuf::from(file_path)))?;
                parts.push(s);
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(InfraError::InvalidPath(PathBuf::from(file_path)));
            }
        }
    }

    if parts.is_empty() || parts[0] == ".git" {
        return Err(InfraError::InvalidPath(PathBuf::from(file_path)));
    }

    Ok(parts.join("/"))
}

/// Validate and normalize an optional subdirectory path inside a repository.
///
/// `None`, `""`, and `"."` normalize to `""` (the repository root). Any `..`,
/// absolute path, NUL byte, backslash, or `.git` path is rejected.
///
/// # Errors
///
/// Returns [`InfraError::InvalidPath`] for any rejected path.
pub fn normalize_repo_dir_path(sub_path: Option<&str>) -> Result<String, InfraError> {
    let Some(raw) = sub_path else {
        return Ok(String::new());
    };
    if raw.is_empty() {
        return Ok(String::new());
    }
    if raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(InfraError::InvalidPath(PathBuf::from(raw)));
    }

    let mut parts = Vec::new();
    for component in Path::new(raw).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(segment) => {
                let s =
                    segment.to_str().ok_or_else(|| InfraError::InvalidPath(PathBuf::from(raw)))?;
                parts.push(s);
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(InfraError::InvalidPath(PathBuf::from(raw)));
            }
        }
    }

    if parts.first().copied() == Some(".git") {
        return Err(InfraError::InvalidPath(PathBuf::from(raw)));
    }

    Ok(parts.join("/"))
}

/// Verify that no existing symlink along `resolved` escapes `repo_root`.
pub(super) fn verify_no_symlink_escape(
    repo_root: &Path,
    resolved: &Path,
) -> Result<(), InfraError> {
    if !repo_root.exists() {
        return Ok(());
    }
    let canonical_root = repo_root.canonicalize()?;

    // Check every existing prefix from `repo_root` down to `resolved` so
    // neither a live symlink nor a dangling symlink can escape `repo_root`.
    let rel = resolved
        .strip_prefix(repo_root)
        .map_err(|_| InfraError::InvalidPath(resolved.to_path_buf()))?;
    let mut cursor = repo_root.to_path_buf();
    for component in rel.components() {
        cursor.push(component);
        match std::fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let canonical = cursor
                        .canonicalize()
                        .map_err(|_| InfraError::InvalidPath(resolved.to_path_buf()))?;
                    if !canonical.starts_with(&canonical_root) {
                        return Err(InfraError::InvalidPath(resolved.to_path_buf()));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(InfraError::Io(e)),
        }
    }

    if resolved.exists() {
        let canonical_target = resolved.canonicalize()?;
        if !canonical_target.starts_with(&canonical_root) {
            return Err(InfraError::InvalidPath(resolved.to_path_buf()));
        }
    }

    Ok(())
}

/// Resolve and contain a file path inside `repo_root` using [`OxployPath`].
///
/// Returns `(normalized_relative_path, contained_absolute_path)`.
///
/// # Errors
///
/// Returns [`InfraError::InvalidPath`] if the path escapes `repo_root` via
/// traversal, absolute paths, NUL bytes, dot-only paths, `.git`, or symlinks.
pub fn contain_repo_file_path(
    repo_root: &Path,
    file_path: &str,
) -> Result<(String, PathBuf), InfraError> {
    let normalized = normalize_patch_file_path(file_path)?;
    let root =
        OxployPath::new(repo_root).map_err(|_| InfraError::InvalidPath(repo_root.to_path_buf()))?;
    let resolved =
        root.resolve(&normalized).map_err(|_| InfraError::InvalidPath(PathBuf::from(file_path)))?;
    verify_no_symlink_escape(root.base(), &resolved)?;
    Ok((normalized, resolved))
}

/// Resolve and contain a directory path inside `repo_root` using [`OxployPath`].
///
/// Returns `(normalized_relative_path, contained_absolute_path)`.
///
/// # Errors
///
/// Returns [`InfraError::InvalidPath`] if the path escapes `repo_root`.
pub fn contain_repo_dir_path(
    repo_root: &Path,
    sub_path: Option<&str>,
) -> Result<(String, PathBuf), InfraError> {
    let normalized = normalize_repo_dir_path(sub_path)?;
    let root =
        OxployPath::new(repo_root).map_err(|_| InfraError::InvalidPath(repo_root.to_path_buf()))?;
    let resolved = if normalized.is_empty() {
        root.base().to_path_buf()
    } else {
        root.resolve(&normalized)
            .map_err(|_| InfraError::InvalidPath(PathBuf::from(sub_path.unwrap_or_default())))?
    };
    verify_no_symlink_escape(root.base(), &resolved)?;
    Ok((normalized, resolved))
}

/// Apply all enabled patches for an application to the cloned repository on disk.
///
/// This must be called **after** `clone_repo_with_branch` and **before**
/// `dispatch_build` so that patched files are picked up during the build.
///
/// # Workflow per patch
///
/// | patch_type | Action                                                                 |
/// |------------|------------------------------------------------------------------------|
/// | `Create`   | Create parent directories, write `content` to `repo_path/file_path`.    |
/// | `Update`   | Create parent directories, write `content` to `repo_path/file_path`.    |
/// | `Delete`   | Remove the file at `repo_path/file_path` (no-op if it does not exist). |
///
/// # Errors
///
/// Returns `InfraError` if a create/update patch cannot be written, or if a
/// delete patch fails (e.g. permission error). A failure on one patch does
/// **not** roll back previously applied patches -- this matches Dokploy's
/// behaviour of generating sequential shell commands.
#[instrument(skip(db), fields(repo_path = %repo_path.display(), application_id = %application_id))]
pub async fn apply_patches(
    repo_path: &Path,
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<u32, InfraError> {
    let patches = PatchEntity::find()
        .filter(patch::Column::ApplicationId.eq(application_id))
        .filter(patch::Column::Enabled.eq(true))
        .all(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to query patches: {e}")))?;

    #[allow(clippy::cast_possible_truncation)]
    let count = patches.len() as u32;
    if count == 0 {
        info!("no enabled patches to apply");
        return Ok(0);
    }

    info!(count, "applying patches to repository");

    let mut applied = 0u32;
    for p in &patches {
        let (_normalized, target) = contain_repo_file_path(repo_path, &p.file_path)?;

        match p.patch_type {
            PatchType::Create | PatchType::Update => match write_patch_file(&target, &p.content) {
                Ok(()) => {
                    info!(
                        patch_id = %p.patch_id,
                        file_path = %p.file_path,
                        patch_type = ?p.patch_type,
                        "applied patch"
                    );
                    applied += 1;
                }
                Err(e) => {
                    warn!(
                        patch_id = %p.patch_id,
                        file_path = %p.file_path,
                        error = %e,
                        "failed to apply patch"
                    );
                    return Err(e);
                }
            },
            PatchType::Delete => match delete_patch_file(&target) {
                Ok(()) => {
                    info!(
                        patch_id = %p.patch_id,
                        file_path = %p.file_path,
                        "deleted file via patch"
                    );
                    applied += 1;
                }
                Err(e) => {
                    warn!(
                        patch_id = %p.patch_id,
                        file_path = %p.file_path,
                        error = %e,
                        "failed to delete file via patch"
                    );
                    return Err(e);
                }
            },
        }
    }

    info!(applied, total = count, "finished applying patches");
    Ok(applied)
}

/// Apply all enabled patches for a compose deployment to the cloned repository on disk.
///
/// Identical to [`apply_patches`] but filters by `composeId` instead of `applicationId`.
#[instrument(skip(db), fields(repo_path = %repo_path.display(), compose_id = %compose_id))]
pub async fn apply_patches_for_compose(
    repo_path: &Path,
    db: &DatabaseConnection,
    compose_id: &str,
) -> Result<u32, InfraError> {
    let patches = PatchEntity::find()
        .filter(patch::Column::ComposeId.eq(compose_id))
        .filter(patch::Column::Enabled.eq(true))
        .all(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to query patches: {e}")))?;

    #[allow(clippy::cast_possible_truncation)]
    let count = patches.len() as u32;
    if count == 0 {
        info!("no enabled patches to apply for compose");
        return Ok(0);
    }

    info!(count, "applying patches to compose repository");

    let mut applied = 0u32;
    for p in &patches {
        let (_normalized, target) = contain_repo_file_path(repo_path, &p.file_path)?;

        match p.patch_type {
            PatchType::Create | PatchType::Update => match write_patch_file(&target, &p.content) {
                Ok(()) => {
                    info!(
                        patch_id = %p.patch_id,
                        file_path = %p.file_path,
                        patch_type = ?p.patch_type,
                        "applied compose patch"
                    );
                    applied += 1;
                }
                Err(e) => {
                    warn!(
                        patch_id = %p.patch_id,
                        file_path = %p.file_path,
                        error = %e,
                        "failed to apply compose patch"
                    );
                    return Err(e);
                }
            },
            PatchType::Delete => match delete_patch_file(&target) {
                Ok(()) => {
                    info!(
                        patch_id = %p.patch_id,
                        file_path = %p.file_path,
                        "deleted file via compose patch"
                    );
                    applied += 1;
                }
                Err(e) => {
                    warn!(
                        patch_id = %p.patch_id,
                        file_path = %p.file_path,
                        error = %e,
                        "failed to delete file via compose patch"
                    );
                    return Err(e);
                }
            },
        }
    }

    info!(applied, total = count, "finished applying compose patches");
    Ok(applied)
}

/// Apply a single patch (create/update) to the filesystem.
fn write_patch_file(target: &Path, content: &str) -> Result<(), InfraError> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(target, content)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Patch-repo file access (apps-builds task 8)
// ---------------------------------------------------------------------------

/// List all files under a cloned repository directory (relative,
/// forward-slash paths, `.git` excluded).
///
/// Maps to: dokploy/packages/server/src/services/patch-repo.ts
/// (`readDirectory` / file listing used by the code editor).
#[instrument(skip_all, fields(repo_path = %repo_path.display()))]
pub fn list_repo_files(repo_path: &Path) -> Result<Vec<String>, InfraError> {
    if !repo_path.is_dir() {
        return Err(InfraError::OperationFailed(format!(
            "repository path is not a directory: {}",
            repo_path.display()
        )));
    }
    let mut files = Vec::new();
    visit_files(repo_path, repo_path, &mut files)?;
    files.sort();
    Ok(files)
}

/// Recursive walker backing [`list_repo_files`].
fn visit_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), InfraError> {
    let entries = std::fs::read_dir(dir)?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if name == ".git" {
            continue;
        }
        if path.is_dir() {
            visit_files(root, &path, out)?;
        } else if let Some(rel) = path.strip_prefix(root).ok().and_then(|p| p.to_str()) {
            out.push(rel.replace('\\', "/"));
        }
    }
    Ok(())
}

/// Read a single file from a cloned repository by relative path.
///
/// Returns `None` when the path escapes the repository root, points at a
/// directory, or does not exist — the editor treats that as an empty file
/// (same as upstream `readFile`).
#[instrument(skip_all, fields(repo_path = %repo_path.display(), file_path = %file_path))]
pub fn read_repo_file(repo_path: &Path, file_path: &str) -> Option<String> {
    match read_repo_file_contained(repo_path, file_path) {
        Ok(Some((_normalized, content))) => Some(content),
        Ok(None) | Err(_) => None,
    }
}

/// Read a single file from a cloned repository with strict [`OxployPath`]
/// containment, distinguishing path traversal errors from missing files.
///
/// Returns:
/// - `Ok(Some((normalized_path, content)))` when the file exists and is valid UTF-8.
/// - `Ok(None)` when the path is valid and contained, but the file does not exist.
/// - `Err(InfraError::InvalidPath(_))` when the path escapes `repo_root` or names a directory.
/// - `Err(InfraError::OperationFailed(_))` when the file is not valid UTF-8 text.
///
/// # Errors
///
/// See above.
#[instrument(skip_all, fields(repo_path = %repo_path.display(), file_path = %file_path))]
pub fn read_repo_file_contained(
    repo_path: &Path,
    file_path: &str,
) -> Result<Option<(String, String)>, InfraError> {
    let (normalized, target) = contain_repo_file_path(repo_path, file_path)?;
    match std::fs::symlink_metadata(&target) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(InfraError::Io(e)),
    }
    if target.is_dir() {
        return Err(InfraError::InvalidPath(PathBuf::from(file_path)));
    }
    let bytes = std::fs::read(&target)?;
    let content = String::from_utf8(bytes).map_err(|_| {
        InfraError::OperationFailed(format!("file '{normalized}' is not UTF-8 text"))
    })?;
    Ok(Some((normalized, content)))
}

/// List directory entries inside a cloned patch working copy with strict
/// [`OxployPath`] containment.
///
/// Entries are sorted with directories first, then alphabetically by name.
/// `.git` and symlinks pointing outside `repo_root` are excluded.
///
/// # Errors
///
/// Returns [`InfraError::InvalidPath`] if `sub_path` escapes `repo_root` or
/// points at a non-directory, or [`InfraError::Io`] if the directory cannot be
/// read.
#[instrument(skip_all, fields(repo_path = %repo_path.display(), sub_path = ?sub_path, recursive))]
pub fn list_repo_directory(
    repo_path: &Path,
    sub_path: Option<&str>,
    recursive: bool,
) -> Result<(String, Vec<RepoDirectoryEntry>), InfraError> {
    let (normalized, target_dir) = contain_repo_dir_path(repo_path, sub_path)?;
    let canonical_root = repo_path.canonicalize()?;
    if !target_dir.is_dir() {
        return Err(InfraError::InvalidPath(target_dir));
    }
    let entries = read_dir_entries(&canonical_root, &target_dir, &normalized, recursive, 0)?;
    Ok((normalized, entries))
}

fn read_dir_entries(
    canonical_root: &Path,
    dir: &Path,
    rel_prefix: &str,
    recursive: bool,
    depth: usize,
) -> Result<Vec<RepoDirectoryEntry>, InfraError> {
    if depth > MAX_REPO_WALK_DEPTH {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    for entry_res in std::fs::read_dir(dir)? {
        let entry = entry_res?;
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else { continue };
        if name == ".git" {
            continue;
        }
        let path = entry.path();
        let Ok(canonical_entry) = path.canonicalize() else {
            // Skip dangling symlinks so browsing never leaks or crashes.
            continue;
        };
        if !canonical_entry.starts_with(canonical_root) {
            // Skip symlinks pointing outside the working copy.
            continue;
        }
        let is_directory = canonical_entry.is_dir();
        let rel_path =
            if rel_prefix.is_empty() { name.to_owned() } else { format!("{rel_prefix}/{name}") };
        let children = if is_directory && recursive {
            Some(read_dir_entries(canonical_root, &path, &rel_path, true, depth + 1)?)
        } else {
            None
        };
        entries.push(RepoDirectoryEntry {
            name: name.to_owned(),
            path: rel_path,
            entry_type: if is_directory { "directory".to_owned() } else { "file".to_owned() },
            is_directory,
            children,
        });
    }

    entries.sort_by(|a, b| b.is_directory.cmp(&a.is_directory).then_with(|| a.name.cmp(&b.name)));
    Ok(entries)
}

/// Delete a single file (delete patch). Silently succeeds if the file does not exist.
fn delete_patch_file(target: &Path) -> Result<(), InfraError> {
    if target.exists() {
        std::fs::remove_file(target)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // write_patch_file
    // -----------------------------------------------------------------------

    #[test]
    fn test_write_patch_file_creates_file() {
        let dir = std::env::temp_dir().join("oxploy-test-patch-write");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let target = dir.join("subdir").join("hello.txt");
        write_patch_file(&target, "hello world").unwrap();

        let content = std::fs::read_to_string(&target).unwrap();
        assert_eq!(content, "hello world");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_write_patch_file_creates_nested_directories() {
        let dir = std::env::temp_dir().join("oxploy-test-patch-nested");
        let _ = std::fs::remove_dir_all(&dir);

        let target = dir.join("a").join("b").join("c").join("file.txt");
        write_patch_file(&target, "deep content").unwrap();

        let content = std::fs::read_to_string(&target).unwrap();
        assert_eq!(content, "deep content");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_write_patch_file_overwrites_existing() {
        let dir = std::env::temp_dir().join("oxploy-test-patch-overwrite");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let target = dir.join("config.yml");
        write_patch_file(&target, "v1").unwrap();
        write_patch_file(&target, "v2").unwrap();

        let content = std::fs::read_to_string(&target).unwrap();
        assert_eq!(content, "v2");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_write_patch_file_empty_content() {
        let dir = std::env::temp_dir().join("oxploy-test-patch-empty");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let target = dir.join("empty.txt");
        write_patch_file(&target, "").unwrap();

        let content = std::fs::read_to_string(&target).unwrap();
        assert_eq!(content, "");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // -----------------------------------------------------------------------
    // delete_patch_file
    // -----------------------------------------------------------------------

    #[test]
    fn test_delete_patch_file_removes_existing() {
        let dir = std::env::temp_dir().join("oxploy-test-patch-delete");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let target = dir.join("to-delete.txt");
        std::fs::write(&target, "bye").unwrap();
        assert!(target.exists());

        delete_patch_file(&target).unwrap();
        assert!(!target.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_delete_patch_file_nonexistent_is_ok() {
        let target = std::path::PathBuf::from("/nonexistent/path/to/file.txt");
        // Should not error -- silently succeeds
        delete_patch_file(&target).unwrap();
    }

    // -----------------------------------------------------------------------
    // list_repo_files / read_repo_file (patch-repo workflow)
    // -----------------------------------------------------------------------

    fn make_repo_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("oxploy-test-patch-repo-{}", ulid_like()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git").join("objects")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src").join("main.rs"), "fn main() {}").unwrap();
        std::fs::write(dir.join("README.md"), "# hello").unwrap();
        std::fs::write(dir.join(".git").join("HEAD"), "ref: refs/heads/main").unwrap();
        dir
    }

    fn ulid_like() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        format!("{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos())
    }

    #[test]
    fn test_list_repo_files_excludes_git_and_is_relative() {
        let dir = make_repo_dir();
        let files = list_repo_files(&dir).unwrap();
        assert_eq!(files, vec!["README.md".to_string(), "src/main.rs".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_list_repo_files_rejects_non_directory() {
        assert!(list_repo_files(std::path::Path::new("/nonexistent/repo")).is_err());
    }

    #[test]
    fn test_read_repo_file_returns_content() {
        let dir = make_repo_dir();
        let content = read_repo_file(&dir, "src/main.rs");
        assert_eq!(content.as_deref(), Some("fn main() {}"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_read_repo_file_rejects_traversal_and_missing() {
        let dir = make_repo_dir();
        // Escape the repo root.
        assert_eq!(read_repo_file(&dir, "../../etc/passwd"), None);
        // Missing file.
        assert_eq!(read_repo_file(&dir, "src/missing.rs"), None);
        // Directory, not a file.
        assert_eq!(read_repo_file(&dir, "src"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
