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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use oxploy_domain::build_preset::Framework;
    use oxploy_domain::types::BuildType;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A fixture checkout of one test, removed first: this crate has no
    /// tempfile in dev-dependencies.
    fn fixture(tag: &str, files: &[(&str, &str)]) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir()
            .join(format!("oxploy-preset-test-{tag}-{}-{nanos}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, content) in files {
            let file = root.join(path);
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).expect("fixture dir");
            }
            std::fs::write(&file, content).expect("fixture file");
        }
        root
    }

    fn cleanup(root: &Path) {
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn preset_root_slash_is_the_repository_root() {
        // The build form writes "/" for the root of the repository, so
        // detection in "/" answers what detection in "" answers.
        let root = fixture("root-slash", &[("Dockerfile", "FROM busybox\n")]);
        let at_root = detect_repo(&root, "/").expect("detected at the root slash");
        let at_empty = detect_repo(&root, "").expect("detected at the root");
        cleanup(&root);
        assert_eq!(at_root, at_empty);
    }

    #[test]
    fn preset_detects_nextjs_with_npm_commands() {
        let root = fixture(
            "next",
            &[
                (
                    "package.json",
                    r#"{"dependencies":{"next":"14.2.0"},"scripts":{"build":"next build","start":"next start"}}"#,
                ),
                ("package-lock.json", "{}"),
            ],
        );
        let preset = detect_repo(&root, "").expect("detected");
        cleanup(&root);
        assert_eq!(preset.framework, Framework::NextJs);
        assert_eq!(preset.builder, BuildType::Nixpacks);
        assert_eq!(preset.install_command.as_deref(), Some("npm ci"));
        assert_eq!(preset.build_command.as_deref(), Some("npm run build"));
        assert_eq!(preset.start_command.as_deref(), Some("npm run start"));
    }

    #[test]
    fn preset_detects_vite_as_static_spa() {
        let root = fixture(
            "vite",
            &[
                (
                    "package.json",
                    r#"{"devDependencies":{"vite":"5.0.0"},"scripts":{"build":"vite build"}}"#,
                ),
                ("package-lock.json", "{}"),
            ],
        );
        let preset = detect_repo(&root, "").expect("detected");
        cleanup(&root);
        assert_eq!(preset.framework, Framework::Vite);
        assert_eq!(preset.builder, BuildType::Static);
        assert_eq!(preset.publish_directory.as_deref(), Some("dist"));
        assert!(preset.is_static_spa);
    }

    #[test]
    fn preset_detects_go_rust_and_python() {
        let go = fixture(
            "go",
            &[("go.mod", "module example.com/app\ngo 1.22\n"), ("main.go", "package main\n")],
        );
        let preset = detect_repo(&go, "").expect("detected");
        cleanup(&go);
        assert_eq!(preset.framework, Framework::Go);
        assert_eq!(preset.build_command.as_deref(), Some("go build -o app ."));
        assert_eq!(preset.start_command.as_deref(), Some("./app"));

        let rust = fixture("rust", &[("Cargo.toml", "[package]\nname = \"app\"\n")]);
        let preset = detect_repo(&rust, "").expect("detected");
        cleanup(&rust);
        assert_eq!(preset.framework, Framework::Rust);
        assert_eq!(preset.build_command.as_deref(), Some("cargo build --release"));
        assert_eq!(preset.start_command.as_deref(), Some("target/release/app"));

        let python = fixture("python", &[("requirements.txt", "flask\n")]);
        let preset = detect_repo(&python, "").expect("detected");
        cleanup(&python);
        assert_eq!(preset.framework, Framework::Python);
        assert_eq!(preset.install_command.as_deref(), Some("pip install -r requirements.txt"));
    }

    #[test]
    fn preset_detects_pnpm_workspace_member_from_the_root() {
        let root = fixture(
            "pnpm",
            &[
                ("pnpm-workspace.yaml", "packages:\n  - 'apps/*'\n"),
                ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"),
                (
                    "apps/web/package.json",
                    r#"{"name":"web","scripts":{"build":"tsc","start":"node server.js"}}"#,
                ),
                ("apps/api/package.json", r#"{"name":"api","scripts":{"build":"tsc"}}"#),
            ],
        );
        let preset = detect_repo(&root, "apps/web").expect("detected");
        cleanup(&root);
        assert_eq!(preset.build_path, "");
        assert_eq!(preset.build_command.as_deref(), Some("cd apps/web && pnpm run build"));
        assert_eq!(preset.start_command.as_deref(), Some("cd apps/web && pnpm run start"));
        let workspace = preset.workspace.expect("workspace");
        assert_eq!(workspace.root, "../..");
        assert_eq!(workspace.packages.len(), 1);
        assert_eq!(workspace.packages[0].path, "apps/api");
    }

    #[test]
    fn preset_dockerfile_wins_and_symlinks_are_not_followed() {
        let root = fixture(
            "dockerfile",
            &[
                ("Dockerfile", "FROM busybox\n"),
                ("package.json", r#"{"dependencies":{"next":"14"}}"#),
            ],
        );
        let preset = detect_repo(&root, "").expect("detected");
        assert_eq!(preset.framework, Framework::Dockerfile);
        assert_eq!(preset.dockerfile.as_deref(), Some("Dockerfile"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("package.json"), root.join("linked.json"))
                .expect("link");
            let outside = fixture("outside", &[("secret.json", "{}")]);
            std::os::unix::fs::symlink(outside.join("secret.json"), root.join("escape.json"))
                .expect("link");
            let preset = detect_repo(&root, "").expect("detected");
            assert_eq!(preset.framework, Framework::Dockerfile);
            cleanup(&outside);
        }
        cleanup(&root);
    }
}
