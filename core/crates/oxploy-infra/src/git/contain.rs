//! Paths that have to stay inside a clone.

use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use tokio::io::AsyncWriteExt;

use super::patch::verify_no_symlink_escape;
use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::server::context::{FileApi, ServerContext};

const GUARD_CHUNK: usize = 100;

fn invalid(path: impl Into<PathBuf>) -> InfraError {
    InfraError::InvalidPath(path.into())
}

/// Join `raw` onto the repository-relative directory `base` without touching
/// the filesystem. A leading `/` in `raw` means "below `base`", and `..` may
/// climb no higher than the repository root.
///
/// # Errors
///
/// [`InfraError::InvalidPath`] when the result would leave the repository.
pub fn inside_repo(base: &str, raw: &str) -> Result<String, InfraError> {
    if raw.contains('\0') {
        return Err(invalid(raw));
    }
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for component in Path::new(raw.trim_start_matches('/')).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => parts.push(part.to_str().ok_or_else(|| invalid(raw))?),
            Component::ParentDir => {
                parts.pop().ok_or_else(|| invalid(raw))?;
            }
            Component::RootDir | Component::Prefix(_) => return Err(invalid(raw)),
        }
    }
    Ok(parts.join("/"))
}

/// Resolve `raw` below `base`, a directory of the clone at `root`, refusing
/// `..` and symlinks that lead out of the clone.
///
/// # Errors
///
/// [`InfraError::InvalidPath`] when the path leaves the clone.
pub fn contain_in_clone(root: &Path, base: &Path, raw: &str) -> Result<PathBuf, InfraError> {
    let base = base.strip_prefix(root).map_err(|_| invalid(base))?;
    let base = base.to_str().ok_or_else(|| invalid(base))?;
    let relative = inside_repo(base, raw)?;
    let resolved = if relative.is_empty() { root.to_path_buf() } else { root.join(relative) };
    verify_no_symlink_escape(root, &resolved)?;
    Ok(resolved)
}

/// Read a text file of the clone at `root` without following a symlink out of it.
///
/// # Errors
///
/// [`InfraError::InvalidPath`] for a path that leaves the clone, and
/// [`InfraError::Io`] when the file cannot be read.
pub async fn read_contained(root: &Path, raw: &str) -> Result<String, InfraError> {
    let path = contain_in_clone(root, root, raw)?;
    tokio::fs::read_to_string(path).await.map_err(InfraError::Io)
}

/// Write a file of the directory `root` on this host with `mode`, refusing a
/// symlink that leads out of `root`.
///
/// # Errors
///
/// [`InfraError::InvalidPath`] for a path that leaves `root`, and
/// [`InfraError::Io`] when the file cannot be written.
pub async fn write_contained(
    root: &Path,
    raw: &str,
    data: &[u8],
    mode: u32,
) -> Result<PathBuf, InfraError> {
    tokio::fs::create_dir_all(root).await.map_err(InfraError::Io)?;
    let path = contain_in_clone(root, root, raw)?;
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(InfraError::Io)?;
    }
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(mode);
    let mut file = options.open(&path).await.map_err(InfraError::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(mode))
            .await
            .map_err(InfraError::Io)?;
    }
    file.write_all(data).await.map_err(InfraError::Io)?;
    file.flush().await.map_err(InfraError::Io)?;
    Ok(path)
}

/// Keep other users of this host out of `dir`, whose files containers reach
/// through their own bind mounts.
///
/// # Errors
///
/// [`InfraError::Io`] when the mode cannot be set.
pub async fn make_private_dir(dir: &Path) -> Result<(), InfraError> {
    tokio::fs::create_dir_all(dir).await.map_err(InfraError::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        tokio::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .await
            .map_err(InfraError::Io)?;
    }
    Ok(())
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn guard_script(root: &str, files: &[(String, Option<u32>)]) -> String {
    let mut script = format!(
        "set -e\n\
         root={root}\n\
         mkdir -p -- \"$root\"\n\
         real=$(readlink -f -- \"$root\")\n\
         check() {{\n\
         c=$1\n\
         while [ \"$c\" != \"$root\" ] && [ \"$c\" != / ]; do\n\
         if [ -L \"$c\" ]; then\n\
         [ -e \"$c\" ] || {{ echo \"refusing to write through the link $c\" >&2; exit 3; }}\n\
         case \"$(readlink -f -- \"$c\")/\" in \"$real\"/*) ;; *) echo \"refusing to write through the link $c\" >&2; exit 3 ;; esac\n\
         fi\n\
         c=$(dirname -- \"$c\")\n\
         done\n\
         }}\n",
        root = quote(root),
    );
    for (path, mode) in files {
        let path = quote(path);
        let _ = writeln!(script, "check {path}\nmkdir -p -- \"$(dirname -- {path})\"");
        if let Some(mode) = mode {
            let _ = writeln!(
                script,
                "[ -e {path} ] || (umask 077; : > {path})\nchmod {mode:o} -- {path}"
            );
        }
    }
    script
}

async fn run(server: &ServerContext, script: &str) -> Result<(), InfraError> {
    let output = server.executor().exec(script).await?;
    if output.success() {
        Ok(())
    } else {
        Err(InfraError::OperationFailed(format!(
            "failed to prepare files on the server: {}",
            output.stderr.trim()
        )))
    }
}

/// Write files below `root` on the server of `server`.
///
/// A symlink that leads out of `root` is refused. Each file is a path relative to `root`, its content and
/// its mode; without a mode an existing file keeps its own.
///
/// # Errors
///
/// [`InfraError`] for a path that leaves `root` or a failed write.
pub async fn write_on_server(
    server: &ServerContext,
    root: &Path,
    files: &[(String, Vec<u8>, Option<u32>)],
) -> Result<(), InfraError> {
    if server.is_local() {
        for (path, data, mode) in files {
            write_contained(root, path, data, mode.unwrap_or(0o644)).await?;
        }
        return Ok(());
    }
    let root_text = root.to_str().ok_or_else(|| invalid(root))?;
    for chunk in files.chunks(GUARD_CHUNK) {
        let mut targets = Vec::with_capacity(chunk.len());
        for (path, _, mode) in chunk {
            let relative = inside_repo("", path)?;
            targets.push((format!("{root_text}/{relative}"), *mode));
        }
        run(server, &guard_script(root_text, &targets)).await?;
        for ((_, data, _), (target, _)) in chunk.iter().zip(&targets) {
            server.files().write(Path::new(target), data).await?;
        }
    }
    Ok(())
}

/// [`make_private_dir`] on the server of `server`.
///
/// # Errors
///
/// [`InfraError`] when the directory cannot be made.
pub async fn make_private_dir_on(server: &ServerContext, dir: &Path) -> Result<(), InfraError> {
    if server.is_local() {
        return make_private_dir(dir).await;
    }
    let dir = quote(dir.to_str().ok_or_else(|| invalid(dir))?);
    run(server, &format!("mkdir -p -- {dir} && chmod 700 -- {dir}")).await
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    fn tree() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("clone");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(root.join("app/docker")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret"), "host").unwrap();
        symlink(outside.join("secret"), root.join(".env")).unwrap();
        symlink(&outside, root.join("out")).unwrap();
        symlink(outside.join("missing"), root.join("dangling")).unwrap();
        symlink("docker", root.join("app/in")).unwrap();
        (dir, root, outside)
    }

    #[test]
    fn a_path_may_climb_only_as_far_as_the_repository_root() {
        assert_eq!(inside_repo("app/web", "../..").unwrap(), "");
        assert_eq!(inside_repo("", "/dist").unwrap(), "dist");
        assert_eq!(inside_repo("a", "./b/../c").unwrap(), "a/c");
        assert!(inside_repo("", "..").is_err());
        assert!(inside_repo("app", "../../etc").is_err());
    }

    #[test]
    fn symlinks_that_leave_the_clone_are_refused() {
        let (_dir, root, _) = tree();
        for path in [".env", "out", "out/secret", "out/new", "dangling", "../outside"] {
            assert!(contain_in_clone(&root, &root, path).is_err(), "{path}");
        }
        assert!(contain_in_clone(&root, &root.join("app"), "in/Dockerfile").is_ok());
        assert_eq!(contain_in_clone(&root, &root.join("app"), "..").unwrap(), root);
    }

    #[tokio::test]
    async fn writes_and_reads_stay_in_the_clone_and_get_their_mode() {
        let (_dir, root, outside) = tree();
        assert!(write_contained(&root, ".env", b"x", 0o600).await.is_err());
        assert!(write_contained(&root, "out/new", b"x", 0o600).await.is_err());
        assert!(read_contained(&root, ".env").await.is_err());
        assert_eq!(std::fs::read_to_string(outside.join("secret")).unwrap(), "host");
        assert!(!outside.join("new").exists());

        let path = write_contained(&root, "app/.env", b"A=1", 0o600).await.unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(read_contained(&root, "app/.env").await.unwrap(), "A=1");
    }

    fn sh(script: &str) -> bool {
        std::process::Command::new("sh").arg("-c").arg(script).status().unwrap().success()
    }

    #[test]
    fn the_server_script_refuses_links_out_and_sets_modes() {
        let (_dir, root, outside) = tree();
        let root_text = root.to_str().unwrap().to_owned();
        let at = |rel: &str| format!("{root_text}/{rel}");
        for path in [".env", "out/new", "dangling"] {
            assert!(!sh(&guard_script(&root_text, &[(at(path), Some(0o600))])), "{path}");
        }
        assert_eq!(std::fs::read_to_string(outside.join("secret")).unwrap(), "host");

        let script = guard_script(&root_text, &[(at("new/it's .env"), Some(0o600))]);
        assert!(sh(&script));
        let made = std::fs::metadata(root.join("new/it's .env")).unwrap();
        assert_eq!(made.permissions().mode() & 0o777, 0o600);
        assert!(sh(&guard_script(&root_text, &[(at("app/in/file"), None)])));
    }
}
