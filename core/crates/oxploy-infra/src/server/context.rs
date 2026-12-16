//! Unified server execution context for local and remote servers (D-05).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use oxploy_domain::RuntimeTarget;
use oxploy_domain::mesh::TransportKind;
use sea_orm::{DatabaseConnection, EntityTrait};
use tracing::instrument;

use crate::db::entities::server as server_entity;

use crate::docker::DockerClient;
use crate::docker::registry_auth::normalize_registry_address;
use crate::error::InfraError;
use crate::process::{LocalExecutor, ProcessExecutor, ProcessOutput, RemoteExecutor};
use crate::server::agent_transport::{AgentExecutor, AgentFileApi, AgentHub};
use crate::ssh::{SshClient, SshPool};

/// Default Docker daemon Unix socket path on remote hosts.
const REMOTE_DOCKER_SOCKET: &str = "/var/run/docker.sock";

/// File operations abstracted over the local filesystem and remote SFTP.
#[allow(async_fn_in_trait)]
pub trait FileApi {
    /// Read the full contents of a file.
    async fn read(&self, path: &Path) -> Result<Vec<u8>, InfraError>;

    /// Write bytes to a file, creating or truncating it.
    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), InfraError>;

    /// Atomically rename a file on the target server.
    async fn rename(&self, from: &Path, to: &Path) -> Result<(), InfraError>;

    /// Remove a file from the target server.
    async fn remove(&self, path: &Path) -> Result<(), InfraError>;

    /// Return `true` if the path exists on the target server.
    async fn exists(&self, path: &Path) -> Result<bool, InfraError>;
}

/// Local filesystem implementation of [`FileApi`].
#[derive(Debug, Default, Clone)]
pub struct LocalFileApi;

impl FileApi for LocalFileApi {
    async fn read(&self, path: &Path) -> Result<Vec<u8>, InfraError> {
        tokio::fs::read(path).await.map_err(InfraError::Io)
    }

    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), InfraError> {
        tokio::fs::write(path, data).await.map_err(InfraError::Io)
    }

    async fn rename(&self, from: &Path, to: &Path) -> Result<(), InfraError> {
        tokio::fs::rename(from, to).await.map_err(InfraError::Io)
    }

    async fn remove(&self, path: &Path) -> Result<(), InfraError> {
        tokio::fs::remove_file(path).await.map_err(InfraError::Io)
    }

    async fn exists(&self, path: &Path) -> Result<bool, InfraError> {
        tokio::fs::try_exists(path).await.map_err(InfraError::Io)
    }
}

/// Remote SFTP implementation of [`FileApi`].
#[derive(Clone)]
pub struct RemoteFileApi {
    client: Arc<SshClient>,
}

impl RemoteFileApi {
    /// Create a remote file API backed by an open SSH session.
    #[must_use]
    pub fn new(client: Arc<SshClient>) -> Self {
        Self { client }
    }
}

impl std::fmt::Debug for RemoteFileApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteFileApi").field("config", self.client.config()).finish()
    }
}

fn path_str(path: &Path) -> Result<&str, InfraError> {
    path.to_str().ok_or_else(|| InfraError::InvalidPath(path.to_path_buf()))
}

impl FileApi for RemoteFileApi {
    async fn read(&self, path: &Path) -> Result<Vec<u8>, InfraError> {
        self.client.download_file(path_str(path)?).await
    }

    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), InfraError> {
        self.client.upload_file(path_str(path)?, data).await
    }

    async fn rename(&self, from: &Path, to: &Path) -> Result<(), InfraError> {
        self.client.rename_file(path_str(from)?, path_str(to)?).await
    }

    async fn remove(&self, path: &Path) -> Result<(), InfraError> {
        self.client.remove_file(path_str(path)?).await
    }

    async fn exists(&self, path: &Path) -> Result<bool, InfraError> {
        self.client.file_exists(path_str(path)?).await
    }
}

/// Owned file API dispatching to either the local filesystem or SFTP.
#[derive(Debug, Clone)]
pub enum ServerFiles {
    /// Local filesystem.
    Local(LocalFileApi),
    /// Remote SFTP session.
    Remote(RemoteFileApi),
    /// Files over the outbound agent connection (P21.S01).
    Agent(AgentFileApi),
}

impl FileApi for ServerFiles {
    async fn read(&self, path: &Path) -> Result<Vec<u8>, InfraError> {
        match self {
            Self::Local(api) => api.read(path).await,
            Self::Remote(api) => api.read(path).await,
            Self::Agent(api) => api.read(path).await,
        }
    }

    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), InfraError> {
        match self {
            Self::Local(api) => api.write(path, data).await,
            Self::Remote(api) => api.write(path, data).await,
            Self::Agent(api) => api.write(path, data).await,
        }
    }

    async fn rename(&self, from: &Path, to: &Path) -> Result<(), InfraError> {
        match self {
            Self::Local(api) => api.rename(from, to).await,
            Self::Remote(api) => api.rename(from, to).await,
            Self::Agent(api) => api.rename(from, to).await,
        }
    }

    async fn remove(&self, path: &Path) -> Result<(), InfraError> {
        match self {
            Self::Local(api) => api.remove(path).await,
            Self::Remote(api) => api.remove(path).await,
            Self::Agent(api) => api.remove(path).await,
        }
    }

    async fn exists(&self, path: &Path) -> Result<bool, InfraError> {
        match self {
            Self::Local(api) => api.exists(path).await,
            Self::Remote(api) => api.exists(path).await,
            Self::Agent(api) => api.exists(path).await,
        }
    }
}

/// Owned process executor dispatching to either local shell or remote SSH.
#[derive(Clone)]
pub enum ServerExecutor {
    /// Local shell executor.
    Local(LocalExecutor),
    /// Remote SSH executor.
    Remote(Arc<SshClient>),
    /// Shell over the outbound agent connection (P21.S01).
    Agent(AgentExecutor),
}

impl std::fmt::Debug for ServerExecutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local(_) => f.write_str("ServerExecutor::Local"),
            Self::Remote(client) => {
                f.debug_tuple("ServerExecutor::Remote").field(client.config()).finish()
            }
            Self::Agent(executor) => {
                f.debug_tuple("ServerExecutor::Agent").field(executor).finish()
            }
        }
    }
}

impl ProcessExecutor for ServerExecutor {
    async fn exec(&self, command: &str) -> Result<ProcessOutput, InfraError> {
        match self {
            Self::Local(exec) => exec.exec(command).await,
            Self::Remote(client) => RemoteExecutor::new(client).exec(command).await,
            Self::Agent(executor) => executor.exec(command).await,
        }
    }

    async fn exec_in_dir(
        &self,
        command: &str,
        work_dir: &Path,
    ) -> Result<ProcessOutput, InfraError> {
        match self {
            Self::Local(exec) => exec.exec_in_dir(command, work_dir).await,
            Self::Remote(client) => {
                RemoteExecutor::new(client).exec_in_dir(command, work_dir).await
            }
            Self::Agent(executor) => executor.exec_in_dir(command, work_dir).await,
        }
    }
}

/// Monotonic counter for unique temp-file suffixes in atomic writes.
static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Returns `true` when `server_id` refers to the local Oxploy host.
#[must_use]
pub fn is_local_server_id(server_id: Option<&str>) -> bool {
    matches!(server_id, None | Some("" | "local"))
}

/// The `known_hosts` file a session of the pool is opened with: the one in
/// the data directory of `OXPLOY_DATA_DIR`, `/etc/oxploy` without it.
///
/// A session opened outside the pool, to prove that a server still lets
/// Oxploy in, is held to the same hosts ([`crate::ssh::SshPool::connect_unpooled_for_server`]).
#[must_use]
pub fn configured_known_hosts_path() -> PathBuf {
    let data_dir = std::env::var("OXPLOY_DATA_DIR").unwrap_or_else(|_| "/etc/oxploy".to_owned());
    SshClient::default_known_hosts_path(&data_dir)
}

/// Resolve the [`RuntimeTarget`] configured for `server_id` without opening a
/// Docker or SSH connection.
///
/// Mirrors [`ServerContext::resolve`]: local servers read
/// `OXPLOY_RUNTIME_TARGET` (defaulting to [`RuntimeTarget::Swarm`]); remote
/// servers read `server.runtime_target` from PostgreSQL.
///
/// # Errors
///
/// Returns [`sea_orm::DbErr`] if the database lookup fails.
pub async fn resolve_server_runtime_target(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Result<RuntimeTarget, sea_orm::DbErr> {
    if is_local_server_id(server_id) {
        return Ok(std::env::var("OXPLOY_RUNTIME_TARGET")
            .ok()
            .and_then(|v| RuntimeTarget::parse(&v))
            .unwrap_or(RuntimeTarget::Swarm));
    }
    let id = server_id.unwrap_or_default();
    let target = server_entity::Entity::find_by_id(id)
        .one(db)
        .await?
        .and_then(|s| RuntimeTarget::parse(&s.runtime_target))
        .unwrap_or(RuntimeTarget::Swarm);
    Ok(target)
}

/// Returns `true` when `build_server_id` selects a server distinct from `target_server_id`.
///
/// An unset or empty `build_server_id` means "build on the target server" and returns `false`.
/// Passing `Some("local")` explicitly selects the local Oxploy host, which differs from any
/// remote target server.
#[must_use]
pub fn build_and_target_servers_differ(
    build_server_id: Option<&str>,
    target_server_id: Option<&str>,
) -> bool {
    let Some(raw_build) = build_server_id.filter(|s| !s.is_empty()) else {
        return false;
    };
    let build_canon = if is_local_server_id(Some(raw_build)) { None } else { Some(raw_build) };
    let target_canon = if is_local_server_id(target_server_id) { None } else { target_server_id };
    build_canon != target_canon
}

/// Temporary `docker --config` directory created by [`ServerContext::docker_login`].
#[derive(Debug)]
pub struct DockerAuthSession {
    config_dir: PathBuf,
    registry_host: String,
}

impl DockerAuthSession {
    /// Path of the temporary Docker CLI configuration directory on the owning server.
    #[must_use]
    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// Normalized registry host address logged into this session.
    #[must_use]
    pub fn registry_host(&self) -> &str {
        &self.registry_host
    }
}

/// Single entry point for reaching Docker, a shell, and files on a server.
#[derive(Clone)]
pub struct ServerContext {
    server_id: Option<String>,
    runtime_target: RuntimeTarget,
    docker: DockerClient,
    executor: ServerExecutor,
    files: ServerFiles,
    ssh: Option<Arc<SshClient>>,
    pooled_ssh: bool,
    transport: TransportKind,
}

impl std::fmt::Debug for ServerContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerContext")
            .field("server_id", &self.server_id)
            .field("runtime_target", &self.runtime_target)
            .field("executor", &self.executor)
            .finish_non_exhaustive()
    }
}

impl ServerContext {
    /// Build a local `ServerContext` around an existing `DockerClient`.
    #[must_use]
    pub fn local(docker: DockerClient) -> Self {
        let runtime_target = std::env::var("OXPLOY_RUNTIME_TARGET")
            .ok()
            .and_then(|v| RuntimeTarget::parse(&v))
            .unwrap_or(RuntimeTarget::Swarm);
        Self {
            server_id: None,
            runtime_target,
            docker,
            executor: ServerExecutor::Local(LocalExecutor::new()),
            files: ServerFiles::Local(LocalFileApi),
            ssh: None,
            pooled_ssh: false,
            transport: TransportKind::Ssh,
        }
    }

    /// Override the runtime target on this context (useful for tests).
    #[must_use]
    pub fn with_runtime_target(mut self, runtime_target: RuntimeTarget) -> Self {
        self.runtime_target = runtime_target;
        self
    }

    /// Resolve a `ServerContext` for `server_id`.
    ///
    /// Returns a local context when `server_id` is `None`, empty, or `"local"`.
    /// Otherwise acquires a healthy pooled SSH connection (tunneling through
    /// any configured `jump_server_id` chain) and opens a Docker socket tunnel
    /// over that session. A missing server or key returns an error and never
    /// falls back to local.
    ///
    /// A server whose row names the hostname of the Cloudflare Tunnel that
    /// carries its SSH is reached through that tunnel (DNS-008): the session
    /// goes through `cloudflared access` on the panel host, and the Docker
    /// socket is forwarded over it as over any other session.
    #[instrument(skip(db))]
    pub async fn resolve(
        db: &DatabaseConnection,
        server_id: Option<&str>,
    ) -> Result<Self, InfraError> {
        if is_local_server_id(server_id) {
            let docker = DockerClient::connect_defaults()?;
            return Ok(Self::local(docker));
        }

        let id = server_id.unwrap_or_default();
        let row = server_entity::Entity::find_by_id(id).one(db).await.ok().flatten();
        let runtime_target = row
            .as_ref()
            .and_then(|s| RuntimeTarget::parse(&s.runtime_target))
            .unwrap_or(RuntimeTarget::Swarm);
        let transport =
            row.as_ref().map(|s| TransportKind::parse(&s.transport)).unwrap_or(TransportKind::Ssh);

        // The agent transport (P21.S01): the agent dials the panel, so there
        // is no SSH session to open and no inbound port on the server to
        // reach. A server on this transport with no live agent is an error,
        // loudly: never a silent fall back to local or to SSH (D-05).
        if transport == TransportKind::Agent {
            if !AgentHub::shared().is_connected(id) {
                return Err(InfraError::OperationFailed(format!(
                    "server {id} is on the agent transport but its agent is not connected \
                     to this panel: the operation is refused instead of running locally"
                )));
            }
            let docker = DockerClient::connect_via_agent(id).await?;
            return Ok(Self {
                server_id: Some(id.to_owned()),
                runtime_target,
                docker,
                executor: ServerExecutor::Agent(AgentExecutor::new(id)),
                files: ServerFiles::Agent(AgentFileApi::new(id)),
                ssh: None,
                pooled_ssh: false,
                transport,
            });
        }

        let known_hosts_path = configured_known_hosts_path();

        let ssh = SshPool::global().acquire_for_server(db, id, &known_hosts_path).await?;

        let docker =
            DockerClient::connect_via_shared_ssh_socket(Arc::clone(&ssh), REMOTE_DOCKER_SOCKET)
                .await?;

        Ok(Self {
            server_id: Some(id.to_owned()),
            runtime_target,
            docker,
            executor: ServerExecutor::Remote(Arc::clone(&ssh)),
            files: ServerFiles::Remote(RemoteFileApi::new(Arc::clone(&ssh))),
            ssh: Some(ssh),
            pooled_ssh: true,
            transport,
        })
    }

    /// A context for a server that is not in the database: an SSH session
    /// that is open already, which `server_id` names from here on.
    ///
    /// The instance a cloud builder starts is one (BLD-022): it exists for
    /// a single run of a build, so it is never saved as a server. The
    /// session is this context's alone, and [`Self::close`] disconnects it.
    /// A build asks no runtime target of its machine, so it reads
    /// [`RuntimeTarget::Standalone`], as a machine with Docker alone is.
    ///
    /// # Errors
    ///
    /// [`InfraError`] when the Docker socket of the server cannot be
    /// reached through the session.
    #[instrument(skip_all, fields(server_id))]
    pub async fn from_ssh(server_id: String, ssh: Arc<SshClient>) -> Result<Self, InfraError> {
        let docker =
            DockerClient::connect_via_shared_ssh_socket(Arc::clone(&ssh), REMOTE_DOCKER_SOCKET)
                .await?;
        Ok(Self {
            server_id: Some(server_id),
            runtime_target: RuntimeTarget::Standalone,
            docker,
            executor: ServerExecutor::Remote(Arc::clone(&ssh)),
            files: ServerFiles::Remote(RemoteFileApi::new(Arc::clone(&ssh))),
            ssh: Some(ssh),
            pooled_ssh: false,
            transport: TransportKind::Ssh,
        })
    }

    /// Container runtime target configured for this server (D-07).
    #[must_use]
    pub fn runtime_target(&self) -> RuntimeTarget {
        self.runtime_target
    }

    /// The transport this context reaches its server through (D-04).
    #[must_use]
    pub fn transport_kind(&self) -> TransportKind {
        self.transport
    }

    /// Returns `true` when this context reaches its server over the
    /// outbound agent connection (P21.S01).
    #[must_use]
    pub fn is_agent(&self) -> bool {
        self.transport == TransportKind::Agent
    }

    /// Returns `true` when this context targets the local host.
    #[must_use]
    pub fn is_local(&self) -> bool {
        self.server_id.is_none()
    }

    /// The remote server ID, or `None` for the local host.
    #[must_use]
    pub fn server_id(&self) -> Option<&str> {
        self.server_id.as_deref()
    }

    /// The Docker client targeting this server's daemon.
    #[must_use]
    pub fn docker(&self) -> &DockerClient {
        &self.docker
    }

    /// The process executor targeting this server.
    #[must_use]
    pub fn executor(&self) -> &ServerExecutor {
        &self.executor
    }

    /// The file API targeting this server.
    #[must_use]
    pub fn files(&self) -> &ServerFiles {
        &self.files
    }

    /// The underlying SSH client, if this context targets a remote server.
    #[must_use]
    pub fn ssh(&self) -> Option<&Arc<SshClient>> {
        self.ssh.as_ref()
    }

    /// Atomically write `data` to `path` on this server using a temp file in
    /// the same directory followed by a rename, ensuring parent directories
    /// exist so readers (such as Traefik) never observe a partial file.
    #[instrument(skip(self, data), fields(path = %path.display(), local = self.is_local()))]
    pub async fn write_file_atomic(&self, path: &Path, data: &[u8]) -> Result<(), InfraError> {
        let parent = path.parent().ok_or_else(|| InfraError::InvalidPath(path.to_path_buf()))?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| InfraError::InvalidPath(path.to_path_buf()))?;

        if self.is_local() {
            tokio::fs::create_dir_all(parent).await.map_err(InfraError::Io)?;
        } else {
            let parent_str = path_str(parent)?;
            let out =
                self.executor().exec(&format!("mkdir -p {}", shell_quote(parent_str))).await?;
            if out.exit_code != 0 {
                return Err(InfraError::OperationFailed(format!(
                    "mkdir -p {parent_str} failed (exit {}): {}",
                    out.exit_code,
                    out.stderr.trim()
                )));
            }
        }

        let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

        // An SFTP write can fail on a server whose sftp subsystem does
        // not create the temp file where the shell can (`No such file`
        // although the parent was just made): fall back to writing the
        // bytes over the exec channel, base64-armoured, then rename as
        // below. The original error is kept when the fallback also fails.
        if let Err(write_err) = self.files().write(&tmp_path, data).await {
            if self.is_local() {
                return Err(write_err);
            }
            use base64::Engine as _;
            let encoded = base64::engine::general_purpose::STANDARD.encode(data);
            let tmp_str = path_str(&tmp_path)?;
            let command = format!(
                "printf %s {} | base64 -d > {}",
                shell_quote(&encoded),
                shell_quote(tmp_str)
            );
            match self.executor().exec(&command).await {
                Ok(out) if out.exit_code == 0 => {}
                _ => return Err(write_err),
            }
        }

        if let Err(rename_err) = self.files().rename(&tmp_path, path).await {
            if self.is_local() {
                let _ = self.files().remove(&tmp_path).await;
                return Err(rename_err);
            }
            // SFTP v3 `SSH_FXP_RENAME` fails when the destination already
            // exists; fall back to POSIX `mv -f` (single `rename(2)` syscall)
            // on the remote host so replacement stays atomic.
            let tmp_str = path_str(&tmp_path)?;
            let dst_str = path_str(path)?;
            let out = self
                .executor()
                .exec(&format!("mv -f {} {}", shell_quote(tmp_str), shell_quote(dst_str)))
                .await?;
            if out.exit_code != 0 {
                let _ = self.files().remove(&tmp_path).await;
                return Err(InfraError::OperationFailed(format!(
                    "mv -f {tmp_str} {dst_str} failed (exit {}): {}",
                    out.exit_code,
                    out.stderr.trim()
                )));
            }
        }

        Ok(())
    }

    /// Atomically write `data` to `path` on this server with POSIX `mode`
    /// applied to the temporary file before it is renamed into place.
    ///
    /// Suitable for files holding private keys (such as Traefik's `acme.json`
    /// and its backup snapshots): the file is created with restrictive
    /// permissions before key material is written and never appears at `path`
    /// with broader permissions.
    #[instrument(skip(self, data), fields(path = %path.display(), mode = format!("{mode:o}"), local = self.is_local()))]
    pub async fn write_file_atomic_mode(
        &self,
        path: &Path,
        data: &[u8],
        mode: u32,
    ) -> Result<(), InfraError> {
        let parent = path.parent().ok_or_else(|| InfraError::InvalidPath(path.to_path_buf()))?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| InfraError::InvalidPath(path.to_path_buf()))?;

        let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

        if self.is_local() {
            use tokio::io::AsyncWriteExt as _;

            tokio::fs::create_dir_all(parent).await.map_err(InfraError::Io)?;
            let write_res = async {
                let mut opts = tokio::fs::OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                {
                    opts.mode(mode);
                }
                let mut file = opts.open(&tmp_path).await.map_err(InfraError::Io)?;
                file.write_all(data).await.map_err(InfraError::Io)?;
                file.sync_all().await.map_err(InfraError::Io)?;
                Ok::<(), InfraError>(())
            }
            .await;
            if let Err(e) = write_res {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(e);
            }
            if let Err(e) = tokio::fs::rename(&tmp_path, path).await {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(InfraError::Io(e));
            }
            return Ok(());
        }

        let parent_str = path_str(parent)?;
        let tmp_str = path_str(&tmp_path)?;
        let dst_str = path_str(path)?;

        // Pre-create the temp file with restrictive permissions before any bytes
        // are uploaded over SFTP.
        let prep = self
            .executor()
            .exec(&format!(
                "umask 077 && mkdir -p {} && : > {} && chmod {:o} {}",
                shell_quote(parent_str),
                shell_quote(tmp_str),
                mode,
                shell_quote(tmp_str),
            ))
            .await?;
        if prep.exit_code != 0 {
            return Err(InfraError::OperationFailed(format!(
                "prepare temp file {tmp_str} failed (exit {}): {}",
                prep.exit_code,
                prep.stderr.trim()
            )));
        }

        if let Err(e) = self.files().write(&tmp_path, data).await {
            let _ = self.files().remove(&tmp_path).await;
            return Err(e);
        }

        let commit = self
            .executor()
            .exec(&format!(
                "chmod {:o} {} && mv -f {} {}",
                mode,
                shell_quote(tmp_str),
                shell_quote(tmp_str),
                shell_quote(dst_str),
            ))
            .await?;
        if commit.exit_code != 0 {
            let _ = self.files().remove(&tmp_path).await;
            return Err(InfraError::OperationFailed(format!(
                "atomic replace {dst_str} failed (exit {}): {}",
                commit.exit_code,
                commit.stderr.trim()
            )));
        }

        Ok(())
    }

    /// Return the byte size of regular file `path` on this server, or `None`
    /// if the file does not exist.
    #[instrument(skip(self), fields(path = %path.display(), local = self.is_local()))]
    pub async fn file_size(&self, path: &Path) -> Result<Option<u64>, InfraError> {
        if self.is_local() {
            return match tokio::fs::metadata(path).await {
                Ok(meta) if meta.is_file() => Ok(Some(meta.len())),
                Ok(_) => Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(InfraError::Io(e)),
            };
        }
        let target = path_str(path)?;
        let out = self
            .executor()
            .exec(&format!(
                "if [ ! -f {} ]; then exit 0; else wc -c < {}; fi",
                shell_quote(target),
                shell_quote(target)
            ))
            .await?;
        if out.exit_code != 0 {
            return Err(InfraError::OperationFailed(format!(
                "stat {target} failed (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        let trimmed = out.stdout.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let size = trimmed.parse::<u64>().map_err(|_| {
            InfraError::OperationFailed(format!("unexpected byte count for {target}"))
        })?;
        Ok(Some(size))
    }

    /// Create `path` and every directory above it on this server, as the
    /// first config of a proxy needs its directories before any file is
    /// written into one (PRX-025).
    #[instrument(skip(self), fields(path = %path.display(), local = self.is_local()))]
    pub async fn create_dir_all(&self, path: &Path) -> Result<(), InfraError> {
        if self.is_local() {
            return tokio::fs::create_dir_all(path).await.map_err(InfraError::Io);
        }
        let target = path_str(path)?;
        let out = self.executor().exec(&format!("mkdir -p {}", shell_quote(target))).await?;
        if out.exit_code != 0 {
            return Err(InfraError::OperationFailed(format!(
                "mkdir -p {target} failed (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(())
    }

    /// Set POSIX permissions on `path` on this server.
    #[instrument(skip(self), fields(path = %path.display(), mode = format!("{mode:o}")))]
    pub async fn set_file_mode(&self, path: &Path, mode: u32) -> Result<(), InfraError> {
        if self.is_local() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                    .await
                    .map_err(InfraError::Io)?;
            }
            return Ok(());
        }
        let target = path_str(path)?;
        let out =
            self.executor().exec(&format!("chmod {:o} {}", mode, shell_quote(target))).await?;
        if out.exit_code != 0 {
            return Err(InfraError::OperationFailed(format!(
                "chmod {:o} {target} failed (exit {}): {}",
                mode,
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(())
    }

    /// Remove `path` if it exists on this server.
    #[instrument(skip(self), fields(path = %path.display()))]
    pub async fn remove_file_if_exists(&self, path: &Path) -> Result<(), InfraError> {
        if self.files().exists(path).await? {
            self.files().remove(path).await?;
        }
        Ok(())
    }

    /// Recursively remove directory `path` if it exists on this server.
    #[instrument(skip(self), fields(path = %path.display()))]
    pub async fn remove_dir_all_if_exists(&self, path: &Path) -> Result<(), InfraError> {
        if self.is_local() {
            if tokio::fs::try_exists(path).await.map_err(InfraError::Io)? {
                tokio::fs::remove_dir_all(path).await.map_err(InfraError::Io)?;
            }
            return Ok(());
        }
        let target = path_str(path)?;
        let out = self.executor().exec(&format!("rm -rf {}", shell_quote(target))).await?;
        if out.exit_code != 0 {
            return Err(InfraError::OperationFailed(format!(
                "rm -rf {target} failed (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(())
    }

    /// Authenticate `docker` against `registry_url` on this server using a private
    /// temporary `--config` directory and `--password-stdin`.
    ///
    /// Pass the returned [`DockerAuthSession`] to [`Self::docker_push`] or
    /// [`Self::docker_pull`], and always clean it up with [`Self::docker_logout`].
    #[instrument(skip(self, password), fields(local = self.is_local()))]
    pub async fn docker_login(
        &self,
        registry_url: &str,
        username: &str,
        password: &str,
    ) -> Result<DockerAuthSession, InfraError> {
        let host = normalize_registry_address(registry_url);
        if host.is_empty() {
            return Err(InfraError::OperationFailed("registry URL is empty".to_owned()));
        }

        if self.is_local() {
            use tokio::io::AsyncWriteExt as _;

            let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let config_dir =
                std::env::temp_dir().join(format!("oxploy-registry-{}-{seq}", std::process::id()));
            if let Err(e) = tokio::fs::remove_dir_all(&config_dir).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(InfraError::Io(e));
            }
            let mut builder = tokio::fs::DirBuilder::new();
            #[cfg(unix)]
            builder.mode(0o700);
            builder.create(&config_dir).await.map_err(InfraError::Io)?;

            let mut cmd = self.docker.cli_command();
            cmd.arg("--config")
                .arg(&config_dir)
                .arg("login")
                .arg("--username")
                .arg(username)
                .arg("--password-stdin")
                .arg(&host)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true);

            let mut child = match cmd.spawn() {
                Ok(child) => child,
                Err(e) => {
                    let _ = tokio::fs::remove_dir_all(&config_dir).await;
                    return Err(InfraError::OperationFailed(format!(
                        "failed to spawn docker login for {host}: {e}"
                    )));
                }
            };

            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(password.as_bytes()).await;
                let _ = stdin.flush().await;
            }

            let output = match child.wait_with_output().await {
                Ok(out) => out,
                Err(e) => {
                    let _ = tokio::fs::remove_dir_all(&config_dir).await;
                    return Err(InfraError::OperationFailed(format!(
                        "docker login to {host} failed: {e}"
                    )));
                }
            };

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let _ = tokio::fs::remove_dir_all(&config_dir).await;
                return Err(InfraError::OperationFailed(format!(
                    "docker login to {host} failed: {}",
                    stderr.trim()
                )));
            }

            return Ok(DockerAuthSession { config_dir, registry_host: host });
        }

        let ssh = self
            .ssh
            .as_ref()
            .ok_or_else(|| InfraError::ssh_msg("remote ServerContext has no SSH client"))?;

        let mktemp =
            self.executor().exec("umask 077 && mktemp -d /tmp/oxploy-registry-XXXXXX").await?;
        if !mktemp.success() {
            return Err(InfraError::OperationFailed(format!(
                "failed to create remote registry config dir (exit {}): {}",
                mktemp.exit_code,
                mktemp.stderr.trim()
            )));
        }
        let remote_dir = mktemp.stdout.trim();
        if remote_dir.is_empty() {
            return Err(InfraError::OperationFailed(
                "mktemp returned an empty path for remote registry config dir".to_owned(),
            ));
        }

        let cmd = format!(
            "docker --config {} login --username {} --password-stdin {}",
            shell_quote(remote_dir),
            shell_quote(username),
            shell_quote(&host),
        );
        let (output, _) = match ssh
            .execute_command_with_stdin_stream(
                &cmd,
                std::io::Cursor::new(password.as_bytes().to_vec()),
            )
            .await
        {
            Ok(res) => res,
            Err(e) => {
                let _ = self.executor().exec(&format!("rm -rf {}", shell_quote(remote_dir))).await;
                return Err(e);
            }
        };

        if output.exit_code != 0 {
            let _ = self.executor().exec(&format!("rm -rf {}", shell_quote(remote_dir))).await;
            return Err(InfraError::OperationFailed(format!(
                "remote docker login to {host} failed (exit {}): {}",
                output.exit_code,
                output.stderr.trim()
            )));
        }

        Ok(DockerAuthSession { config_dir: PathBuf::from(remote_dir), registry_host: host })
    }

    /// Best-effort logout and removal of a temporary [`DockerAuthSession`] on this server.
    #[instrument(skip(self, session), fields(local = self.is_local(), host = %session.registry_host))]
    pub async fn docker_logout(&self, session: DockerAuthSession) {
        if self.is_local() {
            let _ = self
                .docker
                .cli_command()
                .arg("--config")
                .arg(&session.config_dir)
                .arg("logout")
                .arg(&session.registry_host)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .output()
                .await;
            let _ = tokio::fs::remove_dir_all(&session.config_dir).await;
            return;
        }

        if let Some(dir) = session.config_dir.to_str() {
            let cmd = format!(
                "docker --config {} logout {} >/dev/null 2>&1; rm -rf {}",
                shell_quote(dir),
                shell_quote(&session.registry_host),
                shell_quote(dir),
            );
            let _ = self.executor().exec(&cmd).await;
        }
    }

    async fn run_docker_image_transfer(
        &self,
        subcommand: &str,
        image: &str,
        auth: Option<&DockerAuthSession>,
    ) -> Result<ProcessOutput, InfraError> {
        if self.is_local() {
            let mut cmd = self.docker.cli_command();
            if let Some(session) = auth {
                cmd.arg("--config").arg(&session.config_dir);
            }
            cmd.arg(subcommand)
                .arg(image)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .kill_on_drop(true);
            let output = cmd.output().await.map_err(|e| {
                InfraError::OperationFailed(format!("failed to run docker {subcommand}: {e}"))
            })?;
            return Ok(ProcessOutput {
                exit_code: output.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }

        let cmd = if let Some(session) = auth {
            let dir = path_str(&session.config_dir)?;
            format!("docker --config {} {subcommand} {}", shell_quote(dir), shell_quote(image))
        } else {
            format!("docker {subcommand} {}", shell_quote(image))
        };
        self.executor().exec(&cmd).await
    }

    /// Push `image` from this server's Docker daemon to its registry.
    #[instrument(skip(self, auth), fields(image = %image, local = self.is_local()))]
    pub async fn docker_push(
        &self,
        image: &str,
        auth: Option<&DockerAuthSession>,
    ) -> Result<ProcessOutput, InfraError> {
        self.run_docker_image_transfer("push", image, auth).await
    }

    /// Pull `image` onto this server's Docker daemon from its registry.
    #[instrument(skip(self, auth), fields(image = %image, local = self.is_local()))]
    pub async fn docker_pull(
        &self,
        image: &str,
        auth: Option<&DockerAuthSession>,
    ) -> Result<ProcessOutput, InfraError> {
        self.run_docker_image_transfer("pull", image, auth).await
    }

    /// The BuildKit build-cache records of this server, as `docker builder
    /// du --format json` reads them: one JSON object per line of its output,
    /// given back verbatim.
    ///
    /// The command runs on this server through its executor, in a shell of
    /// the panel host where this is the local server and over the SSH
    /// session where it is another, so the records are those of the server
    /// named and never those of the panel host.
    ///
    /// # Errors
    ///
    /// [`InfraError`] where the command cannot run or ends in anything but
    /// success, saying what it wrote to its standard error.
    #[instrument(skip_all, fields(local = self.is_local()))]
    pub async fn list_build_cache(&self) -> Result<Vec<serde_json::Value>, InfraError> {
        let output = self.executor().exec("docker builder du --format json").await?;
        if output.exit_code != 0 {
            return Err(InfraError::OperationFailed(format!(
                "docker builder du failed (exit {}): {}",
                output.exit_code,
                output.stderr.trim()
            )));
        }
        Ok(output.stdout.lines().filter_map(|line| serde_json::from_str(line).ok()).collect())
    }

    /// Close the per-context Docker tunnel and release the SSH session handle.
    ///
    /// Pooled SSH sessions remain open in [`SshPool`] for reuse until idle
    /// expiry or health-check eviction; only non-pooled sessions are
    /// disconnected immediately.
    #[instrument(skip(self))]
    pub async fn close(self) {
        let Self {
            server_id,
            runtime_target: _,
            docker,
            executor,
            files,
            ssh,
            pooled_ssh,
            transport: _,
        } = self;
        drop(docker);
        drop(executor);
        drop(files);
        if pooled_ssh {
            drop(ssh);
            if let Some(id) = server_id {
                SshPool::global().touch(&id).await;
            }
        } else if let Some(ssh) = ssh {
            ssh.disconnect().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxploy_test_support::skip_without_database;

    #[test]
    fn only_empty_local_and_none_are_local() {
        assert!(is_local_server_id(None));
        assert!(is_local_server_id(Some("")));
        assert!(is_local_server_id(Some("local")));
        assert!(!is_local_server_id(Some("a-real-server-id")));
    }

    /// P03.S01 acceptance: a resource pointing at a missing server errors and
    /// never falls back to the local host.
    #[tokio::test]
    async fn resolve_of_a_missing_server_is_an_error_not_local() {
        if skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db().await;
        let resolved = ServerContext::resolve(&db, Some("no-such-server")).await;
        assert!(resolved.is_err(), "a missing server must not resolve to local: {resolved:?}");
    }
}
