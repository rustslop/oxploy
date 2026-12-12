//! The file browser of a Docker volume (DCK-007).
//!
//! Each operation runs one command in a throwaway container
//! ([`DockerClient::run_volume_helper`]) that has the volume mounted at
//! [`VOLUME_MOUNT`] and nothing else of the host, and that is removed once the
//! command has ended. A path is held inside the volume twice: by
//! [`contained_path`], before anything is started, and in the container, where
//! it is followed through its symbolic links and has to stay under the mount.
//!
//! The four operations follow Dokploy (`listVolumeFiles`, `readVolumeFile`,
//! `writeVolumeFile` and `deleteVolumeFile`,
//! packages/server/src/services/docker-volume.ts).

use tracing::instrument;

use super::DockerClient;
use crate::error::InfraError;

/// Where the helper container mounts the volume.
pub const VOLUME_MOUNT: &str = "/__volume";

/// The image of the helper container.
pub const HELPER_IMAGE: &str = "busybox:stable";

/// The largest file the browser reads (its first bytes) or writes.
pub const MAX_FILE_BYTES: usize = 512 * 1024;

/// How much of the helper container's standard output is kept.
const STDOUT_LIMIT: usize = 1024 * 1024;

/// The longest path the browser takes, in bytes.
const MAX_PATH_LEN: usize = 4096;

/// How the helper container says that nothing of that name is in the volume.
const EXIT_NOT_FOUND: i64 = 3;

/// How it says that there is something of that name, but not of the kind the operation needs.
const EXIT_WRONG_KIND: i64 = 4;

/// How it says that the path leads out of the volume through a symbolic link.
const EXIT_OUTSIDE: i64 = 5;

/// The read script names [`MAX_FILE_BYTES`] in its text.
const _: () = assert!(MAX_FILE_BYTES == 512 * 1024);

const LIST_SCRIPT: &str = concat!(
    r#"f="$1""#,
    "\n",
    r#"[ -d "$f" ] || { [ -e "$f" ] && exit 4; exit 3; }"#,
    "\n",
    r#"case "$(readlink -f "$f")" in /__volume|/__volume/*) ;; *) exit 5 ;; esac"#,
    "\n",
    r#"ls -1Ap "$f""#,
);

const READ_SCRIPT: &str = concat!(
    r#"f="$1""#,
    "\n",
    r#"[ -e "$f" ] || exit 3"#,
    "\n",
    r#"[ -f "$f" ] || exit 4"#,
    "\n",
    r#"case "$(readlink -f "$f")" in /__volume|/__volume/*) ;; *) exit 5 ;; esac"#,
    "\n",
    r#"size=$(wc -c < "$f") || exit 1"#,
    "\n",
    r#"head -c 524288 "$f" | base64 | tr -d '\n'"#,
    "\n",
    r#"printf '\n%s\n' "$size""#,
);

const WRITE_SCRIPT: &str = concat!(
    r#"f="$1""#,
    "\n",
    r#"[ -d "$(dirname "$f")" ] || exit 3"#,
    "\n",
    r#"if [ -e "$f" ] || [ -L "$f" ]; then [ -f "$f" ] || exit 4; fi"#,
    "\n",
    r#"case "$(readlink -f "$f")" in /__volume/*) ;; *) exit 5 ;; esac"#,
    "\n",
    r#"cat > "$f""#,
);

const DELETE_SCRIPT: &str = concat!(
    r#"f="$1""#,
    "\n",
    r#"{ [ -e "$f" ] || [ -L "$f" ]; } || exit 3"#,
    "\n",
    r#"case "$(readlink -f "$f")" in /__volume/*) ;; *) exit 5 ;; esac"#,
    "\n",
    r#"rm -rf "$f""#,
);

/// Why an operation of the browser did nothing.
#[derive(Debug, thiserror::Error)]
pub enum VolumeFileError {
    /// The path is empty, relative, too long, holds a null byte or a `..`, or the name is not
    /// one Docker gives a volume.
    #[error("invalid path or volume name: {0}")]
    InvalidInput(String),
    /// The path leads out of the volume through a symbolic link.
    #[error("{0} leads out of the volume through a symbolic link")]
    OutsideVolume(String),
    /// Nothing of that name is in the volume.
    #[error("nothing named {0} is in the volume")]
    NotFound(String),
    /// There is something of that name, but not of the kind the operation needs.
    #[error("{0}")]
    WrongKind(String),
    /// The file is larger than [`MAX_FILE_BYTES`].
    #[error("the file is larger than the {MAX_FILE_BYTES} bytes the browser reads or writes")]
    TooLarge,
    /// The helper container failed or said nothing useful.
    #[error("{0}")]
    Failed(String),
    /// Docker could not be asked.
    #[error(transparent)]
    Infra(Box<InfraError>),
}

/// One entry of a directory in a volume.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct VolumeFileEntry {
    /// Name of the entry.
    pub name: String,
    /// Its path from the root of the volume.
    pub path: String,
    /// Whether it is a directory.
    pub is_directory: bool,
}

/// A directory of a volume as the browser lists it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct VolumeListing {
    /// Name of the volume.
    pub volume: String,
    /// The directory listed, from the root of the volume.
    pub path: String,
    /// Its entries: directories first, then by name.
    pub entries: Vec<VolumeFileEntry>,
    /// Whether entries were left out because the directory was too large to list at once.
    pub truncated: bool,
}

/// A file of a volume as the browser reads it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct VolumeFile {
    /// Name of the volume.
    pub volume: String,
    /// The file, from the root of the volume.
    pub path: String,
    /// The first bytes of the file, base64-encoded.
    pub content: String,
    /// How large the file is.
    pub size: usize,
    /// Whether `content` is only the beginning of the file.
    pub truncated: bool,
}

/// Whether `name` is a name Docker gives a volume: one to 255 letters, digits, `.`, `_` or `-`.
#[must_use]
pub fn is_volume_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// Check a path given to the browser and return it in normal form: `/a/b`, and `/` for the root of
/// the volume.
///
/// Empty parts and `.` are dropped. A path that does not start with `/`, that is longer than 4096
/// bytes or that holds a null byte, a backslash or `..` is refused.
pub fn contained_path(path: &str) -> Result<String, VolumeFileError> {
    if path.is_empty() {
        return Err(VolumeFileError::InvalidInput("the path is empty".to_owned()));
    }
    if path.len() > MAX_PATH_LEN {
        return Err(VolumeFileError::InvalidInput(format!(
            "the path is longer than {MAX_PATH_LEN} bytes"
        )));
    }
    if path.contains('\0') {
        return Err(VolumeFileError::InvalidInput("the path holds a null byte".to_owned()));
    }
    if !path.starts_with('/') {
        return Err(VolumeFileError::InvalidInput("the path has to start with /".to_owned()));
    }
    if path.contains('\\') {
        return Err(VolumeFileError::InvalidInput("the path holds a backslash".to_owned()));
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(VolumeFileError::InvalidInput(
                    "the path may not contain ..".to_owned(),
                ));
            }
            other => parts.push(other),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

/// Refuse a name Docker would not give a volume.
fn check_volume(volume: &str) -> Result<(), VolumeFileError> {
    if is_volume_name(volume) {
        Ok(())
    } else {
        Err(VolumeFileError::InvalidInput(format!("{volume} is not the name of a Docker volume")))
    }
}

/// The path of `entry` in the directory `dir` (`/` is the root of the volume).
fn entry_path(dir: &str, entry: &str) -> String {
    if dir == "/" { format!("/{entry}") } else { format!("{dir}/{entry}") }
}

/// Run `script` on `path` of `volume` in the helper container and return what it wrote.
///
/// `kind` names what the operation needs the path to be, for the error when it is something else.
async fn run(
    docker: &DockerClient,
    volume: &str,
    path: &str,
    kind: &str,
    read_only: bool,
    script: &str,
    stdin: Option<Vec<u8>>,
) -> Result<(String, bool), VolumeFileError> {
    // The helper mounts the volume by name, and Docker makes an empty volume of
    // a name it does not know: so the volume is looked for first.
    match docker.inspect_volume(volume).await {
        Ok(_) => {}
        Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })) => return Err(VolumeFileError::NotFound(format!("volume {volume}"))),
        Err(e) => return Err(VolumeFileError::Infra(Box::new(e))),
    }

    let target = format!("{VOLUME_MOUNT}{path}");
    let argv: Vec<String> = ["sh", "-c", script, "sh", target.as_str()].map(str::to_owned).to_vec();
    let (out, truncated) = docker
        .run_volume_helper(volume, read_only, &argv, stdin, STDOUT_LIMIT)
        .await
        .map_err(|e| VolumeFileError::Infra(Box::new(e)))?;
    match out.exit_code {
        0 => Ok((out.stdout, truncated)),
        EXIT_NOT_FOUND => Err(VolumeFileError::NotFound(path.to_owned())),
        EXIT_WRONG_KIND => Err(VolumeFileError::WrongKind(format!("{path} is not {kind}"))),
        EXIT_OUTSIDE => Err(VolumeFileError::OutsideVolume(path.to_owned())),
        code => {
            let said = out.stderr.trim().replace(VOLUME_MOUNT, "");
            if said.is_empty() {
                Err(VolumeFileError::Failed(format!(
                    "the helper container ended with the code {code} and said nothing"
                )))
            } else {
                Err(VolumeFileError::Failed(said))
            }
        }
    }
}

/// List the directory at `path` of the volume `volume` (DCK-007).
#[instrument(skip_all)]
pub async fn list_files(
    docker: &DockerClient,
    volume: &str,
    path: &str,
) -> Result<VolumeListing, VolumeFileError> {
    check_volume(volume)?;
    let path = contained_path(path)?;
    let (stdout, truncated) =
        run(docker, volume, &path, "a directory", true, LIST_SCRIPT, None).await?;

    let mut lines: Vec<&str> = stdout.lines().collect();
    let cut = truncated || !stdout.ends_with('\n');
    if cut {
        lines.pop();
    }
    let mut entries: Vec<VolumeFileEntry> = lines
        .into_iter()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (name, is_directory) =
                line.strip_suffix('/').map_or((line, false), |name| (name, true));
            VolumeFileEntry { name: name.to_owned(), path: entry_path(&path, name), is_directory }
        })
        .collect();
    entries.sort_by(|a, b| b.is_directory.cmp(&a.is_directory).then_with(|| a.name.cmp(&b.name)));
    Ok(VolumeListing { volume: volume.to_owned(), path, entries, truncated: cut })
}

/// Read the file at `path` of the volume `volume`: its first [`MAX_FILE_BYTES`] bytes, base64-encoded
/// (DCK-007).
#[instrument(skip_all)]
pub async fn read_file(
    docker: &DockerClient,
    volume: &str,
    path: &str,
) -> Result<VolumeFile, VolumeFileError> {
    check_volume(volume)?;
    let path = contained_path(path)?;
    if path == "/" {
        return Err(VolumeFileError::WrongKind("/ is not a file".to_owned()));
    }
    let (stdout, truncated) =
        run(docker, volume, &path, "a regular file", true, READ_SCRIPT, None).await?;
    let (content, size) = stdout.split_once('\n').ok_or_else(|| {
        VolumeFileError::Failed("the helper container did not say how large the file is".to_owned())
    })?;
    let size = size.trim().parse::<usize>().map_err(|_| {
        VolumeFileError::Failed(format!("the helper container said the file is {size} bytes"))
    })?;
    if truncated {
        return Err(VolumeFileError::Failed(
            "the helper container wrote more than the browser keeps".to_owned(),
        ));
    }
    Ok(VolumeFile {
        volume: volume.to_owned(),
        path,
        content: content.to_owned(),
        size,
        truncated: size > MAX_FILE_BYTES,
    })
}

/// Write `content` to the file at `path` of the volume `volume`, creating it or truncating it
/// (DCK-007). The directory has to exist.
#[instrument(skip_all)]
pub async fn write_file(
    docker: &DockerClient,
    volume: &str,
    path: &str,
    content: &[u8],
) -> Result<(), VolumeFileError> {
    check_volume(volume)?;
    let path = contained_path(path)?;
    if path == "/" {
        return Err(VolumeFileError::WrongKind("/ is not a file".to_owned()));
    }
    if content.len() > MAX_FILE_BYTES {
        return Err(VolumeFileError::TooLarge);
    }
    let stdin = Some(content.to_vec());
    run(docker, volume, &path, "a regular file", false, WRITE_SCRIPT, stdin).await.map(|_| ())
}

/// Delete the file or directory at `path` of the volume `volume`, a directory with everything in it
/// (DCK-007). The root of the volume is refused.
#[instrument(skip_all)]
pub async fn delete_file(
    docker: &DockerClient,
    volume: &str,
    path: &str,
) -> Result<(), VolumeFileError> {
    check_volume(volume)?;
    let path = contained_path(path)?;
    if path == "/" {
        return Err(VolumeFileError::InvalidInput(
            "the root of the volume cannot be deleted".to_owned(),
        ));
    }
    let stdin = None;
    run(docker, volume, &path, "a file or a directory", false, DELETE_SCRIPT, stdin)
        .await
        .map(|_| ())
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn contained_paths_normalize_and_refuse_traversal() {
        assert_eq!(contained_path("/").unwrap(), "/");
        assert_eq!(contained_path("/a/b.txt").unwrap(), "/a/b.txt");
        assert_eq!(contained_path("/a/./b").unwrap(), "/a/b");
        assert_eq!(contained_path("/a//b").unwrap(), "/a/b");
        for bad in ["", "relative", "/../etc/passwd", "/a/../../b", "/a\\b", "/a\0b", "/.."] {
            assert!(
                matches!(contained_path(bad), Err(VolumeFileError::InvalidInput(_))),
                "{bad:?}"
            );
        }
        let too_long = format!("/{}", "a".repeat(5000));
        assert!(contained_path(&too_long).is_err());
    }

    #[test]
    fn volume_names_follow_docker_rules() {
        assert!(is_volume_name("vol-1"));
        assert!(is_volume_name("vol.1_name"));
        assert!(!is_volume_name(""));
        assert!(!is_volume_name("a/b"));
        assert!(!is_volume_name("a b"));
        assert!(!is_volume_name(&"a".repeat(256)));
    }
}
