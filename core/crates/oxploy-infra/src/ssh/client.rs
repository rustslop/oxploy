//! SSH client wrapper using russh 0.60 and russh-sftp 2.

#![allow(clippy::missing_errors_doc, clippy::missing_const_for_fn, clippy::cast_possible_wrap)]

use std::sync::Arc;

use russh::ChannelMsg;
use russh::client;
use russh::keys::{PublicKey, PrivateKeyWithHashAlg, load_secret_key, decode_secret_key};
use russh_sftp::client::SftpSession;
use tracing::instrument;

use crate::error::InfraError;

/// Simple SSH handler that accepts any server key.
#[derive(Debug)]
pub(crate) struct ClientHandler;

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

    /// Connect to an SSH server with SSH key authentication (from file path).
    #[instrument(skip_all)]
    pub async fn connect_with_key_file(
        host: &str,
        port: u16,
        username: &str,
        key_path: &str,
        passphrase: Option<&str>,
    ) -> Result<Self, InfraError> {
        let key_pair = load_secret_key(key_path, passphrase)
            .map_err(|e| InfraError::Ssh(format!("Failed to load key: {e}")))?;

        Self::connect_with_key_pair(host, port, username, Arc::new(key_pair)).await
    }

    /// Connect to an SSH server with an in-memory SSH key.
    #[instrument(skip(key_content, passphrase))]
    pub async fn connect_with_key_memory(
        host: &str,
        port: u16,
        username: &str,
        key_content: &str,
        passphrase: Option<&str>,
    ) -> Result<Self, InfraError> {
        let key_pair = decode_secret_key(key_content, passphrase)
            .map_err(|e| InfraError::Ssh(format!("Failed to decode key: {e}")))?;

        Self::connect_with_key_pair(host, port, username, Arc::new(key_pair)).await
    }

    /// Internal: connect using a pre-loaded key pair.
    async fn connect_with_key_pair(
        host: &str,
        port: u16,
        username: &str,
        key_pair: Arc<russh::keys::PrivateKey>,
    ) -> Result<Self, InfraError> {
        let config = Arc::new(client::Config::default());
        let handler = ClientHandler;
        let mut handle = client::connect(config, (host, port), handler)
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        let hash_alg = handle
            .best_supported_rsa_hash()
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        let auth_key = PrivateKeyWithHashAlg::new(key_pair, hash_alg.flatten());

        let auth_result = handle
            .authenticate_publickey(username, auth_key)
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        if !auth_result.success() {
            return Err(InfraError::Ssh("Public key authentication failed".to_string()));
        }

        let ssh_config = SshConfig {
            host: host.to_string(),
            port,
            username: username.to_string(),
            password: None,
        };

        Ok(Self { handle, config: ssh_config })
    }

    /// Get the config for this connection.
    #[must_use]
    pub fn config(&self) -> &SshConfig {
        &self.config
    }

    /// Get a reference to the underlying russh handle.
    ///
    /// Used for advanced operations like direct-tcpip channel forwarding.
    #[must_use]
    pub(crate) fn handle(&self) -> &client::Handle<ClientHandler> {
        &self.handle
    }

    /// Open an interactive PTY shell session.
    ///
    /// Returns a `PtySession` that can be used to write stdin and read stdout/stderr.
    pub async fn open_pty_shell(
        &self,
        cols: u16,
        rows: u16,
    ) -> Result<PtySession, InfraError> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        channel
            .request_pty(
                false,
                "xterm-256color",
                cols.into(),
                rows.into(),
                0,
                0,
                &[],
            )
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        channel
            .request_shell(true)
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))?;

        Ok(PtySession { channel })
    }
}

/// An interactive PTY shell session over SSH.
#[derive(Debug)]
pub struct PtySession {
    channel: russh::Channel<client::Msg>,
}

impl PtySession {
    /// Write data to the PTY stdin.
    pub async fn write_stdin(&mut self, data: &[u8]) -> Result<(), InfraError> {
        self.channel
            .data(data)
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))
    }

    /// Resize the PTY window.
    pub async fn resize(&mut self, cols: u16, rows: u16) -> Result<(), InfraError> {
        self.channel
            .window_change(cols.into(), rows.into(), 0, 0)
            .await
            .map_err(|e| InfraError::Ssh(e.to_string()))
    }

    /// Wait for the next output event from the PTY.
    ///
    /// Returns `None` when the channel closes.
    pub async fn recv(&mut self) -> Option<PtyEvent> {
        let msg = self.channel.wait().await?;
        match msg {
            ChannelMsg::Data { data } => Some(PtyEvent::Stdout(data.to_vec())),
            ChannelMsg::ExtendedData { data, ext: 1 } => Some(PtyEvent::Stderr(data.to_vec())),
            ChannelMsg::ExitStatus { exit_status } => Some(PtyEvent::Exit(exit_status as i32)),
            ChannelMsg::Eof | ChannelMsg::Close => None,
            _ => Some(PtyEvent::Other),
        }
    }
}

/// Events from a PTY session.
#[derive(Debug)]
pub enum PtyEvent {
    /// Data received on stdout.
    Stdout(Vec<u8>),
    /// Data received on stderr.
    Stderr(Vec<u8>),
    /// Process exited with the given code.
    Exit(i32),
    /// Other control message (window change, signal, etc.).
    Other,
}
