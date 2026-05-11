//! SSH client wrapper using russh 0.60 and russh-sftp 2.

use std::sync::Arc;

use russh::ChannelMsg;
use russh::client;
use russh::keys::PublicKey;
use russh_sftp::client::SftpSession;
use tracing::instrument;

use crate::error::InfraError;

/// Simple SSH handler that accepts any server key.
#[derive(Debug)]
struct ClientHandler;

impl client::Handler for ClientHandler {
    type Error = InfraError;

    async fn check_server_key(
        &mut self,
        _server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        // TODO: Implement proper host key verification
        Ok(true)
    }
}

/// SSH connection configuration.
#[derive(Debug, Clone)]
pub struct SshConfig {
    /// Hostname or IP.
    pub host: String,
    /// SSH port (default 22).
    pub port: u16,
    /// Username.
    pub username: String,
    /// Password (if using password auth).
    pub password: Option<String>,
}

/// Connected SSH client.
pub struct SshClient {
    handle: client::Handle<ClientHandler>,
    config: SshConfig,
}

impl std::fmt::Debug for SshClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// Result of executing a command over SSH.
#[derive(Debug, Clone)]
pub struct CommandOutput {
    /// Exit code (0 = success).
    pub exit_code: i32,
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

impl SshClient {
    /// Connect to an SSH server with password authentication.
    #[instrument(skip(password))]
    pub async fn connect(
        host: &str,
        port: u16,
        username: &str,
        password: &str,
    ) -> Result<Self, InfraError> {
        let config = Arc::new(client::Config::default());
        let handler = ClientHandler;
        let mut handle = client::connect(config, (host, port), handler)
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        let auth_result = handle
            .authenticate_password(username, password)
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        if !auth_result.success() {
            return Err(InfraError::Ssh("Authentication failed".to_string()));
        }

        let config = SshConfig {
            host: host.to_string(),
            port,
            username: username.to_string(),
            password: Some(password.to_string()),
        };

        Ok(Self { handle, config })
    }

    /// Execute a command on the remote server.
    #[instrument(skip(self))]
    pub async fn execute_command(&self, command: &str) -> Result<CommandOutput, InfraError> {
        let mut channel =
            self.handle.channel_open_session().await.map_err(|e| InfraError::Ssh(e.to_string()))?;

        channel.exec(true, command).await.map_err(|e| InfraError::Ssh(e.to_string()))?;

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code = -1_i32;

        loop {
            let Some(msg) = channel.wait().await else {
                break;
            };
            match msg {
                ChannelMsg::Data { data } => {
                    stdout.extend_from_slice(&data);
                }
                ChannelMsg::ExtendedData { data, ext: 1 } => {
                    stderr.extend_from_slice(&data);
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    exit_code = exit_status as i32;
                }
                ChannelMsg::Eof => break,
                _ => {}
            }
        }

        Ok(CommandOutput {
            exit_code,
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }

    /// Upload a file via SFTP.
    #[instrument(skip(self, data))]
    pub async fn upload_file(&self, remote_path: &str, data: &[u8]) -> Result<(), InfraError> {
        let channel =
            self.handle.channel_open_session().await.map_err(|e| InfraError::Ssh(e.to_string()))?;

        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| InfraError::Sftp(e.to_string()))?;

        sftp.write(remote_path, data).await.map_err(|e| InfraError::Sftp(e.to_string()))?;

        Ok(())
    }

    /// Download a file via SFTP.
    #[instrument(skip(self))]
    pub async fn download_file(&self, remote_path: &str) -> Result<Vec<u8>, InfraError> {
        let channel =
            self.handle.channel_open_session().await.map_err(|e| InfraError::Ssh(e.to_string()))?;

        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| InfraError::Sftp(e.to_string()))?;

        let data = sftp.read(remote_path).await.map_err(|e| InfraError::Sftp(e.to_string()))?;

        Ok(data)
    }

    /// Get the config for this connection.
    #[must_use]
    pub fn config(&self) -> &SshConfig {
        &self.config
    }
}
