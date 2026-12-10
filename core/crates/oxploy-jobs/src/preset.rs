//! A repository on disk as the build presets read it (P05.S15, BLD-024).
//!
//! [`detect_repo`] gives [`oxploy_domain::build_preset::detect_build_preset`]
//! a checkout's files, and [`env_example_in`] reads the example environment of
//! one of its directories (P15.S06, ENV-012). Both read small files only,
//! never follow a symlink and never leave the checkout, so a repository cannot
//! make the panel read something else on its host.

use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use oxploy_domain::build_preset::{BuildPreset, PresetError, RepoEntry, RepoView};
use oxploy_domain::env_example::EnvExample;

/// The most that is read of one file. No file the detector parses is near
/// this size; one that is larger is left alone.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// A checkout of a repository.
#[derive(Debug)]
struct RepoOnDisk<'a> {
    root: &'a Path,
}

impl RepoView for RepoOnDisk<'_> {
    fn read(&self, path: &str) -> Option<String> {
        let file = self.resolve(path)?;
        // `symlink_metadata`: a link in the checkout is not followed.
        if !std::fs::symlink_metadata(&file).ok()?.file_type().is_file() {
            return None;
        }
        let mut text = String::new();
        let read = std::fs::File::open(file)
            .ok()?
            .take(MAX_FILE_BYTES + 1)
            .read_to_string(&mut text)
            .ok()?;
        (read as u64 <= MAX_FILE_BYTES).then_some(text)
    }

    fn exists(&self, path: &str) -> bool {
        self.resolve(path).is_some_and(|file| {
            std::fs::symlink_metadata(file)
                .is_ok_and(|meta| meta.file_type().is_file() || meta.file_type().is_dir())
        })
    }

    fn entries(&self, dir: &str) -> Vec<RepoEntry> {
        let Some(dir) = self.resolve(dir) else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                // A link is neither a file nor a directory here.
                let kind = entry.file_type().ok()?;
                let is_dir = if kind.is_dir() {
                    true
                } else if kind.is_file() {
                    false
                } else {
                    return None;
                };
                Some(RepoEntry { name: entry.file_name().to_string_lossy().into_owned(), is_dir })
            })
            .collect()
    }
}

impl RepoOnDisk<'_> {
    /// A path of the repository as a path under the checkout, or `None` when
    /// it is not made of plain names.
    fn resolve(&self, path: &str) -> Option<PathBuf> {
        let mut full = self.root.to_path_buf();
        for component in Path::new(path).components() {
            match component {
                Component::Normal(name) => full.push(name),
                Component::CurDir => {}
                _ => return None,
            }
        }
        Some(full)
    }
}

/// Detect what the application in `dir` of a checkout should be built with.
///
/// `dir` is relative to the root of the checkout, `/`-separated, and empty
/// for the root itself. A checkout that does not exist, or a directory that
/// is not in it, reads as a repository with nothing the detector knows.
///
/// # Errors
///
/// [`PresetError::OutsideRepository`] when `dir` is absolute or climbs out
/// of the checkout.
pub fn detect_repo(root: &Path, dir: &str) -> Result<BuildPreset, PresetError> {
    oxploy_domain::build_preset::detect_build_preset(&RepoOnDisk { root }, dir)
}

/// The example environment of one directory of a checkout (P15.S06, ENV-012).
///
/// It is the file named as
/// [`oxploy_domain::env_example::ENV_EXAMPLE_FILE_NAMES`] that is directly
/// inside `dir`, read to prefill the variables of a resource. `dir` is
/// relative to the root of the checkout, as for [`detect_repo`]. A directory
/// that is not in the checkout, or one with no such file, has none.
#[must_use]
pub fn env_example_in(root: &Path, dir: &str) -> Option<EnvExample> {
    oxploy_domain::env_example::read_env_example(&RepoOnDisk { root }, dir)
}
