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

#![allow(clippy::missing_errors_doc)]

use std::path::Path;

use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use tracing::{info, instrument, warn};

use crate::db::entities::enums::PatchType;
use crate::db::entities::patch::{self, Entity as PatchEntity};
use crate::error::InfraError;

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
        let target = repo_path.join(&p.file_path);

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
        let target = repo_path.join(&p.file_path);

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
    // Reject traversal: the joined path must stay inside the repo root.
    let target = repo_path.join(file_path);
    let canonical_root = repo_path.canonicalize().ok()?;
    let canonical_target = target.canonicalize().ok()?;
    if !canonical_target.starts_with(&canonical_root) || !canonical_target.is_file() {
        return None;
    }
    std::fs::read_to_string(canonical_target).ok()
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
#[allow(clippy::unwrap_used)]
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
        assert!(content.is_empty());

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
