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
            PatchType::Create | PatchType::Update => {
                match write_patch_file(&target, &p.content) {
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
                }
            }
            PatchType::Delete => {
                match delete_patch_file(&target) {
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
                }
            }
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
            PatchType::Create | PatchType::Update => {
                match write_patch_file(&target, &p.content) {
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
                }
            }
            PatchType::Delete => {
                match delete_patch_file(&target) {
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
                }
            }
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
}
