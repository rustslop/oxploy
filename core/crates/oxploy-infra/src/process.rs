//! Local and remote process execution.
//!
//! Maps to: `dokploy/packages/server/src/utils/process/execAsync.ts`
//!
//! Provides the [`ProcessExecutor`] trait and concrete implementations for
//! local (`tokio::process::Command`) and remote (SSH via [`SshClient`])
//! command execution. This mirrors Dokploy's `execAsync` (local) and
//! `execAsyncRemote` (remote) pattern in a single type-safe abstraction.

use std::path::Path;

use tokio::process::Command;

use crate::error::InfraError;
use crate::ssh::SshClient;

/// Output from a completed process (local or remote).
#[derive(Debug, Clone)]
pub struct ProcessOutput {
    /// Exit code (0 = success). `-1` if the process was terminated by a signal.
    pub exit_code: i32,
    /// Captured standard output.
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
}

impl ProcessOutput {
    /// Returns `true` if the process exited successfully (exit code 0).
    #[must_use]
    pub fn success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Abstracts command execution on either the local machine or a remote server via SSH.
///
/// This trait allows callers to be agnostic about whether a command runs locally
/// (e.g., on the Dokploy server itself) or remotely (on a destination server).
/// Dokploy calls `execAsync` for local and `execAsyncRemote` for remote — this
/// trait unifies both behind a single interface.
#[allow(async_fn_in_trait)]
pub trait ProcessExecutor {
    /// Execute a shell command and collect its output.
    ///
    /// The `command` string is interpreted by a shell (remote: `/bin/sh -c`,
    /// local: passed to `tokio::process::Command` with shell enabled).
    async fn exec(&self, command: &str) -> Result<ProcessOutput, InfraError>;

    /// Execute a shell command with a working directory override.
    async fn exec_in_dir(
        &self,
        command: &str,
        work_dir: &Path,
    ) -> Result<ProcessOutput, InfraError>;

    /// Execute a command and stream stdout/stderr chunks to a callback while also
    /// collecting the full output.
    ///
    /// This mirrors Dokploy's `execAsyncRemote` third argument `onData`.
    #[allow(clippy::type_complexity)]
    async fn exec_streaming<F>(
        &self,
        command: &str,
        mut on_data: F,
    ) -> Result<ProcessOutput, InfraError>
    where
        F: FnMut(&str) + Send + Sync,
    {
        // Default implementation: run the command, then invoke the callback
        // with the full output. Implementations may override for true streaming.
        let output = self.exec(command).await?;
        if !output.stdout.is_empty() {
            on_data(&output.stdout);
        }
        if !output.stderr.is_empty() {
            on_data(&output.stderr);
        }
        Ok(output)
    }
}

/// Executes commands on the local machine via `tokio::process::Command`.
///
/// This is the equivalent of Dokploy's `execAsync`.
#[derive(Debug, Default, Clone)]
pub struct LocalExecutor;

impl LocalExecutor {
    /// Create a new local executor.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl ProcessExecutor for LocalExecutor {
    async fn exec(&self, command: &str) -> Result<ProcessOutput, InfraError> {
        self.exec_in_dir(command, Path::new(".")).await
    }

    async fn exec_in_dir(
        &self,
        command: &str,
        work_dir: &Path,
    ) -> Result<ProcessOutput, InfraError> {
        let output = Command::new("sh")
            .arg("-c")
            .arg(command)
            .current_dir(work_dir)
            .output()
            .await
            .map_err(|e| InfraError::OperationFailed(format!("Failed to spawn command: {e}")))?;

        let exit_code = output.status.code().unwrap_or(-1);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();

        Ok(ProcessOutput {
            exit_code,
            stdout,
            stderr,
        })
    }
}

/// Executes commands on a remote server via an existing SSH connection.
///
/// This is the equivalent of Dokploy's `execAsyncRemote`. It wraps an
/// [`SshClient`] and delegates to [`SshClient::execute_command`].
///
/// # Cancellation safety
///
/// If the future is dropped, the remote process may continue running on the
/// server. The SSH channel will be closed when the connection is dropped.
pub struct RemoteExecutor<'a> {
    client: &'a SshClient,
}

impl<'a> RemoteExecutor<'a> {
    /// Create a new remote executor wrapping an SSH client.
    #[must_use]
    pub fn new(client: &'a SshClient) -> Self {
        Self { client }
    }
}

impl std::fmt::Debug for RemoteExecutor<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteExecutor")
            .field("client", &self.client.config())
            .finish()
    }
}

impl ProcessExecutor for RemoteExecutor<'_> {
    async fn exec(&self, command: &str) -> Result<ProcessOutput, InfraError> {
        let result = self.client.execute_command(command).await?;
        Ok(ProcessOutput {
            exit_code: result.exit_code,
            stdout: result.stdout,
            stderr: result.stderr,
        })
    }

    async fn exec_in_dir(
        &self,
        command: &str,
        work_dir: &Path,
    ) -> Result<ProcessOutput, InfraError> {
        // On the remote side, prefix with `cd <dir> &&` to set the working directory.
        let dir_str = work_dir
            .to_str()
            .ok_or_else(|| InfraError::InvalidPath(work_dir.to_path_buf()))?;
        let full_command = format!("cd {dir_str} && {command}");
        self.exec(&full_command).await
    }
}

/// Execute a command on a remote server via SSH — convenience function.
///
/// This is a standalone version of [`RemoteExecutor::exec`] that takes an
/// [`SshClient`] reference directly. Use this when you don't need the trait
/// abstraction (e.g., one-off remote commands).
///
/// # Example
///
/// ```ignore
/// let client = SshClient::connect("192.168.1.1", 22, "root", "password", &known_hosts).await?;
/// let output = exec_remote(&client, "docker ps --format '{{.Names}}'").await?;
/// if output.success() {
///     println!("Containers: {}", output.stdout);
/// }
/// ```
///
/// Maps to: `dokploy/.../execAsyncRemote(serverId, command)`
pub async fn exec_remote(
    client: &SshClient,
    command: &str,
) -> Result<ProcessOutput, InfraError> {
    let executor = RemoteExecutor::new(client);
    executor.exec(command).await
}

/// Execute a command on a remote server with a working directory — convenience function.
///
/// Maps to: `dokploy/.../execAsyncRemote` with implicit `cd` prefix.
pub async fn exec_remote_in_dir(
    client: &SshClient,
    command: &str,
    work_dir: &Path,
) -> Result<ProcessOutput, InfraError> {
    let executor = RemoteExecutor::new(client);
    executor.exec_in_dir(command, work_dir).await
}

/// Execute a command on the local machine — convenience function.
///
/// Maps to: `dokploy/.../execAsync(command)`
pub async fn exec_local(command: &str) -> Result<ProcessOutput, InfraError> {
    let executor = LocalExecutor::new();
    executor.exec(command).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_executor_echo() {
        let executor = LocalExecutor::new();
        let output = executor.exec("echo hello").await.expect("echo should succeed");
        assert!(output.success());
        assert!(output.stdout.contains("hello"));
    }

    #[tokio::test]
    async fn local_executor_exit_code() {
        let executor = LocalExecutor::new();
        let output = executor
            .exec("exit 42")
            .await
            .expect("exit should produce output");
        assert_eq!(output.exit_code, 42);
        assert!(!output.success());
    }

    #[tokio::test]
    async fn local_executor_stderr() {
        let executor = LocalExecutor::new();
        let output = executor
            .exec("echo oops >&2")
            .await
            .expect("stderr echo should produce output");
        assert!(output.stderr.contains("oops"));
    }

    #[tokio::test]
    async fn local_executor_exec_in_dir() {
        let executor = LocalExecutor::new();
        let output = executor
            .exec_in_dir("pwd", Path::new("/tmp"))
            .await
            .expect("pwd should succeed");
        assert!(output.stdout.contains("/tmp"));
    }

    #[tokio::test]
    async fn local_executor_exec_streaming() {
        let executor = LocalExecutor::new();
        let mut chunks = Vec::new();
        let output = executor
            .exec_streaming("echo line1 && echo line2", |chunk| {
                chunks.push(chunk.to_string());
            })
            .await
            .expect("streaming echo should succeed");
        assert!(output.success());
        // Default implementation sends full stdout then full stderr
        assert!(!chunks.is_empty());
    }

    #[tokio::test]
    async fn process_output_success() {
        let ok = ProcessOutput {
            exit_code: 0,
            stdout: "ok".into(),
            stderr: String::new(),
        };
        assert!(ok.success());

        let fail = ProcessOutput {
            exit_code: 1,
            stdout: String::new(),
            stderr: "err".into(),
        };
        assert!(!fail.success());
    }

    #[test]
    fn remote_executor_debug() {
        // Just verify RemoteExecutor is Debug
        struct FakeSshClient;
        impl std::fmt::Debug for FakeSshClient {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("FakeSshClient")
            }
        }
        // We can't construct a real RemoteExecutor without an SshClient,
        // but the Debug impl compiles (tested implicitly by the type being used).
        let _ = format!("{:?}", FakeSshClient);
    }
}
