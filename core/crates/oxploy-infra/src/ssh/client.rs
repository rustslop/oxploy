//! SSH client wrapper using russh 0.65 and russh-sftp 2.

#![allow(clippy::cast_possible_wrap)]

use std::collections::HashMap;
use std::future::{Future, ready};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use russh::ChannelMsg;
use russh::client;
use russh::keys::{
    PrivateKeyWithHashAlg, PublicKey, PublicKeyBase64, decode_secret_key, load_secret_key,
};
use russh_sftp::client::SftpSession;
use tracing::instrument;

use crate::error::InfraError;

/// Interval between SSH keepalive packets on pooled connections.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
/// Maximum unanswered keepalives before russh closes a dead session.
const KEEPALIVE_MAX: usize = 3;
/// Timeout for an active SSH health check ping.
const HEALTH_CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a command told to end has to end by itself before it is killed
/// ([`SshStreamExec::stop`], and an exec in a container the same way).
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(2);

/// SSH client handler with trust-on-first-use host key verification.
///
/// On first connection to a host, the server's public key is stored in
/// a known_hosts file. On subsequent connections, the key is verified
/// against the stored entry. Key mismatches are rejected (MITM protection).
/// Exit statuses the handler has seen, by channel: russh calls
/// `exit_status` on the handler even when the status packet arrives after
/// the channel was closed and removed, which drops it from the channel's
/// own queue — a command's exit code must not depend on that race.
pub(crate) type ExitStatuses = Arc<StdMutex<HashMap<russh::ChannelId, i32>>>;

/// How long a finished command waits for its exit status to be recorded by
/// the handler after its channel closed without one (see [`ExitStatuses`]).
const EXIT_STATUS_GRACE: Duration = Duration::from_secs(2);

pub(crate) struct ClientHandler {
    known_hosts_path: PathBuf,
    host: String,
    port: u16,
    exit_statuses: ExitStatuses,
}

impl ClientHandler {
    /// Create a new handler for host key verification.
    pub fn new(known_hosts_path: PathBuf, host: String, port: u16) -> Self {
        Self { known_hosts_path, host, port, exit_statuses: Arc::default() }
    }

    /// The exit-status record this handler writes into, to be kept by the
    /// client it authenticates.
    pub fn exit_statuses(&self) -> ExitStatuses {
        Arc::clone(&self.exit_statuses)
    }

    /// Synchronous host key verification and first-connect storage (see the
    /// struct docs); `check_server_key` wraps it in an already-complete
    /// future.
    fn verify_and_store(&self, server_public_key: &PublicKey) -> Result<bool, InfraError> {
        let key_base64 = server_public_key.public_key_base64();
        let entry = format!("{}:{} {}", self.host, self.port, key_base64);

        if self.known_hosts_path.exists() {
            let contents = std::fs::read_to_string(&self.known_hosts_path)
                .map_err(|e| InfraError::ssh_msg(format!("Failed to read known_hosts: {e}")))?;
            for line in contents.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some(stored_key) =
                    line.strip_prefix(&format!("{}:{} ", self.host, self.port))
                {
                    if stored_key == key_base64 {
                        return Ok(true);
                    }
                    tracing::error!(
                        host = %self.host,
                        port = self.port,
                        "SSH host key mismatch — possible MITM attack"
                    );
                    return Ok(false);
                }
            }
        }

        // First connection: trust and store.
        if let Some(parent) = self.known_hosts_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                InfraError::ssh_msg(format!("Failed to create known_hosts dir: {e}"))
            })?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.known_hosts_path)
            .map_err(|e| InfraError::ssh_msg(format!("Failed to open known_hosts: {e}")))?;
        use std::io::Write;
        writeln!(file, "{entry}")
            .map_err(|e| InfraError::ssh_msg(format!("Failed to write known_hosts: {e}")))?;

        tracing::info!(
            host = %self.host,
            port = self.port,
            "First connection — stored host key in known_hosts"
        );
        Ok(true)
    }
}

impl std::fmt::Debug for ClientHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientHandler")
            .field("host", &self.host)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl client::Handler for ClientHandler {
    type Error = InfraError;

    // The whole verification finishes synchronously (clippy 1.99:
    // `unused_async_trait_impl`), so return an already-complete future.
    // russh 0.65 hands the handler a `PublicKeyOrCertificate` (plain host
    // keys and OpenSSH certificates alike); verification stores and compares
    // the underlying public key either way, as before.
    fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> impl Future<Output = Result<bool, Self::Error>> {
        let public_key = server_public_key.public_key();
        ready(self.verify_and_store(&public_key))
    }

    // Recording the status is synchronous (see `check_server_key` on the
    // clippy lint), so return an already-complete future.
    fn exit_status(
        &mut self,
        channel: russh::ChannelId,
        exit_status: u32,
        _session: &mut client::Session,
    ) -> impl Future<Output = Result<(), Self::Error>> {
        self.exit_statuses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(channel, exit_status as i32);
        ready(Ok(()))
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
    /// Underlying jump-host session kept alive while this tunneled session is open.
    jump_client: Option<Arc<Self>>,
    /// Exit statuses recorded by the handler (see [`ExitStatuses`]).
    exit_statuses: ExitStatuses,
}

impl std::fmt::Debug for SshClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshClient").field("config", &self.config).finish_non_exhaustive()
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

/// One streamed chunk from a remote SSH command.
#[derive(Debug, Clone)]
pub enum SshChunk {
    /// Raw stdout bytes.
    Stdout(Vec<u8>),
    /// Lossy-decoded stderr text.
    Stderr(String),
}

/// Streaming handle for a remote command executed over SSH.
pub struct SshStreamExec {
    channel: russh::Channel<client::Msg>,
    channel_id: russh::ChannelId,
    exit_statuses: ExitStatuses,
    exit_code: i32,
}

impl std::fmt::Debug for SshStreamExec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshStreamExec").field("exit_code", &self.exit_code).finish_non_exhaustive()
    }
}

impl SshStreamExec {
    /// Read the next stdout or stderr chunk, or `None` once the channel closes.
    pub async fn next_chunk(&mut self) -> Option<SshChunk> {
        loop {
            let Some(msg) = self.channel.wait().await else {
                self.exit_code = await_recorded_exit_status(
                    &self.exit_statuses,
                    self.channel_id,
                    self.exit_code,
                )
                .await;
                return None;
            };
            match msg {
                ChannelMsg::Data { data } => return Some(SshChunk::Stdout(data.to_vec())),
                ChannelMsg::ExtendedData { data, ext: 1 } => {
                    return Some(SshChunk::Stderr(String::from_utf8_lossy(&data).into_owned()));
                }
                ChannelMsg::ExitStatus { exit_status } => {
                    self.exit_code = exit_status as i32;
                }
                ChannelMsg::Close => {
                    self.exit_code = await_recorded_exit_status(
                        &self.exit_statuses,
                        self.channel_id,
                        self.exit_code,
                    )
                    .await;
                    return None;
                }
                _ => {}
            }
        }
    }

    /// Exit code reported by the remote process (`-1` if none was received).
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }

    /// End the command of this stream where what waited for it has stopped
    /// waiting, and close its channel.
    ///
    /// A closed channel does not end a command that has no terminal: `sshd`
    /// keeps it until it ends by itself, which it does on a write alone. So
    /// the process group of the command is told to end first, as `timeout`
    /// does, and killed where it has not [`STOP_GRACE`] later. What the
    /// command writes meanwhile is let go.
    ///
    /// A server that does not know the `signal` request ignores it, and the
    /// command then ends no sooner than on a write to the closed channel.
    pub async fn stop(&mut self) {
        let _ = self.channel.signal(russh::Sig::TERM).await;
        let ended =
            tokio::time::timeout(STOP_GRACE, async { while self.next_chunk().await.is_some() {} })
                .await
                .is_ok();
        if !ended {
            let _ = self.channel.signal(russh::Sig::KILL).await;
        }
        let _ = self.channel.close().await;
    }
}

/// The exit code of a finished command: `current` when the channel itself
/// reported it, else the one the handler recorded for the channel, waited
/// for briefly — the status packet can be processed after the channel's
/// own queue has closed (see [`ExitStatuses`]). The record entry is taken
/// either way, so a later command reusing the channel id starts clean.
async fn await_recorded_exit_status(
    statuses: &ExitStatuses,
    channel: russh::ChannelId,
    current: i32,
) -> i32 {
    let taken = statuses.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&channel);
    if current != -1 || taken.is_some() {
        return current.max(taken.unwrap_or(-1));
    }
    let deadline = tokio::time::Instant::now() + EXIT_STATUS_GRACE;
    loop {
        let recorded =
            statuses.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&channel);
        if let Some(recorded) = recorded {
            return recorded;
        }
        if tokio::time::Instant::now() >= deadline {
            return -1;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
impl SshClient {
    /// Default known_hosts path relative to the data directory.
    pub fn default_known_hosts_path(data_dir: &str) -> PathBuf {
        PathBuf::from(data_dir).join("known_hosts")
    }

    fn client_config() -> Arc<client::Config> {
        Arc::new(client::Config {
            keepalive_interval: Some(KEEPALIVE_INTERVAL),
            keepalive_max: KEEPALIVE_MAX,
            nodelay: true,
            ..client::Config::default()
        })
    }

    /// Connect to an SSH server with password authentication.
    #[instrument(skip(password))]
    pub async fn connect(
        host: &str,
        port: u16,
        username: &str,
        password: &str,
        known_hosts_path: &Path,
    ) -> Result<Self, InfraError> {
        let config = Self::client_config();
        let handler = ClientHandler::new(known_hosts_path.to_path_buf(), host.to_string(), port);
        let exit_statuses = handler.exit_statuses();
        let mut handle = client::connect(config, (host, port), handler)
            .await
            .map_err(|e| InfraError::Ssh(Box::new(e)))?;

        let auth_result = handle
            .authenticate_password(username, password)
            .await
            .map_err(|e| InfraError::Ssh(Box::new(e)))?;

        if !auth_result.success() {
            return Err(InfraError::ssh_msg("Authentication failed"));
        }

        let config = SshConfig {
            host: host.to_string(),
            port,
            username: username.to_string(),
            password: Some(password.to_string()),
        };

        Ok(Self { handle, config, jump_client: None, exit_statuses })
    }

    /// Execute a command on the remote server.
    #[instrument(skip(self))]
    pub async fn execute_command(&self, command: &str) -> Result<CommandOutput, InfraError> {
        let mut channel =
            self.handle.channel_open_session().await.map_err(|e| InfraError::Ssh(Box::new(e)))?;

        channel.exec(true, command).await.map_err(|e| InfraError::Ssh(Box::new(e)))?;
        let channel_id = channel.id();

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
                // EOF says no more data is coming; the exit status is a
                // separate message and can still be on its way, so reading
                // goes on until the channel closes (a `None` above). Other
                // messages carry nothing this call needs.
                _ => {}
            }
        }
        let exit_code =
            await_recorded_exit_status(&self.exit_statuses, channel_id, exit_code).await;

        Ok(CommandOutput {
            exit_code,
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }

    /// Start a remote command and return a streaming handle over its stdout/stderr.
    #[instrument(skip(self))]
    pub async fn start_command_stream(&self, command: &str) -> Result<SshStreamExec, InfraError> {
        let channel =
            self.handle.channel_open_session().await.map_err(|e| InfraError::Ssh(Box::new(e)))?;
        channel.exec(true, command).await.map_err(|e| InfraError::Ssh(Box::new(e)))?;
        Ok(SshStreamExec {
            channel_id: channel.id(),
            channel,
            exit_statuses: Arc::clone(&self.exit_statuses),
            exit_code: -1,
        })
    }

    /// Execute a remote command, streaming `reader` into its stdin without
    /// buffering the whole payload in memory.
    #[instrument(skip(self, reader))]
    pub async fn execute_command_with_stdin_stream<R>(
        &self,
        command: &str,
        reader: R,
    ) -> Result<(CommandOutput, u64), InfraError>
    where
        R: tokio::io::AsyncRead + Unpin + Send,
    {
        self.execute_command_with_stdin_stream_tapping(command, reader, |_| {}).await
    }

    /// [`Self::execute_command_with_stdin_stream`], which also hands `tap` each chunk the command
    /// writes as it arrives, so that a log can be read while the command still runs. What
    /// comes back is the same.
    #[instrument(skip(self, reader, tap))]
    pub async fn execute_command_with_stdin_stream_tapping<R, F>(
        &self,
        command: &str,
        mut reader: R,
        mut tap: F,
    ) -> Result<(CommandOutput, u64), InfraError>
    where
        R: tokio::io::AsyncRead + Unpin + Send,
        F: FnMut(SshChunk) + Send,
    {
        use tokio::io::AsyncReadExt;

        let mut channel =
            self.handle.channel_open_session().await.map_err(|e| InfraError::Ssh(Box::new(e)))?;
        channel.exec(true, command).await.map_err(|e| InfraError::Ssh(Box::new(e)))?;
        let channel_id = channel.id();

        let mut buf = vec![0u8; 16_384];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit_code = -1_i32;
        let mut total_written = 0_u64;
        let mut stdin_done = false;
        let mut read_err: Option<std::io::Error> = None;

        loop {
            if stdin_done {
                let Some(msg) = channel.wait().await else {
                    break;
                };
                match msg {
                    ChannelMsg::Data { data } => {
                        if stdout.len() < 65_536 {
                            stdout.extend_from_slice(&data);
                        }
                        tap(SshChunk::Stdout(data.to_vec()));
                    }
                    ChannelMsg::ExtendedData { data, ext: 1 } => {
                        if stderr.len() < 65_536 {
                            stderr.extend_from_slice(&data);
                        }
                        tap(SshChunk::Stderr(String::from_utf8_lossy(&data).into_owned()));
                    }
                    ChannelMsg::ExitStatus { exit_status } => {
                        exit_code = exit_status as i32;
                    }
                    ChannelMsg::Close => break,
                    _ => {}
                }
            } else {
                tokio::select! {
                    // Reading from stdin stream; dropping on cancellation does not lose bytes already read.
                    res = reader.read(&mut buf) => {
                        match res {
                            Ok(0) => {
                                stdin_done = true;
                                let _ = channel.eof().await;
                            }
                            Ok(n) => {
                                total_written = total_written.saturating_add(n as u64);
                                if channel.data(&buf[..n]).await.is_err() {
                                    stdin_done = true;
                                }
                            }
                            Err(e) => {
                                read_err = Some(e);
                                stdin_done = true;
                                let _ = channel.eof().await;
                            }
                        }
                    }
                    // Waiting on SSH channel messages is cancel-safe in russh.
                    msg = channel.wait() => {
                        match msg {
                            Some(ChannelMsg::Data { data }) => {
                                if stdout.len() < 65_536 {
                                    stdout.extend_from_slice(&data);
                                }
                                tap(SshChunk::Stdout(data.to_vec()));
                            }
                            Some(ChannelMsg::ExtendedData { data, ext: 1 }) => {
                                if stderr.len() < 65_536 {
                                    stderr.extend_from_slice(&data);
                                }
                                tap(SshChunk::Stderr(String::from_utf8_lossy(&data).into_owned()));
                            }
                            Some(ChannelMsg::ExitStatus { exit_status }) => {
                                exit_code = exit_status as i32;
                            }
                            Some(ChannelMsg::Close) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        }

        let exit_code =
            await_recorded_exit_status(&self.exit_statuses, channel_id, exit_code).await;
        if let Some(e) = read_err
            && exit_code == 0
        {
            return Err(InfraError::Io(e));
        }

        Ok((
            CommandOutput {
                exit_code,
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
            },
            total_written,
        ))
    }

    async fn open_sftp(&self) -> Result<SftpSession, InfraError> {
        let channel =
            self.handle.channel_open_session().await.map_err(|e| InfraError::Ssh(Box::new(e)))?;
        channel.request_subsystem(true, "sftp").await.map_err(|e| InfraError::Ssh(Box::new(e)))?;
        SftpSession::new(channel.into_stream()).await.map_err(|e| InfraError::Sftp(Box::new(e)))
    }

    /// Upload a file via SFTP, creating and truncating it.
    ///
    /// `SftpSession::write` opens without `CREATE`, so it fails on a new
    /// file and leaves a stale tail on a shorter rewrite; `create` is the
    /// create-and-truncate open this means. The parent directory is made
    /// first, and where the SFTP write still answers `No such file` the
    /// bytes go over the exec channel instead, base64-armoured. The SFTP
    /// error is kept when the fallback also fails.
    #[instrument(skip(self, data))]
    pub async fn upload_file(&self, remote_path: &str, data: &[u8]) -> Result<(), InfraError> {
        use tokio::io::AsyncWriteExt as _;

        fn quoted(text: &str) -> String {
            format!("'{}'", text.replace('\'', "'\\''"))
        }
        if let Some(parent) =
            Path::new(remote_path).parent().filter(|parent| !parent.as_os_str().is_empty())
        {
            let _ = self
                .execute_command(&format!("mkdir -p {}", quoted(&parent.to_string_lossy())))
                .await;
        }
        let sftp = self.open_sftp().await?;
        let write_via_sftp = async {
            let mut file = sftp.create(remote_path).await?;
            file.write_all(data).await?;
            Ok::<(), russh_sftp::client::error::Error>(())
        };
        match write_via_sftp.await {
            Ok(()) => Ok(()),
            Err(error) => {
                use base64::Engine as _;
                let encoded = base64::engine::general_purpose::STANDARD.encode(data);
                let command =
                    format!("printf %s {} | base64 -d > {}", quoted(&encoded), quoted(remote_path));
                match self.execute_command(&command).await {
                    Ok(out) if out.exit_code == 0 => Ok(()),
                    _ => Err(InfraError::Sftp(Box::new(error))),
                }
            }
        }
    }
    }

    /// Download a file via SFTP.
    #[instrument(skip(self))]
    pub async fn download_file(&self, remote_path: &str) -> Result<Vec<u8>, InfraError> {
        let sftp = self.open_sftp().await?;
        let data = sftp.read(remote_path).await.map_err(|e| InfraError::Sftp(Box::new(e)))?;
        Ok(data)
    }

    /// Rename a file via SFTP.
    #[instrument(skip(self))]
    pub async fn rename_file(&self, from: &str, to: &str) -> Result<(), InfraError> {
        let sftp = self.open_sftp().await?;
        sftp.rename(from, to).await.map_err(|e| InfraError::Sftp(Box::new(e)))?;
        Ok(())
    }

    /// Remove a file via SFTP.
    #[instrument(skip(self))]
    pub async fn remove_file(&self, remote_path: &str) -> Result<(), InfraError> {
        let sftp = self.open_sftp().await?;
        sftp.remove_file(remote_path).await.map_err(|e| InfraError::Sftp(Box::new(e)))?;
        Ok(())
    }

    /// Check whether a remote path exists via SFTP.
    #[instrument(skip(self))]
    pub async fn file_exists(&self, remote_path: &str) -> Result<bool, InfraError> {
        let sftp = self.open_sftp().await?;
        sftp.try_exists(remote_path).await.map_err(|e| InfraError::Sftp(Box::new(e)))
    }

    /// Decode an SSH private key and return its OpenSSH public key string.
    pub fn validate_private_key(key_content: &str) -> Result<String, InfraError> {
        let key_pair = decode_secret_key(key_content, None)
            .map_err(|e| InfraError::ssh_msg(format!("Failed to decode private key: {e}")))?;
        key_pair
            .public_key()
            .to_openssh()
            .map_err(|e| InfraError::ssh_msg(format!("Failed to encode public key: {e}")))
    }

    /// Connect to an SSH server with SSH key authentication (from file path).
    #[instrument(skip_all)]
    pub async fn connect_with_key_file(
        host: &str,
        port: u16,
        username: &str,
        key_path: &str,
        passphrase: Option<&str>,
        known_hosts_path: &Path,
    ) -> Result<Self, InfraError> {
        let key_pair = load_secret_key(key_path, passphrase)
            .map_err(|e| InfraError::ssh_msg(format!("Failed to load key: {e}")))?;

        Self::connect_with_key_pair(host, port, username, Arc::new(key_pair), known_hosts_path)
            .await
    }

    /// Connect to an SSH server with an in-memory SSH key.
    #[instrument(skip(key_content, passphrase))]
    pub async fn connect_with_key_memory(
        host: &str,
        port: u16,
        username: &str,
        key_content: &str,
        passphrase: Option<&str>,
        known_hosts_path: &Path,
    ) -> Result<Self, InfraError> {
        let key_pair = decode_secret_key(key_content, passphrase)
            .map_err(|e| InfraError::ssh_msg(format!("Failed to decode key: {e}")))?;

        Self::connect_with_key_pair(host, port, username, Arc::new(key_pair), known_hosts_path)
            .await
    }

    /// Connect to an SSH server with an in-memory SSH key, tunneled through an
    /// already-connected jump host via SSH `direct-tcpip` forwarding.
    #[instrument(skip(key_content, passphrase, jump_client))]
    pub async fn connect_with_key_memory_via_jump(
        host: &str,
        port: u16,
        username: &str,
        key_content: &str,
        passphrase: Option<&str>,
        known_hosts_path: &Path,
        jump_client: Arc<Self>,
    ) -> Result<Self, InfraError> {
        let key_pair = decode_secret_key(key_content, passphrase)
            .map_err(|e| InfraError::ssh_msg(format!("Failed to decode key: {e}")))?;

        Self::connect_with_key_pair_via_jump(
            host,
            port,
            username,
            Arc::new(key_pair),
            known_hosts_path,
            jump_client,
        )
        .await
    }

    /// Connect to an SSH server with an in-memory SSH key, carried through the
    /// Cloudflare Tunnel that `hostname` names (DNS-008).
    ///
    /// `cloudflared access ssh` runs on the panel host, as the `ProxyCommand`
    /// OpenSSH would run: its output is what the server sends and its input
    /// what the client sends. `host` and `port` name the server in
    /// `known_hosts`, as on a direct connection. The process lives as long as
    /// the session and is killed with it.
    ///
    /// # Errors
    ///
    /// [`InfraError`] when `cloudflared` cannot be started or does not carry
    /// the connection, or when the key, the host key or the authentication is
    /// refused.
    #[instrument(skip(key_content, passphrase), fields(host = %host, port = %port, tunnel_host = %hostname))]
    pub async fn connect_with_key_memory_via_cloudflared(
        hostname: &str,
        host: &str,
        port: u16,
        username: &str,
        key_content: &str,
        passphrase: Option<&str>,
        known_hosts_path: &Path,
    ) -> Result<Self, InfraError> {
        let key_pair = decode_secret_key(key_content, passphrase)
            .map_err(|e| InfraError::ssh_msg(format!("Failed to decode key: {e}")))?;

        let (stream, stderr) = cloudflared_access(hostname)?;
        let config = Self::client_config();
        let handler = ClientHandler::new(known_hosts_path.to_path_buf(), host.to_string(), port);
        let exit_statuses = handler.exit_statuses();
        let handle = match client::connect_stream(config, stream, handler).await {
            Ok(handle) => handle,
            Err(e) => return Err(cloudflared_failed(hostname, e, stderr).await),
        };

        Self::finish_key_auth(handle, host, port, username, Arc::new(key_pair), None, exit_statuses)
            .await
    }

    /// Internal: authenticate an open russh handle with a public key and build `SshClient`.
    async fn finish_key_auth(
        mut handle: client::Handle<ClientHandler>,
        host: &str,
        port: u16,
        username: &str,
        key_pair: Arc<russh::keys::PrivateKey>,
        jump_client: Option<Arc<Self>>,
        exit_statuses: ExitStatuses,
    ) -> Result<Self, InfraError> {
        let hash_alg =
            handle.best_supported_rsa_hash().await.map_err(|e| InfraError::Ssh(Box::new(e)))?;

        let auth_key = PrivateKeyWithHashAlg::new(key_pair, hash_alg.flatten());

        let auth_result = handle
            .authenticate_publickey(username, auth_key)
            .await
            .map_err(|e| InfraError::Ssh(Box::new(e)))?;

        if !auth_result.success() {
            return Err(InfraError::ssh_msg("Public key authentication failed"));
        }

        let ssh_config = SshConfig {
            host: host.to_string(),
            port,
            username: username.to_string(),
            password: None,
        };

        Ok(Self { handle, config: ssh_config, jump_client, exit_statuses })
    }

    /// Internal: connect directly using a pre-loaded key pair.
    async fn connect_with_key_pair(
        host: &str,
        port: u16,
        username: &str,
        key_pair: Arc<russh::keys::PrivateKey>,
        known_hosts_path: &Path,
    ) -> Result<Self, InfraError> {
        let config = Self::client_config();
        let handler = ClientHandler::new(known_hosts_path.to_path_buf(), host.to_string(), port);
        let exit_statuses = handler.exit_statuses();
        let handle = client::connect(config, (host, port), handler)
            .await
            .map_err(|e| InfraError::Ssh(Box::new(e)))?;

        Self::finish_key_auth(handle, host, port, username, key_pair, None, exit_statuses).await
    }

    /// Internal: connect through a jump host's `direct-tcpip` channel using a pre-loaded key pair.
    async fn connect_with_key_pair_via_jump(
        host: &str,
        port: u16,
        username: &str,
        key_pair: Arc<russh::keys::PrivateKey>,
        known_hosts_path: &Path,
        jump_client: Arc<Self>,
    ) -> Result<Self, InfraError> {
        let channel = jump_client
            .handle()
            .channel_open_direct_tcpip(host, u32::from(port), "127.0.0.1", 0)
            .await
            .map_err(|e| {
                InfraError::ssh_msg(format!(
                    "Failed to open direct-tcpip jump channel to {host}:{port}: {e}"
                ))
            })?;

        let config = Self::client_config();
        let handler = ClientHandler::new(known_hosts_path.to_path_buf(), host.to_string(), port);
        let exit_statuses = handler.exit_statuses();
        let handle = client::connect_stream(config, channel.into_stream(), handler)
            .await
            .map_err(|e| InfraError::Ssh(Box::new(e)))?;

        Self::finish_key_auth(
            handle,
            host,
            port,
            username,
            key_pair,
            Some(jump_client),
            exit_statuses,
        )
        .await
    }

    /// Returns `true` if this SSH session or its underlying jump session has closed.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed() || self.jump_client.as_ref().is_some_and(|jump| jump.is_closed())
    }

    /// Actively check whether the SSH session is alive and responsive.
    ///
    /// Sends an SSH `keepalive@openssh.com` global request and waits for the
    /// peer's reply within [`HEALTH_CHECK_TIMEOUT`].
    #[instrument(skip(self), fields(host = %self.config.host, port = self.config.port))]
    pub async fn health_check(&self) -> bool {
        if self.is_closed() {
            return false;
        }
        match tokio::time::timeout(HEALTH_CHECK_TIMEOUT, self.handle.send_ping()).await {
            Ok(Ok(())) => !self.is_closed(),
            Ok(Err(_)) | Err(_) => false,
        }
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
    #[instrument(skip(self))]
    pub async fn open_pty_shell(&self, cols: u16, rows: u16) -> Result<PtySession, InfraError> {
        let channel =
            self.handle.channel_open_session().await.map_err(|e| InfraError::Ssh(Box::new(e)))?;

        channel
            .request_pty(false, "xterm-256color", cols.into(), rows.into(), 0, 0, &[])
            .await
            .map_err(|e| InfraError::Ssh(Box::new(e)))?;

        channel.request_shell(true).await.map_err(|e| InfraError::Ssh(Box::new(e)))?;

        Ok(PtySession { channel })
    }

    /// Gracefully disconnect the SSH session.
    #[instrument(skip(self))]
    pub async fn disconnect(&self) {
        let _ =
            self.handle.disconnect(russh::Disconnect::ByApplication, "session closed", "en").await;
    }
}

/// An interactive PTY shell session over SSH.
#[derive(Debug)]
pub struct PtySession {
    channel: russh::Channel<client::Msg>,
}

impl PtySession {
    /// Write data to the PTY stdin.
    #[instrument(skip_all)]
    pub async fn write_stdin(&mut self, data: &[u8]) -> Result<(), InfraError> {
        self.channel.data(data).await.map_err(|e| InfraError::Ssh(Box::new(e)))
    }

    /// Resize the PTY window.
    #[instrument(skip_all)]
    pub async fn resize(&mut self, cols: u16, rows: u16) -> Result<(), InfraError> {
        self.channel
            .window_change(cols.into(), rows.into(), 0, 0)
            .await
            .map_err(|e| InfraError::Ssh(Box::new(e)))
    }

    /// Wait for the next output event from the PTY.
    ///
    /// Returns `None` when the channel closes.
    #[instrument(skip_all)]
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

/// The binary `cloudflared access` runs from on the panel host, as OpenSSH's
/// `ProxyCommand` would run it (DNS-008).
const CLOUDFLARED_BIN: &str = "cloudflared";

/// The most of what `cloudflared access` writes to its stderr that is kept,
/// to say why a connection was not carried.
const CLOUDFLARED_STDERR_TAIL: usize = 2048;

/// How long a connection that was not carried waits for `cloudflared access`
/// to end and say why.
const CLOUDFLARED_EXIT_WAIT: Duration = Duration::from_secs(2);

/// An SSH connection that `cloudflared access ssh` carries: the stdio of that
/// process. The process is killed with the stream, so none outlives its
/// session.
pub(crate) struct CloudflaredStream {
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    child: tokio::process::Child,
}

impl std::fmt::Debug for CloudflaredStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CloudflaredStream")
    }
}

impl Drop for CloudflaredStream {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

impl tokio::io::AsyncRead for CloudflaredStream {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for CloudflaredStream {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.stdin).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stdin).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

/// Start `cloudflared access ssh --hostname hostname` on the panel host and
/// return its stdio as a connection, with the task that collects what the
/// process writes to its stderr and ends when the process does.
fn cloudflared_access(
    hostname: &str,
) -> Result<(CloudflaredStream, tokio::task::JoinHandle<String>), InfraError> {
    use tokio::io::AsyncReadExt as _;

    let mut command = tokio::process::Command::new(CLOUDFLARED_BIN);
    command
        .arg("access")
        .arg("ssh")
        .arg("--hostname")
        .arg(hostname)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|e| {
        InfraError::OperationFailed(format!(
            "`{CLOUDFLARED_BIN} access ssh --hostname {hostname}` could not be started on the \
             panel host: {e}"
        ))
    })?;
    let pipe = |name: &str| {
        InfraError::OperationFailed(format!(
            "`{CLOUDFLARED_BIN} access` was started without a pipe for its {name}"
        ))
    };
    let stdin = child.stdin.take().ok_or_else(|| pipe("input"))?;
    let stdout = child.stdout.take().ok_or_else(|| pipe("output"))?;
    let mut stderr = child.stderr.take().ok_or_else(|| pipe("errors"))?;

    let said = tokio::spawn(async move {
        let mut kept = Vec::new();
        let mut buf = [0u8; 2048];
        loop {
            match stderr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    kept.extend_from_slice(&buf[..n]);
                    if kept.len() > CLOUDFLARED_STDERR_TAIL {
                        let cut = kept.len() - CLOUDFLARED_STDERR_TAIL;
                        kept.drain(..cut);
                    }
                }
            }
        }
        String::from_utf8_lossy(&kept).trim().to_owned()
    });

    Ok((CloudflaredStream { stdin, stdout, child }, said))
}

/// Why a connection was not carried: the error the SSH client met, and what
/// `cloudflared access` said where it ended in time to say it.
async fn cloudflared_failed(
    hostname: &str,
    error: InfraError,
    said: tokio::task::JoinHandle<String>,
) -> InfraError {
    let said = tokio::time::timeout(CLOUDFLARED_EXIT_WAIT, said)
        .await
        .ok()
        .and_then(std::result::Result::ok)
        .filter(|said| !said.is_empty());
    let head = format!(
        "`{CLOUDFLARED_BIN} access ssh --hostname {hostname}` did not carry the connection: {error}"
    );
    match said {
        Some(said) => InfraError::ssh_msg(format!("{head}; {CLOUDFLARED_BIN} said: {said}")),
        None => InfraError::ssh_msg(head),
    }
}
