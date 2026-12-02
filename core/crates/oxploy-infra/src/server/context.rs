//! Unified server execution context for local and remote servers (D-05).

use std::path::Path;
use std::sync::Arc;

use sea_orm::DatabaseConnection;
use tracing::instrument;

use crate::db::services::core::find_server_by_id;
use crate::db::services::infra::find_ssh_key_by_id;
use crate::docker::DockerClient;
use crate::error::InfraError;
use crate::process::{LocalExecutor, ProcessExecutor, ProcessOutput, RemoteExecutor};
use crate::ssh::SshClient;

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
}

impl FileApi for ServerFiles {
    async fn read(&self, path: &Path) -> Result<Vec<u8>, InfraError> {
        match self {
            Self::Local(api) => api.read(path).await,
            Self::Remote(api) => api.read(path).await,
        }
    }

    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), InfraError> {
        match self {
            Self::Local(api) => api.write(path, data).await,
            Self::Remote(api) => api.write(path, data).await,
        }
    }

    async fn rename(&self, from: &Path, to: &Path) -> Result<(), InfraError> {
        match self {
            Self::Local(api) => api.rename(from, to).await,
            Self::Remote(api) => api.rename(from, to).await,
        }
    }

    async fn remove(&self, path: &Path) -> Result<(), InfraError> {
        match self {
            Self::Local(api) => api.remove(path).await,
            Self::Remote(api) => api.remove(path).await,
        }
    }

    async fn exists(&self, path: &Path) -> Result<bool, InfraError> {
        match self {
            Self::Local(api) => api.exists(path).await,
            Self::Remote(api) => api.exists(path).await,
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
}

impl std::fmt::Debug for ServerExecutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local(_) => f.write_str("ServerExecutor::Local"),
            Self::Remote(client) => {
                f.debug_tuple("ServerExecutor::Remote").field(client.config()).finish()
            }
        }
    }
}

impl ProcessExecutor for ServerExecutor {
    async fn exec(&self, command: &str) -> Result<ProcessOutput, InfraError> {
        match self {
            Self::Local(exec) => exec.exec(command).await,
            Self::Remote(client) => RemoteExecutor::new(client).exec(command).await,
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
        }
    }
}

/// Returns `true` when `server_id` refers to the local Oxploy host.
#[must_use]
pub fn is_local_server_id(server_id: Option<&str>) -> bool {
    matches!(server_id, None | Some("" | "local"))
}

/// Single entry point for reaching Docker, a shell, and files on a server.
#[derive(Clone)]
pub struct ServerContext {
    server_id: Option<String>,
    docker: DockerClient,
    executor: ServerExecutor,
    files: ServerFiles,
    ssh: Option<Arc<SshClient>>,
}

impl std::fmt::Debug for ServerContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerContext")
            .field("server_id", &self.server_id)
            .field("executor", &self.executor)
            .finish_non_exhaustive()
    }
}

impl ServerContext {
    /// Build a local `ServerContext` around an existing `DockerClient`.
    #[must_use]
    pub fn local(docker: DockerClient) -> Self {
        Self {
            server_id: None,
            docker,
            executor: ServerExecutor::Local(LocalExecutor::new()),
            files: ServerFiles::Local(LocalFileApi),
            ssh: None,
        }
    }

    /// Resolve a `ServerContext` for `server_id`.
    ///
    /// Returns a local context when `server_id` is `None`, empty, or `"local"`.
    /// Otherwise loads the server row and its SSH key from `db`, opens SSH, and
    /// tunnels Docker over the SSH session. A missing server or key returns an
    /// error and never falls back to local.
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
        let server = find_server_by_id(db, id)
            .await
            .map_err(|e| InfraError::OperationFailed(format!("failed to load server {id}: {e}")))?
            .ok_or_else(|| InfraError::OperationFailed(format!("server {id} not found")))?;

        let ssh_key_id = server.ssh_key_id.as_deref().ok_or_else(|| {
            InfraError::OperationFailed(format!("server {id} has no SSH key configured"))
        })?;

        let ssh_key = find_ssh_key_by_id(db, ssh_key_id)
            .await
            .map_err(|e| {
                InfraError::OperationFailed(format!("failed to load ssh key {ssh_key_id}: {e}"))
            })?
            .ok_or_else(|| {
                InfraError::OperationFailed(format!("ssh key {ssh_key_id} not found"))
            })?;

        if ssh_key.private_key.is_empty() {
            return Err(InfraError::ssh_msg(format!(
                "ssh key {ssh_key_id} has no private key stored"
            )));
        }

        let data_dir =
            std::env::var("OXPLOY_DATA_DIR").unwrap_or_else(|_| "/etc/oxploy".to_owned());
        let known_hosts_path = SshClient::default_known_hosts_path(&data_dir);
        let port = u16::try_from(server.port).unwrap_or(22);

        let ssh = Arc::new(
            SshClient::connect_with_key_memory(
                &server.ip_address,
                port,
                &server.username,
                &ssh_key.private_key,
                None,
                &known_hosts_path,
            )
            .await?,
        );

        let docker =
            DockerClient::connect_via_shared_ssh_socket(Arc::clone(&ssh), REMOTE_DOCKER_SOCKET)
                .await?;

        Ok(Self {
            server_id: Some(id.to_owned()),
            docker,
            executor: ServerExecutor::Remote(Arc::clone(&ssh)),
            files: ServerFiles::Remote(RemoteFileApi::new(Arc::clone(&ssh))),
            ssh: Some(ssh),
        })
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

    /// Close the Docker tunnel and disconnect the underlying SSH session, if any.
    #[instrument(skip(self))]
    pub async fn close(self) {
        let Self { docker, executor, files, ssh, .. } = self;
        drop(docker);
        drop(executor);
        drop(files);
        if let Some(ssh) = ssh {
            ssh.disconnect().await;
        }
    }
}
