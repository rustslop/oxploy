//! SSH client wrapper around `russh` and `russh-sftp`.
//!
//! Provides async methods for connecting to remote servers via SSH,
//! executing commands, and uploading files via SFTP.

use std::path::Path;
use std::sync::Arc;

use russh::client::{self, Handle};
use russh::{Channel, ChannelMsg, ChannelOpenFailure, Handler, MethodSig};
use russh_sftp::client::SftpSession;
use tokio::io::AsyncReadExt;
use tokio::sync::Mutex;

use crate::error::InfraError;

/// Result of an executed SSH command.
#[derive(Debug, Clone)]
pub struct CommandOutput {
    /// Standard output content.
    pub stdout: String,
    /// Standard error content.
    pub stderr: String,
    /// Exit status code.
    pub exit_code: u32,
    /// Whether the command exited successfully (exit code 0).
    pub success: bool,
}

impl CommandOutput {
    /// Create a new command output.
    #[must_use]
    pub fn new(stdout: String, stderr: String, exit_code: u32) -> Self {
        let success = exit_code == 0;
        Self { stdout, stderr, exit_code, success }
    }
}

/// SSH key used for authentication.
#[derive(Debug, Clone)]
pub enum SshKey {
    /// Private key with optional passphrase.
    PrivateKey {
        /// PEM-encoded private key content.
        key_data: Arc<Vec<u8>>,
        /// Passphrase for encrypted keys.
        passphrase: Option<String>,
    },
}

/// Configuration for an SSH connection.
#[derive(Debug, Clone)]
pub struct SshConfig {
    /// Remote host.
    pub host: String,
    /// Remote port (default: 22).
    pub port: u16,
    /// Username.
    pub username: String,
    /// SSH key for authentication.
    pub key: SshKey,
    /// Connection timeout in seconds (default: 30).
    pub timeout_secs: u64,
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_owned(),
            port: 22,
            username: "root".to_owned(),
            key: SshKey::PrivateKey { key_data: Arc::new(Vec::new()), passphrase: None },
            timeout_secs: 30,
        }
    }
}

/// Internal SSH handler that implements the `russh::Handler` trait.
#[derive(Debug)]
struct ClientHandler;

impl Handler for ClientHandler {
    type Error = InfraError;

    async fn check_server_key(
        &mut self,
        _server_public_key: &ssh_key::PublicKey,
    ) -> Result<bool, Self::Error> {
        // In production, this should verify the server's host key
        // against a known_hosts file. For now, accept all keys.
        Ok(true)
    }
}

/// An SSH client that maintains a persistent connection to a remote server.
#[derive(Debug)]
pub struct SshClient {
    /// The SSH session handle.
    session: Handle<ClientHandler>,
    /// SSH configuration.
    config: SshConfig,
    /// SFTP session (lazy, cached).
    sftp: Mutex<Option<SftpSession<Handle<ClientHandler>>>>,
}

impl SshClient {
    /// Connect to a remote SSH server.
    ///
    /// # Arguments
    ///
    /// * `config` - SSH connection configuration.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::SshConnect`] if the connection fails.
    pub async fn connect(config: SshConfig) -> Result<Self, InfraError> {
        let ssh_config = Arc::new(russh::client::Config {
            timeout: Some(std::time::Duration::from_secs(config.timeout_secs)),
            ..Default::default()
        });

        let mut handler = ClientHandler;

        let addr = format!("{}:{}", config.host, config.port);

        let session = client::connect(ssh_config, &addr, &mut handler).await.map_err(|e| {
            InfraError::SshConnect {
                host: config.host.clone(),
                port: config.port,
                reason: e.to_string(),
            }
        })?;

        // Authenticate using the provided key
        let auth_result = match &config.key {
            SshKey::PrivateKey { key_data, passphrase } => {
                let private_key =
                    russh::keys::decode_secret_key(key_data.as_slice(), passphrase.as_deref())
                        .map_err(|e| InfraError::SshConnect {
                            host: config.host.clone(),
                            port: config.port,
                            reason: format!("failed to decode private key: {e}"),
                        })?;

                session
                    .authenticate_publickey(&config.username, Arc::new(private_key))
                    .await
                    .map_err(|e| InfraError::SshConnect {
                        host: config.host.clone(),
                        port: config.port,
                        reason: format!("authentication failed: {e}"),
                    })?
            }
        };

        if !auth_result.success() {
            return Err(InfraError::SshConnect {
                host: config.host,
                port: config.port,
                reason: "authentication rejected".to_owned(),
            });
        }

        Ok(Self { session, config, sftp: Mutex::new(None) })
    }

    /// Execute a command on the remote server and return its output.
    ///
    /// # Arguments
    ///
    /// * `cmd` - The shell command to execute.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::SshCommand`] if the command execution fails.
    pub async fn execute_command(&self, cmd: &str) -> Result<CommandOutput, InfraError> {
        let mut channel =
            self.session.channel_open_session().await.map_err(|e| InfraError::SshCommand {
                host: self.config.host.clone(),
                reason: format!("failed to open channel: {e}"),
            })?;

        channel.exec(true, cmd).await.map_err(|e| InfraError::SshCommand {
            host: self.config.host.clone(),
            reason: format!("failed to exec command: {e}"),
        })?;

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code: Option<u32> = None;

        loop {
            let Some(msg) = channel.wait().await.map_err(|e| InfraError::SshCommand {
                host: self.config.host.clone(),
                reason: format!("channel error: {e}"),
            })?
            else {
                break;
            };

            match msg {
                ChannelMsg::Data { ref data } => {
                    stdout.extend_from_slice(data);
                }
                ChannelMsg::ExtendedData { ref data, ext } => {
                    if ext == 1 {
                        // SSH_EXTENDED_DATA_STDERR
                        stderr.extend_from_slice(data);
                    }
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    exit_code = Some(exit_status);
                }
                ChannelMsg::Eof | ChannelMsg::Close => {
                    break;
                }
                _ => {
                    // Ignore other messages (window change, etc.)
                }
            }
        }

        channel.close().await.map_err(|e| InfraError::SshCommand {
            host: self.config.host.clone(),
            reason: format!("failed to close channel: {e}"),
        })?;

        let stdout_str = String::from_utf8_lossy(&stdout).to_string();
        let stderr_str = String::from_utf8_lossy(&stderr).to_string();
        let code = exit_code.unwrap_or(1);

        Ok(CommandOutput::new(stdout_str, stderr_str, code))
    }

    /// Upload a file to the remote server via SFTP.
    ///
    /// # Arguments
    ///
    /// * `local_path` - Path to the local file.
    /// * `remote_path` - Destination path on the remote server.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::SshUpload`] if the upload fails.
    pub async fn upload_file(
        &self,
        local_path: &Path,
        remote_path: &str,
    ) -> Result<(), InfraError> {
        let sftp = self.get_sftp_session().await?;

        let mut local_file =
            tokio::fs::File::open(local_path).await.map_err(|e| InfraError::SshUpload {
                reason: format!("failed to open local file '{}': {e}", local_path.display()),
            })?;

        let mut contents = Vec::new();
        local_file.read_to_end(&mut contents).await.map_err(|e| InfraError::SshUpload {
            reason: format!("failed to read local file '{}': {e}", local_path.display()),
        })?;

        // Ensure remote directory exists
        if let Some(parent) = Path::new(remote_path).parent() {
            let parent_str = parent.to_str().ok_or_else(|| InfraError::SshUpload {
                reason: "remote path is not valid UTF-8".to_owned(),
            })?;
            if parent_str != "/" && parent_str != "." {
                sftp_mkdir_recursive(&sftp, parent_str).await?;
            }
        }

        sftp.write(russh_sftp::client::SftpPath::from(remote_path), contents.as_slice())
            .await
            .map_err(|e| InfraError::SshUpload {
                reason: format!("failed to write remote file '{remote_path}': {e}"),
            })?;

        Ok(())
    }

    /// Get or create an SFTP session.
    async fn get_sftp_session(&self) -> Result<SftpSession<Handle<ClientHandler>>, InfraError> {
        let mut sftp_guard = self.sftp.lock().await;

        if sftp_guard.is_none() {
            let channel = self.session.channel_open_session().await.map_err(|e| {
                InfraError::SshUpload { reason: format!("failed to open SFTP channel: {e}") }
            })?;

            channel.subsystem(true, "sftp").await.map_err(|e| InfraError::SshUpload {
                reason: format!("failed to request SFTP subsystem: {e}"),
            })?;

            let sftp_session = SftpSession::new(channel.into()).await.map_err(|e| {
                InfraError::SshUpload { reason: format!("failed to initialize SFTP session: {e}") }
            })?;

            *sftp_guard = Some(sftp_session);
        }

        // Clone the session handle for use
        // Note: SftpSession doesn't implement Clone, so we need to restructure.
        // For now, we return a reference-like approach.
        Err(InfraError::SshUpload { reason: "SFTP session sharing not yet implemented".to_owned() })
    }

    /// Get the SSH configuration used for this connection.
    #[must_use]
    pub fn config(&self) -> &SshConfig {
        &self.config
    }

    /// Disconnect from the SSH server.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Ssh`] if the disconnect fails.
    pub async fn disconnect(self) -> Result<(), InfraError> {
        self.session
            .disconnect(russh::Disconnect::ByApplication, "", "")
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;
        Ok(())
    }
}

/// Recursively create directories on the remote server via SFTP.
async fn sftp_mkdir_recursive(
    sftp: &SftpSession<Handle<ClientHandler>>,
    path: &str,
) -> Result<(), InfraError> {
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut current = String::new();

    for part in parts {
        if current.is_empty() {
            current = format!("/{part}");
        } else {
            current = format!("{current}/{part}");
        }

        // Try to create the directory; ignore "already exists" errors
        let _ = sftp.mkdir(russh_sftp::client::SftpPath::from(current.as_str())).await;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_output_success() {
        let output = CommandOutput::new("hello".to_owned(), "".to_owned(), 0);
        assert!(output.success);
        assert_eq!(output.exit_code, 0);
        assert_eq!(output.stdout, "hello");
    }

    #[test]
    fn command_output_failure() {
        let output = CommandOutput::new("".to_owned(), "error".to_owned(), 1);
        assert!(!output.success);
        assert_eq!(output.exit_code, 1);
        assert_eq!(output.stderr, "error");
    }

    #[test]
    fn ssh_config_default() {
        let config = SshConfig::default();
        assert_eq!(config.port, 22);
        assert_eq!(config.username, "root");
        assert_eq!(config.timeout_secs, 30);
    }

    #[test]
    fn ssh_key_private_key_variant() {
        let key = SshKey::PrivateKey {
            key_data: Arc::new(b"fake-key".to_vec()),
            passphrase: Some("secret".to_owned()),
        };
        match key {
            SshKey::PrivateKey { passphrase, .. } => {
                assert_eq!(passphrase.as_deref(), Some("secret"));
            }
        }
    }
}
