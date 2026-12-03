//! Streaming volume and host-path copy primitive between servers.
//!
//! Copies a Docker named volume or host directory from a source [`ServerContext`]
//! to a target [`ServerContext`] by streaming `tar` directly between the two
//! servers (local or remote over SSH) with O(1) memory on the Oxploy host,
//! followed by an optional deterministic SHA-256 tree checksum verification.
//!
//! The source is always read-only, so an interrupted copy leaves the source
//! untouched and returns an error.

use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tracing::instrument;

use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::server::ServerContext;
use crate::ssh::SshChunk;

/// Default lightweight helper image used to stream Docker named volumes.
pub const DEFAULT_VOLUME_HELPER_IMAGE: &str = "alpine:latest";

/// Buffer size for the in-memory duplex pipe between source and target streams.
const STREAM_PIPE_CAPACITY: usize = 64 * 1024;

/// Maximum stderr bytes retained per side for error diagnostics.
const MAX_STDERR_BYTES: usize = 64 * 1024;

/// Source location for a volume or host-path copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopySource {
    /// A Docker named volume on the source server.
    DockerVolume {
        /// Docker volume name.
        name: String,
    },
    /// A host directory path on the source server.
    HostPath {
        /// Absolute path on the source server.
        path: PathBuf,
    },
}

/// Destination location for a volume or host-path copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyTarget {
    /// A Docker named volume on the target server (created if absent).
    DockerVolume {
        /// Docker volume name.
        name: String,
    },
    /// A host directory path on the target server (created if absent).
    HostPath {
        /// Absolute path on the target server.
        path: PathBuf,
    },
}

/// Options controlling how [`copy_volume_or_path`] executes.
#[derive(Debug, Clone)]
pub struct VolumeCopyOptions {
    /// Container image used to mount and stream Docker named volumes.
    pub helper_image: String,
    /// When `true`, compute a deterministic SHA-256 tree checksum on both
    /// source and target after streaming and fail if they differ.
    pub verify_checksum: bool,
    /// When `true`, gzip-compress the tar stream (`tar -czf -` / `tar -xzf -`).
    pub compress: bool,
}

impl Default for VolumeCopyOptions {
    fn default() -> Self {
        Self {
            helper_image: DEFAULT_VOLUME_HELPER_IMAGE.to_owned(),
            verify_checksum: true,
            compress: false,
        }
    }
}

/// Result metadata returned by [`copy_volume_or_path`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeCopyReport {
    /// Total number of tar stream bytes transferred.
    pub bytes_transferred: u64,
    /// Lowercase hex SHA-256 digest of the transferred tar byte stream.
    pub stream_sha256: String,
    /// Deterministic tree checksum computed on the source (when `verify_checksum` is enabled).
    pub source_checksum: Option<String>,
    /// Deterministic tree checksum computed on the target (when `verify_checksum` is enabled).
    pub target_checksum: Option<String>,
}

/// Copy a Docker named volume or host directory from `source` to `target`.
///
/// Streams `tar` directly from `source` to `target` over a bounded in-memory
/// duplex pipe (64 KiB) without buffering the archive on the Oxploy host.
/// Source volumes are mounted `:ro` and host paths are only read, so any
/// interruption leaves the source untouched and returns an error.
#[instrument(skip(source, target))]
pub async fn copy_volume_or_path(
    source: &ServerContext,
    from: &CopySource,
    target: &ServerContext,
    to: &CopyTarget,
    options: &VolumeCopyOptions,
) -> Result<VolumeCopyReport, InfraError> {
    validate_helper_image(&options.helper_image)?;
    validate_source(from)?;
    validate_target(to)?;

    prepare_target(target, to).await?;

    let src_cmd = build_source_tar_command(from, &options.helper_image, options.compress);
    let dst_cmd = build_target_tar_command(to, &options.helper_image, options.compress);

    let (pipe_writer, pipe_reader) = tokio::io::duplex(STREAM_PIPE_CAPACITY);

    let (src_res, dst_res) = tokio::join!(
        stream_from_source(source, &src_cmd, pipe_writer),
        stream_to_target(target, &dst_cmd, pipe_reader),
    );

    let src_outcome = src_res?;
    let dst_outcome = dst_res?;

    if src_outcome.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "Source tar command failed (exit {}): {}",
            src_outcome.exit_code,
            src_outcome.stderr.trim()
        )));
    }

    if dst_outcome.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "Target tar command failed (exit {}): {}",
            dst_outcome.exit_code,
            dst_outcome.stderr.trim()
        )));
    }

    let (source_checksum, target_checksum) = if options.verify_checksum {
        let target_as_source = match to {
            CopyTarget::DockerVolume { name } => CopySource::DockerVolume { name: name.clone() },
            CopyTarget::HostPath { path } => CopySource::HostPath { path: path.clone() },
        };
        let (src_sum, dst_sum) = tokio::try_join!(
            compute_tree_checksum(source, from, &options.helper_image),
            compute_tree_checksum(target, &target_as_source, &options.helper_image),
        )?;
        if src_sum != dst_sum {
            return Err(InfraError::OperationFailed(format!(
                "Volume copy checksum mismatch: source={src_sum} target={dst_sum}"
            )));
        }
        (Some(src_sum), Some(dst_sum))
    } else {
        (None, None)
    };

    Ok(VolumeCopyReport {
        bytes_transferred: src_outcome.bytes_transferred,
        stream_sha256: src_outcome.stream_sha256,
        source_checksum,
        target_checksum,
    })
}

/// Compute a deterministic SHA-256 checksum over all regular files in a
/// Docker named volume or host directory on `ctx`.
///
/// Uses POSIX-compatible shell commands (`find`, `LC_ALL=C sort`, `sha256sum`,
/// `awk`) so it works identically in BusyBox (`alpine:latest`) and GNU
/// coreutils environments.
#[instrument(skip(ctx))]
pub async fn compute_tree_checksum(
    ctx: &ServerContext,
    location: &CopySource,
    helper_image: &str,
) -> Result<String, InfraError> {
    validate_helper_image(helper_image)?;
    validate_source(location)?;

    let inner_script = "cd /data && find . -type f | LC_ALL=C sort | while IFS= read -r f; do sha256sum \"$f\"; done | sha256sum | awk '{print $1}'";

    let cmd = match location {
        CopySource::DockerVolume { name } => {
            let mount = format!("{name}:/data:ro");
            format!(
                "docker run --rm -v {} {} sh -c {}",
                shell_quote(&mount),
                shell_quote(helper_image),
                shell_quote(inner_script),
            )
        }
        CopySource::HostPath { path } => {
            let path_str = path.to_str().ok_or_else(|| InfraError::InvalidPath(path.clone()))?;
            let host_script = format!(
                "cd {} && find . -type f | LC_ALL=C sort | while IFS= read -r f; do sha256sum \"$f\"; done | sha256sum | awk '{{print $1}}'",
                shell_quote(path_str),
            );
            format!("sh -c {}", shell_quote(&host_script))
        }
    };

    let output = ctx.executor().exec(&cmd).await?;
    if !output.success() {
        return Err(InfraError::OperationFailed(format!(
            "Failed to compute tree checksum (exit {}): {}",
            output.exit_code,
            output.stderr.trim()
        )));
    }

    let checksum = output.stdout.trim().to_owned();
    if checksum.len() != 64 || !checksum.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(InfraError::OperationFailed(format!(
            "Unexpected checksum output: '{checksum}'"
        )));
    }

    Ok(checksum)
}

async fn prepare_target(target: &ServerContext, to: &CopyTarget) -> Result<(), InfraError> {
    let cmd = match to {
        CopyTarget::DockerVolume { name } => {
            let quoted = shell_quote(name);
            format!(
                "docker volume inspect {quoted} >/dev/null 2>&1 || docker volume create {quoted}"
            )
        }
        CopyTarget::HostPath { path } => {
            let path_str = path.to_str().ok_or_else(|| InfraError::InvalidPath(path.clone()))?;
            format!("mkdir -p {}", shell_quote(path_str))
        }
    };

    let output = target.executor().exec(&cmd).await?;
    if !output.success() {
        return Err(InfraError::OperationFailed(format!(
            "Failed to prepare copy target (exit {}): {}",
            output.exit_code,
            output.stderr.trim()
        )));
    }

    Ok(())
}

struct SourceStreamOutcome {
    exit_code: i32,
    stderr: String,
    bytes_transferred: u64,
    stream_sha256: String,
}

struct TargetStreamOutcome {
    exit_code: i32,
    stderr: String,
}

async fn stream_from_source(
    source: &ServerContext,
    command: &str,
    mut writer: tokio::io::DuplexStream,
) -> Result<SourceStreamOutcome, InfraError> {
    let mut hasher = Sha256::new();
    let mut bytes_transferred = 0_u64;

    if let Some(ssh) = source.ssh() {
        let mut stream = ssh.start_command_stream(command).await?;
        let mut stderr = Vec::new();

        while let Some(chunk) = stream.next_chunk().await {
            match chunk {
                SshChunk::Stdout(data) => {
                    hasher.update(&data);
                    bytes_transferred = bytes_transferred.saturating_add(data.len() as u64);
                    writer.write_all(&data).await.map_err(|e| {
                        InfraError::OperationFailed(format!("Target stream closed early: {e}"))
                    })?;
                }
                SshChunk::Stderr(text) => {
                    if stderr.len() < MAX_STDERR_BYTES {
                        let bytes = text.as_bytes();
                        let remaining = MAX_STDERR_BYTES - stderr.len();
                        stderr.extend_from_slice(&bytes[..bytes.len().min(remaining)]);
                    }
                }
            }
        }

        let _ = writer.shutdown().await;
        return Ok(SourceStreamOutcome {
            exit_code: stream.exit_code(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            bytes_transferred,
            stream_sha256: hex_encode(&hasher.finalize()),
        });
    }

    let mut child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            InfraError::OperationFailed(format!("Failed to spawn local source tar: {e}"))
        })?;

    let mut child_stdout = child.stdout.take().ok_or_else(|| {
        InfraError::OperationFailed("Local source tar stdout was not piped".to_owned())
    })?;
    let mut child_stderr = child.stderr.take().ok_or_else(|| {
        InfraError::OperationFailed("Local source tar stderr was not piped".to_owned())
    })?;

    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while let Ok(n) = child_stderr.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            if buf.len() < MAX_STDERR_BYTES {
                let remaining = MAX_STDERR_BYTES - buf.len();
                buf.extend_from_slice(&chunk[..n.min(remaining)]);
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let mut buf = vec![0u8; 32 * 1024];
    loop {
        let n = child_stdout.read(&mut buf).await.map_err(|e| {
            InfraError::OperationFailed(format!("Failed reading local source tar stdout: {e}"))
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        bytes_transferred = bytes_transferred.saturating_add(n as u64);
        writer
            .write_all(&buf[..n])
            .await
            .map_err(|e| InfraError::OperationFailed(format!("Target stream closed early: {e}")))?;
    }
    let _ = writer.shutdown().await;

    let status = child.wait().await.map_err(|e| {
        InfraError::OperationFailed(format!("Failed waiting for local source tar: {e}"))
    })?;
    let stderr = stderr_task.await.unwrap_or_default();

    Ok(SourceStreamOutcome {
        exit_code: status.code().unwrap_or(-1),
        stderr,
        bytes_transferred,
        stream_sha256: hex_encode(&hasher.finalize()),
    })
}

async fn stream_to_target(
    target: &ServerContext,
    command: &str,
    mut reader: tokio::io::DuplexStream,
) -> Result<TargetStreamOutcome, InfraError> {
    if let Some(ssh) = target.ssh() {
        let (output, _written) = ssh.execute_command_with_stdin_stream(command, reader).await?;
        return Ok(TargetStreamOutcome { exit_code: output.exit_code, stderr: output.stderr });
    }

    let mut child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            InfraError::OperationFailed(format!("Failed to spawn local target tar: {e}"))
        })?;

    let mut child_stdin = child.stdin.take().ok_or_else(|| {
        InfraError::OperationFailed("Local target tar stdin was not piped".to_owned())
    })?;
    let mut child_stderr = child.stderr.take().ok_or_else(|| {
        InfraError::OperationFailed("Local target tar stderr was not piped".to_owned())
    })?;

    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while let Ok(n) = child_stderr.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            if buf.len() < MAX_STDERR_BYTES {
                let remaining = MAX_STDERR_BYTES - buf.len();
                buf.extend_from_slice(&chunk[..n.min(remaining)]);
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let copy_res = tokio::io::copy(&mut reader, &mut child_stdin).await;
    drop(child_stdin);

    let status = child.wait().await.map_err(|e| {
        InfraError::OperationFailed(format!("Failed waiting for local target tar: {e}"))
    })?;
    let stderr = stderr_task.await.unwrap_or_default();

    if let Err(e) = copy_res {
        return Err(InfraError::OperationFailed(format!(
            "Failed streaming tar to local target (exit {}): {e}; stderr: {}",
            status.code().unwrap_or(-1),
            stderr.trim()
        )));
    }

    Ok(TargetStreamOutcome { exit_code: status.code().unwrap_or(-1), stderr })
}

fn build_source_tar_command(source: &CopySource, helper_image: &str, compress: bool) -> String {
    let tar_flags = if compress { "-czf" } else { "-cf" };
    match source {
        CopySource::DockerVolume { name } => {
            let mount = format!("{name}:/source:ro");
            format!(
                "docker run --rm -v {} {} tar -C /source {} - .",
                shell_quote(&mount),
                shell_quote(helper_image),
                tar_flags,
            )
        }
        CopySource::HostPath { path } => {
            let path_str = path.to_string_lossy();
            format!("tar -C {} {} - .", shell_quote(&path_str), tar_flags)
        }
    }
}

fn build_target_tar_command(target: &CopyTarget, helper_image: &str, compress: bool) -> String {
    let tar_flags = if compress { "-xzf" } else { "-xf" };
    match target {
        CopyTarget::DockerVolume { name } => {
            let mount = format!("{name}:/target");
            format!(
                "docker run --rm -i -v {} {} tar -C /target {} -",
                shell_quote(&mount),
                shell_quote(helper_image),
                tar_flags,
            )
        }
        CopyTarget::HostPath { path } => {
            let path_str = path.to_string_lossy();
            format!("tar -C {} {} -", shell_quote(&path_str), tar_flags)
        }
    }
}

fn validate_source(source: &CopySource) -> Result<(), InfraError> {
    match source {
        CopySource::DockerVolume { name } => validate_volume_name(name),
        CopySource::HostPath { path } => validate_host_path(path),
    }
}

fn validate_target(target: &CopyTarget) -> Result<(), InfraError> {
    match target {
        CopyTarget::DockerVolume { name } => validate_volume_name(name),
        CopyTarget::HostPath { path } => validate_host_path(path),
    }
}

fn validate_volume_name(name: &str) -> Result<(), InfraError> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(InfraError::OperationFailed("Docker volume name cannot be empty".to_owned()));
    };
    if !first.is_ascii_alphanumeric()
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    {
        return Err(InfraError::OperationFailed(format!("Invalid Docker volume name: '{name}'")));
    }
    Ok(())
}

fn validate_host_path(path: &Path) -> Result<(), InfraError> {
    if !path.is_absolute() {
        return Err(InfraError::InvalidPath(path.to_path_buf()));
    }
    let Some(s) = path.to_str() else {
        return Err(InfraError::InvalidPath(path.to_path_buf()));
    };
    if s.is_empty() || s.contains('\0') {
        return Err(InfraError::InvalidPath(path.to_path_buf()));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(InfraError::InvalidPath(path.to_path_buf()));
    }
    Ok(())
}

fn validate_helper_image(image: &str) -> Result<(), InfraError> {
    if image.is_empty()
        || !image
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | ':' | '.' | '_' | '-' | '@'))
    {
        return Err(InfraError::OperationFailed(format!(
            "Invalid volume copy helper image: '{image}'"
        )));
    }
    Ok(())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}
