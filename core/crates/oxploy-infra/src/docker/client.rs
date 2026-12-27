//! Docker client wrapper using bollard 0.20.

#![allow(clippy::cast_possible_wrap, clippy::map_unwrap_or, clippy::needless_pass_by_value)]

use std::collections::HashMap;
use std::future::Future;
use std::path::Path;

use bollard::container::LogOutput;
use bollard::exec::{CreateExecOptions, StartExecOptions, StartExecResults};
use bollard::models::{
    ContainerCreateBody, NetworkCreateRequest, ServiceSpec, VolumeCreateRequest,
};
use bollard::query_parameters::{
    BuildImageOptionsBuilder, CreateContainerOptionsBuilder, CreateImageOptionsBuilder,
    ListContainersOptionsBuilder, ListServicesOptions, LogsOptionsBuilder,
    RemoveContainerOptionsBuilder, StatsOptions, StopContainerOptionsBuilder,
    UpdateServiceOptionsBuilder,
};
use bollard::service::{ServiceSpecMode, ServiceSpecModeReplicated};
use bollard::{ClientVersion, Docker, body_full};
use futures_core::Stream;
use tracing::instrument;

use crate::error::InfraError;
use crate::ssh::SshClient;

/// How long the daemon gets to say how an exec ended once its output ended.
const EXEC_EXIT_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// How often the daemon is asked whether an exec has ended.
const EXEC_EXIT_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// The environment variable that marks a command [`DockerClient::start_exec_tagged`]
/// started in a container, by which it is ended later.
const EXEC_MARK: &str = "OXPLOY_EXEC_ID";

use crate::ssh::client::STOP_GRACE;

/// Maximum time spent draining a non-following log tail stream.
const LOG_TAIL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a helper container of the volume file browser gets to end.
const VOLUME_HELPER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// How long a one-off container run gets to end before it is removed and the caller is told it
/// did not end: a config check or a probe that never ends must fail its deploy, not hang it.
const CONTAINER_RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// How much of a helper container's standard error is kept.
const VOLUME_HELPER_STDERR_LIMIT: usize = 65_536;

/// How much of a one-off container's standard output is kept, whole message by whole
/// message: a file read from an image (Cassandra's 125 KiB `cassandra.yaml`) and a
/// Trivy JSON report must arrive entire, or the settings/report past the cut vanish.
const EXEC_CAPTURE_LIMIT: usize = 8 << 20;

fn window_options(
    tail: Option<u64>,
    since: Option<i64>,
    until: Option<i64>,
) -> bollard::query_parameters::LogsOptions {
    let tail = tail.map_or_else(|| "all".to_owned(), |tail| tail.to_string());
    let mut builder =
        LogsOptionsBuilder::default().stdout(true).stderr(true).timestamps(true).tail(&tail);
    if let Some(since) = since.and_then(|at| i32::try_from(at).ok()) {
        builder = builder.since(since);
    }
    if let Some(until) = until.and_then(|at| i32::try_from(at).ok()) {
        builder = builder.until(until);
    }
    builder.build()
}

async fn collect_log_tail<S>(stream: S, max_bytes: usize) -> Result<String, InfraError>
where
    S: Stream<Item = Result<LogOutput, bollard::errors::Error>>,
{
    use futures_util::StreamExt;

    let fut = async {
        tokio::pin!(stream);
        let mut out = String::new();
        while let Some(item) = stream.next().await {
            let chunk = item.map_err(InfraError::Docker)?;
            let text = chunk.to_string();
            if out.len().saturating_add(text.len()) > max_bytes {
                let remaining = max_bytes.saturating_sub(out.len());
                let cutoff = text.floor_char_boundary(remaining);
                out.push_str(&text[..cutoff]);
                break;
            }
            out.push_str(&text);
        }
        Ok(out)
    };

    tokio::time::timeout(LOG_TAIL_TIMEOUT, fut).await.unwrap_or_else(|_| {
        Err(InfraError::OperationFailed("timed out collecting container logs".into()))
    })
}

/// CPU and memory limits/reservations applied to a standalone Docker container's
/// `HostConfig`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerResourceLimits {
    /// CPU quota in units of `10^-9` CPUs (`HostConfig.NanoCpus`).
    pub nano_cpus: Option<i64>,
    /// Hard memory limit in bytes (`HostConfig.Memory`).
    pub memory_bytes: Option<i64>,
    /// Soft memory reservation in bytes (`HostConfig.MemoryReservation`).
    pub memory_reservation_bytes: Option<i64>,
}

/// Configuration for creating and starting a standalone Docker container.
#[derive(Debug, Clone)]
pub struct ContainerRunConfig<'a> {
    /// Container name.
    pub name: &'a str,
    /// Image reference.
    pub image: &'a str,
    /// Environment variables.
    pub env: HashMap<String, String>,
    /// Container labels.
    pub labels: HashMap<String, String>,
    /// Volume/bind mount strings (`src:dest[:opts]`).
    pub binds: Vec<String>,
    /// Published ports `(host_port, container_port, protocol)`.
    pub port_bindings: Vec<(u16, u16, &'a str)>,
    /// Optional Docker network mode.
    pub network: Option<&'a str>,
    /// Optional restart policy (`always`, `unless-stopped`, `on-failure`, `no`).
    pub restart_policy: Option<&'a str>,
    /// Optional container entrypoint override.
    pub entrypoint: Vec<String>,
    /// Optional container command override.
    pub cmd: Vec<String>,
    /// Optional CPU and memory limits/reservations.
    pub resources: ContainerResourceLimits,
    /// Optional Docker health check, run inside the container.
    pub health_check: Option<bollard::models::HealthConfig>,
}

/// The limits on what a container's processes may do, on top of Docker's defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerHardening {
    /// Whether no process may gain privileges it did not start with.
    pub no_new_privileges: bool,
    /// The most processes and threads the container may hold.
    pub pids_limit: Option<i64>,
    /// The capabilities the container keeps; all others are dropped. `None`
    /// keeps Docker's default set.
    pub only_capabilities: Option<Vec<String>>,
}

/// Releases a local SSH tunnel listener and signals active forwarding tasks
/// to stop when the last clone of its [`DockerClient`] is dropped.
struct TunnelGuard {
    shutdown: tokio::sync::watch::Sender<bool>,
    accept_task: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for TunnelGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunnelGuard").finish_non_exhaustive()
    }
}

impl Drop for TunnelGuard {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        self.accept_task.abort();
    }
}

fn spawn_channel_forwarder(
    mut local_stream: tokio::net::TcpStream,
    mut channel: russh::Channel<russh::client::Msg>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    tokio::spawn(async move {
        let mut buf_local = vec![0u8; 8192];

        if !*shutdown.borrow() {
            loop {
                tokio::select! {
                    // Cancellation safety: watch::Receiver::changed is cancel-safe.
                    _ = shutdown.changed() => break,
                    // Cancellation safety: local_stream.read is cancel-safe;
                    // breaking tears down both ends immediately.
                    result = local_stream.read(&mut buf_local) => {
                        match result {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if channel.data(&buf_local[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    // Cancellation safety: russh Channel::wait is cancel-safe.
                    msg = channel.wait() => {
                        match msg {
                            Some(russh::ChannelMsg::Data { data }) => {
                                if local_stream.write_all(&data).await.is_err() {
                                    break;
                                }
                            }
                            Some(russh::ChannelMsg::Eof) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        }

        let _ = channel.eof().await;
        let _ = channel.close().await;
        let _ = local_stream.shutdown().await;
    });
}

/// Wrapper around the bollard Docker client.
#[derive(Debug, Clone)]
pub struct DockerClient {
    docker: Docker,
    /// `DOCKER_HOST` value that makes a `docker` CLI invocation target the
    /// same daemon as this client (`None` = CLI default). Set for SSH-
    /// tunneled clients so CLI-based builders (dockerfile/nixpacks) run on
    /// the build server's daemon (apps-builds round 8, judge finding 3).
    cli_docker_host: Option<String>,
    /// Owned SSH tunnel lifecycle guard (`None` for direct/local daemons).
    tunnel: Option<std::sync::Arc<TunnelGuard>>,
}

/// Whether a Docker container name (with its leading slash) is the one a
/// caller asked for. Both sides may carry the `oxploy-` prefix, and a Swarm
/// task is `{service}.{slot}.{id}`.
fn normalize_container_name(value: &str) -> &str {
    let bare = value.trim_start_matches('/');
    bare.strip_prefix("oxploy-").unwrap_or(bare)
}

fn container_name_matches(candidate: &str, name: &str) -> bool {
    let candidate = normalize_container_name(candidate);
    let name = normalize_container_name(name);
    candidate == name || candidate.starts_with(&format!("{name}."))
}

/// Options for the shared throwaway-container runner.
struct RunToExitOptions<'a> {
    network: Option<&'a str>,
    env: HashMap<String, String>,
    auto_remove: bool,
}

impl DockerClient {
    /// Connect to Docker via a Unix socket at the given path.
    #[instrument(skip_all)]
    pub fn connect(socket_path: &str) -> Result<Self, InfraError> {
        let version = ClientVersion { major_version: 1, minor_version: 45 };
        let docker =
            Docker::connect_with_socket(socket_path, 120, &version).map_err(InfraError::Docker)?;
        Ok(Self { docker, cli_docker_host: Some(format!("unix://{socket_path}")), tunnel: None })
    }

    /// Connect using platform defaults (tries socket, then TCP).
    #[instrument]
    pub fn connect_defaults() -> Result<Self, InfraError> {
        let docker = Docker::connect_with_defaults().map_err(InfraError::Docker)?;
        Ok(Self { docker, cli_docker_host: None, tunnel: None })
    }

    /// A client for tests on machines without a Docker daemon (P01.S01).
    ///
    /// `connect_defaults` fails outright when `/var/run/docker.sock` is
    /// absent, which used to panic in `AppState::new_test` and fail 54 tests
    /// on daemon-less machines. This client points at the discard port on
    /// loopback, where nothing listens, so any actual Docker request fails
    /// with a connection error instead of the test binary panicking at
    /// setup. Tests that exercise real Docker still need a daemon (CI
    /// provides one).
    ///
    /// The `Result` only mirrors bollard's constructor signature: bollard
    /// 0.20's `connect_with_http` has no `Err` path, so callers can treat
    /// failure as unreachable.
    #[instrument]
    pub fn connect_without_daemon() -> Result<Self, InfraError> {
        let version = ClientVersion { major_version: 1, minor_version: 45 };
        let docker =
            Docker::connect_with_http("127.0.0.1:9", 120, &version).map_err(InfraError::Docker)?;
        Ok(Self { docker, cli_docker_host: Some("tcp://127.0.0.1:9".to_owned()), tunnel: None })
    }

    /// Connect to a daemon over plain HTTP at `addr` (`host:port`).
    ///
    /// For a daemon that `DOCKER_HOST` names with `tcp://`, and for a test
    /// that stands in for one on a local port.
    #[instrument]
    pub fn connect_http(addr: &str) -> Result<Self, InfraError> {
        let version = ClientVersion { major_version: 1, minor_version: 45 };
        let docker = Docker::connect_with_http(addr, 120, &version).map_err(InfraError::Docker)?;
        Ok(Self { docker, cli_docker_host: Some(format!("tcp://{addr}")), tunnel: None })
    }

    /// Build a `docker` CLI command that targets this client's daemon.
    ///
    /// CLI-based builders must use this (not a bare `Command::new("docker")`)
    /// so builds execute on the daemon this client is connected to —
    /// including SSH-tunneled build servers.
    #[must_use]
    pub fn cli_command(&self) -> tokio::process::Command {
        let mut command = tokio::process::Command::new("docker");
        if let Some(host) = &self.cli_docker_host {
            command.env("DOCKER_HOST", host);
        }
        command
    }

    /// The `DOCKER_HOST` value targeting this client's daemon, if non-default.
    ///
    /// External build tools invoked as CLI binaries (e.g. `nixpacks`) need
    /// this exported so their `docker` usage hits the same daemon.
    #[must_use]
    pub fn cli_docker_host(&self) -> Option<&str> {
        self.cli_docker_host.as_deref()
    }

    /// Returns `true` when this client forwards traffic through an owned SSH tunnel.
    #[must_use]
    pub fn has_ssh_tunnel(&self) -> bool {
        self.tunnel.is_some()
    }

    /// Connect to a remote Docker daemon through an SSH tunnel.
    ///
    /// Establishes an SSH connection, then creates a local TCP listener
    /// that forwards all traffic through the SSH direct-tcpip channel
    /// to the remote Docker daemon. Bollard connects to the local
    /// forwarded port.
    ///
    /// The SSH connection and forwarding task live for the lifetime of
    /// the returned `DockerClient`.
    #[instrument(skip(ssh_client))]
    pub async fn connect_via_ssh(
        ssh_client: SshClient,
        remote_docker_host: &str,
        remote_docker_port: u16,
    ) -> Result<Self, InfraError> {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| InfraError::ssh_msg(format!("failed to bind local tunnel port: {e}")))?;
        let local_port = listener
            .local_addr()
            .map_err(|e| InfraError::ssh_msg(format!("failed to get local port: {e}")))?
            .port();

        let remote_host = remote_docker_host.to_owned();
        let remote_port = u32::from(remote_docker_port);
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);

        let accept_task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    // Cancellation safety: watch::Receiver::changed is cancel-safe;
                    // dropping listener.accept() stops waiting for new connections.
                    _ = shutdown_rx.changed() => {
                        tracing::debug!("SSH tunnel shutting down");
                        break;
                    }
                    res = listener.accept() => res,
                };
                let Ok((local_stream, _addr)) = accepted else {
                    tracing::debug!("SSH tunnel listener closed");
                    break;
                };

                match ssh_client
                    .handle()
                    .channel_open_direct_tcpip(&remote_host, remote_port, "127.0.0.1", 0)
                    .await
                {
                    Ok(channel) => {
                        spawn_channel_forwarder(local_stream, channel, shutdown_rx.clone());
                    }
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            "failed to open SSH direct-tcpip channel for Docker tunnel"
                        );
                    }
                }
            }
        });

        let tunnel = Some(std::sync::Arc::new(TunnelGuard { shutdown: shutdown_tx, accept_task }));

        let version = ClientVersion { major_version: 1, minor_version: 45 };
        let addr = format!("127.0.0.1:{local_port}");
        let docker =
            Docker::connect_with_http(addr.as_str(), 120, &version).map_err(InfraError::Docker)?;

        Ok(Self { docker, cli_docker_host: Some(format!("tcp://{addr}")), tunnel })
    }

    /// Connect to a remote Docker daemon Unix socket through a shared SSH session.
    ///
    /// Binds a local ephemeral TCP port and forwards connections over SSH
    /// `direct-streamlocal` to `socket_path` (typically `/var/run/docker.sock`).
    #[instrument(skip(ssh_client))]
    pub async fn connect_via_shared_ssh_socket(
        ssh_client: std::sync::Arc<SshClient>,
        socket_path: &str,
    ) -> Result<Self, InfraError> {
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| InfraError::ssh_msg(format!("failed to bind local tunnel port: {e}")))?;
        let local_port = listener
            .local_addr()
            .map_err(|e| InfraError::ssh_msg(format!("failed to get local port: {e}")))?
            .port();

        let remote_socket = socket_path.to_owned();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);

        let accept_task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    // Cancellation safety: watch::Receiver::changed is cancel-safe;
                    // dropping listener.accept() stops waiting for new connections.
                    _ = shutdown_rx.changed() => {
                        tracing::debug!("SSH socket tunnel shutting down");
                        break;
                    }
                    res = listener.accept() => res,
                };
                let Ok((local_stream, _addr)) = accepted else {
                    tracing::debug!("SSH socket tunnel listener closed");
                    break;
                };

                match ssh_client.handle().channel_open_direct_streamlocal(&remote_socket).await {
                    Ok(channel) => {
                        spawn_channel_forwarder(local_stream, channel, shutdown_rx.clone());
                    }
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            socket = %remote_socket,
                            "failed to open SSH direct-streamlocal channel for Docker tunnel"
                        );
                    }
                }
            }
        });

        let tunnel = Some(std::sync::Arc::new(TunnelGuard { shutdown: shutdown_tx, accept_task }));

        let version = ClientVersion { major_version: 1, minor_version: 45 };
        let addr = format!("127.0.0.1:{local_port}");
        let docker =
            Docker::connect_with_http(addr.as_str(), 120, &version).map_err(InfraError::Docker)?;

        Ok(Self { docker, cli_docker_host: Some(format!("tcp://{addr}")), tunnel })
    }

    /// Connect to the Docker daemon of a server over its outbound agent
    /// connection (P21.S01): a loopback listener forwards bytes into Docker
    /// sessions on the agent, which pumps them to its local daemon socket.
    /// A server with no connected agent fails here, loudly, before any
    /// request is made.
    #[instrument(skip_all, fields(server_id))]
    pub async fn connect_via_agent(server_id: &str) -> Result<Self, InfraError> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        use crate::server::agent_transport::{AgentHub, DockerEvent};

        let hub = AgentHub::shared();
        if !hub.is_connected(server_id) {
            return Err(InfraError::OperationFailed(format!(
                "server {server_id} is on the agent transport but its agent is not connected"
            )));
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| {
            InfraError::OperationFailed(format!("failed to bind local tunnel port: {e}"))
        })?;
        let local_port = listener
            .local_addr()
            .map_err(|e| InfraError::OperationFailed(format!("failed to get local port: {e}")))?
            .port();
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
        let server_for_accept = server_id.to_owned();
        let accept_task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    // Cancellation safety: watch::Receiver::changed is cancel-safe;
                    // dropping listener.accept() stops waiting for new connections.
                    _ = shutdown_rx.changed() => break,
                    res = listener.accept() => res,
                };
                let Ok((mut local_stream, _addr)) = accepted else {
                    break;
                };
                let hub = AgentHub::shared();
                let (session, mut events) = match hub.open_docker_session(&server_for_accept) {
                    Ok(opened) => opened,
                    Err(e) => {
                        tracing::warn!(server_id = %server_for_accept, error = %e, "could not open a Docker session on the agent");
                        continue;
                    }
                };
                let mut shutdown = shutdown_rx.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16 * 1024];
                    loop {
                        tokio::select! {
                            // Cancellation safety: watch::Receiver::changed is cancel-safe.
                            _ = shutdown.changed() => break,
                            read = local_stream.read(&mut buf) => {
                                match read {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => {
                                        if hub.send_docker_data(&session, &buf[..n]).is_err() {
                                            break;
                                        }
                                    }
                                }
                            }
                            // Cancellation safety: mpsc::Receiver::recv is cancel-safe.
                            event = events.recv() => {
                                match event {
                                    Some(DockerEvent::Data(bytes)) => {
                                        if local_stream.write_all(&bytes).await.is_err() {
                                            break;
                                        }
                                    }
                                    Some(DockerEvent::Closed) | None => break,
                                }
                            }
                        }
                    }
                    hub.close_docker_session(&session);
                    let _ = local_stream.shutdown().await;
                });
            }
        });
        let tunnel = Some(std::sync::Arc::new(TunnelGuard { shutdown: shutdown_tx, accept_task }));
        let version = ClientVersion { major_version: 1, minor_version: 45 };
        let addr = format!("127.0.0.1:{local_port}");
        let docker =
            Docker::connect_with_http(addr.as_str(), 120, &version).map_err(InfraError::Docker)?;
        Ok(Self { docker, cli_docker_host: Some(format!("tcp://{addr}")), tunnel })
    }

    /// Ping the Docker daemon.
    #[instrument(skip(self))]
    pub async fn ping(&self) -> Result<String, InfraError> {
        let result = self.docker.ping().await.map_err(InfraError::Docker)?;
        Ok(result)
    }

    /// Borrow the underlying bollard client.
    ///
    /// For monitoring code (`oxploy_monitoring::metrics`) which operates on
    /// the raw bollard API surface (servers-monitoring task 4).
    #[must_use]
    pub fn bollard(&self) -> &Docker {
        &self.docker
    }

    /// List all containers (including stopped).
    #[instrument(skip(self))]
    pub async fn list_containers(
        &self,
    ) -> Result<Vec<bollard::models::ContainerSummary>, InfraError> {
        let options = ListContainersOptionsBuilder::default().all(true).build();
        let containers =
            self.docker.list_containers(Some(options)).await.map_err(InfraError::Docker)?;
        Ok(containers)
    }

    /// Inspect a container by ID or name.
    #[instrument(skip(self))]
    pub async fn inspect_container(
        &self,
        id: &str,
    ) -> Result<bollard::models::ContainerInspectResponse, InfraError> {
        self.docker.inspect_container(id, None).await.map_err(InfraError::Docker)
    }

    /// Get container logs as a stream of log lines.
    ///
    /// `since` is an optional UNIX timestamp; only log lines after this time are returned.
    #[instrument(skip(self))]
    pub fn container_logs(
        &self,
        id: &str,
        tail: u64,
        since: Option<i64>,
    ) -> impl Stream<Item = Result<LogOutput, bollard::errors::Error>> {
        let mut builder = LogsOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .tail(&tail.to_string())
            .follow(true);
        if let Some(ts) = since
            && let Ok(ts_i32) = ts.try_into()
        {
            builder = builder.since(ts_i32);
        }
        self.docker.logs(id, Some(builder.build()))
    }

    /// Read a container's log lines, each with its timestamp in front.
    /// `since` and `until` are UNIX timestamps and `tail` of `None` is every line.
    #[instrument(skip(self))]
    pub fn container_logs_window(
        &self,
        id: &str,
        tail: Option<u64>,
        since: Option<i64>,
        until: Option<i64>,
    ) -> impl Stream<Item = Result<LogOutput, bollard::errors::Error>> {
        self.docker.logs(id, Some(window_options(tail, since, until)))
    }

    /// Read a Swarm service's log lines, each with its timestamp in front.
    #[instrument(skip(self))]
    pub fn service_logs_window(
        &self,
        service_id: &str,
        tail: Option<u64>,
        since: Option<i64>,
    ) -> impl Stream<Item = Result<LogOutput, bollard::errors::Error>> {
        self.docker.service_logs(service_id, Some(window_options(tail, since, None)))
    }

    /// Fetch container logs WITHOUT follow semantics: the stream terminates
    /// after the last available log line, so a `.collect()` over it always
    /// resolves (fixarea-H: the follow variant never ends on quiet
    /// containers and hung `GET /{service}/{id}/logs` handlers).
    #[instrument(skip(self))]
    pub fn container_logs_once(
        &self,
        id: &str,
        tail: u64,
        since: Option<i64>,
    ) -> impl Stream<Item = Result<LogOutput, bollard::errors::Error>> {
        let mut builder = LogsOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .tail(&tail.to_string())
            .follow(false);
        if let Some(ts) = since
            && let Ok(ts_i32) = ts.try_into()
        {
            builder = builder.since(ts_i32);
        }
        self.docker.logs(id, Some(builder.build()))
    }

    /// Collect up to `tail` recent log lines (bounded at 16 KiB and 5 s) from a
    /// container's stdout and stderr.
    #[instrument(skip(self))]
    pub async fn container_log_tail(&self, id: &str, tail: u64) -> Result<String, InfraError> {
        let stream = self.container_logs_once(id, tail, None);
        collect_log_tail(stream, 16 * 1024).await
    }

    /// Collect up to `tail` recent log lines (bounded at 16 KiB and 5 s) from a
    /// Swarm service's stdout and stderr.
    #[instrument(skip(self))]
    pub async fn service_log_tail(
        &self,
        service_id: &str,
        tail: u64,
    ) -> Result<String, InfraError> {
        let options = LogsOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .tail(&tail.to_string())
            .follow(false)
            .build();
        let stream = self.docker.service_logs(service_id, Some(options));
        collect_log_tail(stream, 16 * 1024).await
    }

    /// Get a Swarm service's logs as a stream of log lines, followed as they
    /// come and gathered by the manager from every node the service runs on.
    ///
    /// `since` is an optional UNIX timestamp; only log lines after this time are returned.
    #[instrument(skip(self))]
    pub fn service_logs(
        &self,
        service_id: &str,
        tail: u64,
        since: Option<i64>,
    ) -> impl Stream<Item = Result<LogOutput, bollard::errors::Error>> {
        let mut builder = LogsOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .tail(&tail.to_string())
            .follow(true);
        if let Some(ts) = since
            && let Ok(ts_i32) = ts.try_into()
        {
            builder = builder.since(ts_i32);
        }
        self.docker.service_logs(service_id, Some(builder.build()))
    }

    /// Create and start a container.
    #[instrument(skip(self, env, labels))]
    pub async fn create_and_start(
        &self,
        name: &str,
        image: &str,
        env: HashMap<String, String>,
        labels: HashMap<String, String>,
    ) -> Result<String, InfraError> {
        self.create_and_start_full(name, image, env, labels, vec![], vec![], None, None, vec![])
            .await
    }

    /// Create and start a container with full configuration.
    #[allow(clippy::too_many_arguments)]
    #[instrument(skip(self, env, labels, binds, port_bindings, cmd))]
    pub async fn create_and_start_full(
        &self,
        name: &str,
        image: &str,
        env: HashMap<String, String>,
        labels: HashMap<String, String>,
        binds: Vec<String>,
        port_bindings: Vec<(u16, u16, &str)>,
        network: Option<&str>,
        restart_policy: Option<&str>,
        cmd: Vec<String>,
    ) -> Result<String, InfraError> {
        self.create_and_start_configured(ContainerRunConfig {
            name,
            image,
            env,
            labels,
            binds,
            port_bindings,
            network,
            restart_policy,
            entrypoint: Vec::new(),
            cmd,
            resources: ContainerResourceLimits::default(),
            health_check: None,
        })
        .await
    }

    /// Create and start a container from a [`ContainerRunConfig`], applying
    /// CPU and memory limits/reservations on `HostConfig`.
    #[instrument(skip(self, cfg), fields(name = %cfg.name, image = %cfg.image))]
    pub async fn create_and_start_configured(
        &self,
        cfg: ContainerRunConfig<'_>,
    ) -> Result<String, InfraError> {
        self.create_and_start_hardened(cfg, ContainerHardening::default()).await
    }

    /// [`create_and_start_configured`](Self::create_and_start_configured), with
    /// the container's processes limited by `hardening`.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] when the daemon refuses the container.
    #[instrument(skip(self, cfg, hardening))]
    pub async fn create_and_start_hardened(
        &self,
        cfg: ContainerRunConfig<'_>,
        hardening: ContainerHardening,
    ) -> Result<String, InfraError> {
        let env_vec: Vec<String> = cfg.env.into_iter().map(|(k, v)| format!("{k}={v}")).collect();

        let port_bindings_map = if cfg.port_bindings.is_empty() {
            None
        } else {
            let mut map = HashMap::new();
            for (host_port, container_port, proto) in &cfg.port_bindings {
                let key = format!("{container_port}/{proto}");
                map.insert(
                    key,
                    Some(vec![bollard::service::PortBinding {
                        host_ip: Some("0.0.0.0".to_owned()),
                        host_port: Some(host_port.to_string()),
                    }]),
                );
            }
            Some(map)
        };

        let exposed_ports_vec = if cfg.port_bindings.is_empty() {
            None
        } else {
            let mut v = Vec::new();
            for (_host_port, container_port, proto) in &cfg.port_bindings {
                v.push(format!("{container_port}/{proto}"));
            }
            Some(v)
        };

        let restart = cfg.restart_policy.and_then(|p| match p {
            "always" => Some(bollard::service::RestartPolicyNameEnum::ALWAYS),
            "unless-stopped" => Some(bollard::service::RestartPolicyNameEnum::UNLESS_STOPPED),
            "on-failure" => Some(bollard::service::RestartPolicyNameEnum::ON_FAILURE),
            "no" => Some(bollard::service::RestartPolicyNameEnum::NO),
            _ => None,
        });

        let host_config = bollard::service::HostConfig {
            binds: if cfg.binds.is_empty() { None } else { Some(cfg.binds) },
            port_bindings: port_bindings_map,
            network_mode: cfg.network.map(str::to_owned),
            restart_policy: restart.map(|name| bollard::service::RestartPolicy {
                name: Some(name),
                maximum_retry_count: Some(0),
            }),
            nano_cpus: cfg.resources.nano_cpus,
            memory: cfg.resources.memory_bytes,
            memory_reservation: cfg.resources.memory_reservation_bytes,
            security_opt: hardening
                .no_new_privileges
                .then(|| vec!["no-new-privileges:true".to_owned()]),
            pids_limit: hardening.pids_limit,
            cap_drop: hardening.only_capabilities.as_ref().map(|_| vec!["ALL".to_owned()]),
            cap_add: hardening.only_capabilities,
            ..Default::default()
        };

        let body = ContainerCreateBody {
            image: Some(cfg.image.to_owned()),
            env: Some(env_vec),
            labels: Some(cfg.labels),
            exposed_ports: exposed_ports_vec,
            host_config: Some(host_config),
            entrypoint: if cfg.entrypoint.is_empty() { None } else { Some(cfg.entrypoint) },
            cmd: if cfg.cmd.is_empty() { None } else { Some(cfg.cmd) },
            healthcheck: cfg.health_check,
            ..Default::default()
        };

        let options = CreateContainerOptionsBuilder::default().name(cfg.name).build();

        let result =
            self.docker.create_container(Some(options), body).await.map_err(InfraError::Docker)?;

        self.docker.start_container(&result.id, None).await.map_err(InfraError::Docker)?;

        Ok(result.id)
    }

    /// Create and start a container from a fully constructed [`ContainerCreateBody`].
    #[instrument(skip(self, body))]
    pub async fn create_and_start_container_body(
        &self,
        name: &str,
        body: ContainerCreateBody,
    ) -> Result<String, InfraError> {
        let options = CreateContainerOptionsBuilder::default().name(name).build();
        let result =
            self.docker.create_container(Some(options), body).await.map_err(InfraError::Docker)?;
        if let Err(err) = self.docker.start_container(&result.id, None).await {
            let _ = self.remove_container(&result.id, true).await;
            return Err(InfraError::Docker(err));
        }
        Ok(result.id)
    }

    /// Attach a container to a Docker network with optional DNS aliases.
    #[instrument(skip(self))]
    pub async fn connect_container_to_network(
        &self,
        network: &str,
        container_id: &str,
        aliases: Vec<String>,
    ) -> Result<(), InfraError> {
        let endpoint_config = if aliases.is_empty() {
            None
        } else {
            Some(bollard::models::EndpointSettings { aliases: Some(aliases), ..Default::default() })
        };
        let req = bollard::models::NetworkConnectRequest {
            container: container_id.to_owned(),
            endpoint_config,
        };
        self.docker.connect_network(network, req).await.map_err(InfraError::Docker)
    }

    /// Attach a container to a Docker network with optional DNS aliases and
    /// static addresses (DCK-011).
    #[instrument(skip(self))]
    pub async fn connect_container_to_network_with_address(
        &self,
        network: &str,
        container_id: &str,
        aliases: Vec<String>,
        ipv4_address: Option<String>,
        ipv6_address: Option<String>,
    ) -> Result<(), InfraError> {
        let ipam_config = (ipv4_address.is_some() || ipv6_address.is_some()).then(|| {
            bollard::models::EndpointIpamConfig { ipv4_address, ipv6_address, ..Default::default() }
        });
        let endpoint_config = (!aliases.is_empty() || ipam_config.is_some()).then(|| {
            bollard::models::EndpointSettings {
                aliases: (!aliases.is_empty()).then_some(aliases),
                ipam_config,
                ..Default::default()
            }
        });
        let req = bollard::models::NetworkConnectRequest {
            container: container_id.to_owned(),
            endpoint_config,
        };
        self.docker.connect_network(network, req).await.map_err(InfraError::Docker)
    }

    /// Detach a container from a Docker network (DCK-011).
    #[instrument(skip(self))]
    pub async fn disconnect_container_from_network(
        &self,
        network: &str,
        container_id: &str,
        force: bool,
    ) -> Result<(), InfraError> {
        let req = bollard::models::NetworkDisconnectRequest {
            container: container_id.to_owned(),
            force: Some(force),
        };
        self.docker.disconnect_network(network, req).await.map_err(InfraError::Docker)
    }

    /// Stop a container.
    #[instrument(skip(self))]
    pub async fn stop_container(&self, id: &str, timeout: Option<i64>) -> Result<(), InfraError> {
        let mut builder = StopContainerOptionsBuilder::default();
        if let Some(t) = timeout {
            let t_i32: i32 = t.try_into().map_err(|_| {
                InfraError::OperationFailed("Timeout value too large for i32".to_owned())
            })?;
            builder = builder.t(t_i32);
        }
        let options = builder.build();
        self.docker.stop_container(id, Some(options)).await.map_err(InfraError::Docker)
    }

    /// Freeze a running container's processes until it is unpaused (RUN-036).
    #[instrument(skip(self))]
    pub async fn pause_container(&self, id: &str) -> Result<(), InfraError> {
        self.docker.pause_container(id).await.map_err(InfraError::Docker)
    }

    /// Let a paused container's processes go on where they stopped (RUN-036).
    #[instrument(skip(self))]
    pub async fn unpause_container(&self, id: &str) -> Result<(), InfraError> {
        self.docker.unpause_container(id).await.map_err(InfraError::Docker)
    }

    /// Of the containers `ids`, those Docker says are `running` and those it
    /// says are `paused`: the ones a pause can still take, and the ones an
    /// unpause can let go (RUN-036). A container that is gone by the time it
    /// is looked at is in neither.
    #[instrument(skip_all)]
    pub async fn running_and_paused(
        &self,
        ids: &[String],
    ) -> Result<(Vec<String>, Vec<String>), InfraError> {
        let mut running = Vec::new();
        let mut paused = Vec::new();
        for id in ids {
            let info = match self.inspect_container(id).await {
                Ok(info) => info,
                Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
                    status_code: 404,
                    ..
                })) => continue,
                Err(e) => return Err(e),
            };
            match info.state.and_then(|state| state.status) {
                Some(bollard::models::ContainerStateStatusEnum::RUNNING) => {
                    running.push(id.clone());
                }
                Some(bollard::models::ContainerStateStatusEnum::PAUSED) => {
                    paused.push(id.clone());
                }
                _ => {}
            }
        }
        Ok((running, paused))
    }

    /// The containers that carry the label `key=value`, stopped ones included.
    #[instrument(skip(self))]
    pub async fn list_containers_by_label(
        &self,
        label: &str,
    ) -> Result<Vec<bollard::models::ContainerSummary>, InfraError> {
        let mut filters = HashMap::new();
        filters.insert("label".to_owned(), vec![label.to_owned()]);
        let options = ListContainersOptionsBuilder::default().all(true).filters(&filters).build();
        self.docker.list_containers(Some(options)).await.map_err(InfraError::Docker)
    }

    /// Restart a container.
    #[instrument(skip(self))]
    #[allow(clippy::cast_possible_truncation)]
    pub async fn restart_container(
        &self,
        id: &str,
        timeout: Option<i64>,
    ) -> Result<(), InfraError> {
        let options = bollard::query_parameters::RestartContainerOptionsBuilder::default()
            .t(timeout.unwrap_or(10) as i32)
            .build();
        self.docker.restart_container(id, Some(options)).await.map_err(InfraError::Docker)
    }

    /// Remove a container.
    #[instrument(skip(self))]
    pub async fn remove_container(&self, id: &str, force: bool) -> Result<(), InfraError> {
        let options = RemoveContainerOptionsBuilder::default().force(force).build();
        self.docker.remove_container(id, Some(options)).await.map_err(InfraError::Docker)
    }

    /// Rename a container, running or not.
    #[instrument(skip(self))]
    pub async fn rename_container(&self, id: &str, new_name: &str) -> Result<(), InfraError> {
        let options = bollard::query_parameters::RenameContainerOptionsBuilder::default()
            .name(new_name)
            .build();
        self.docker.rename_container(id, options).await.map_err(InfraError::Docker)
    }

    /// Get container stats.
    #[instrument(skip(self))]
    pub fn stats(
        &self,
        id: &str,
    ) -> impl Stream<Item = Result<bollard::models::ContainerStatsResponse, bollard::errors::Error>>
    {
        let options = StatsOptions { stream: false, ..Default::default() };
        self.docker.stats(id, Some(options))
    }

    // ---------------------------------------------------------------------------
    // Container exec (interactive terminal)
    // ---------------------------------------------------------------------------

    /// Create an exec instance inside a container for interactive terminal use.
    ///
    /// Returns the exec ID that can be used with [`start_exec_tty`].
    #[instrument(skip_all)]
    pub async fn create_exec(
        &self,
        container_id: &str,
        cmd: &[&str],
    ) -> Result<String, InfraError> {
        self.create_exec_with_tty(container_id, cmd, true).await
    }

    /// Create an exec instance with an explicit TTY setting.
    ///
    /// J-23 fix (run 6): programmatic execs (file explorer `ls`/`cat`, engine
    /// password changes, scheduled commands) MUST run with `tty: false` — a
    /// TTY makes the daemon attach a pseudo-terminal, so tools like busybox
    /// `ls` colorize their output and every filename arrives wrapped in ANSI
    /// escapes (`\x1b[0;0mname\x1b[m`), corrupting parsed paths. Without a
    /// TTY stdout/stderr are demuxed cleanly. Only the interactive terminal
    /// (ws.rs) wants `tty: true` for raw keyboard/ANSI passthrough.
    #[instrument(skip_all)]
    pub async fn create_exec_with_tty(
        &self,
        container_id: &str,
        cmd: &[&str],
        tty: bool,
    ) -> Result<String, InfraError> {
        let config = CreateExecOptions {
            attach_stdin: Some(true),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(tty),
            cmd: Some(cmd.iter().map(|s| (*s).to_string()).collect()),
            ..Default::default()
        };
        let response =
            self.docker.create_exec(container_id, config).await.map_err(InfraError::Docker)?;
        Ok(response.id)
    }

    /// Start an exec instance with TTY enabled, returning a bidirectional
    /// handle for input/output.
    ///
    /// Returns `StartExecResults::Attached` containing:
    /// - `output`: a stream of `LogOutput` frames (stdout/stderr)
    /// - `input`: an `AsyncWrite` handle for sending stdin data
    #[instrument(skip(self))]
    pub async fn start_exec_tty(&self, exec_id: &str) -> Result<StartExecResults, InfraError> {
        let config = StartExecOptions { tty: true, detach: false, output_capacity: None };
        let result =
            self.docker.start_exec(exec_id, Some(config)).await.map_err(InfraError::Docker)?;
        Ok(result)
    }

    /// Resize the TTY for a running exec instance.
    #[instrument(skip(self))]
    pub async fn resize_exec(
        &self,
        exec_id: &str,
        width: u16,
        height: u16,
    ) -> Result<(), InfraError> {
        use bollard::exec::ResizeExecOptions;
        let options = ResizeExecOptions { height, width };
        self.docker.resize_exec(exec_id, options).await.map_err(InfraError::Docker)
    }

    /// Resize the TTY of `container_id`, the main process of the container,
    /// as `docker attach` does when the window of the one attached changes.
    #[instrument(skip(self))]
    pub async fn resize_container_tty(
        &self,
        container_id: &str,
        width: u16,
        height: u16,
    ) -> Result<(), InfraError> {
        use bollard::query_parameters::ResizeContainerTTYOptionsBuilder;
        let options = ResizeContainerTTYOptionsBuilder::default()
            .w(i32::from(width))
            .h(i32::from(height))
            .build();
        self.docker.resize_container_tty(container_id, options).await.map_err(InfraError::Docker)
    }

    /// Attach to the main process of `container_id`, as `docker attach` does:
    /// what the process writes from now on comes back, and what is written to
    /// the input goes to its stdin (DCK-017).
    ///
    /// What the process wrote before is not sent again, and nothing is run in
    /// the container. The handles are those of [`Self::start_exec_tty`], and
    /// they last as long as this client does.
    #[instrument(skip(self))]
    pub async fn attach_container_tty(
        &self,
        container_id: &str,
    ) -> Result<StartExecResults, InfraError> {
        use bollard::query_parameters::AttachContainerOptionsBuilder;

        let options = AttachContainerOptionsBuilder::default()
            .stdin(true)
            .stdout(true)
            .stderr(true)
            .stream(true)
            .logs(false)
            .build();
        let bollard::container::AttachContainerResults { output, input } = self
            .docker
            .attach_container(container_id, Some(options))
            .await
            .map_err(InfraError::Docker)?;
        Ok(StartExecResults::Attached { output, input })
    }

    /// Upload a tar archive into a container at the specified path.
    ///
    /// The archive is extracted inside the container. The `dest_path` is the
    /// directory inside the container where files will be extracted.
    #[instrument(skip(self, tar_data))]
    pub async fn upload_to_container(
        &self,
        container_id: &str,
        dest_path: &str,
        tar_data: Vec<u8>,
    ) -> Result<(), InfraError> {
        use bollard::query_parameters::UploadToContainerOptionsBuilder;
        let options = UploadToContainerOptionsBuilder::default().path(dest_path).build();
        self.docker
            .upload_to_container(container_id, Some(options), body_full(tar_data.into()))
            .await
            .map_err(InfraError::Docker)
    }

    /// Write one file into a directory inside a container with the given POSIX
    /// mode (e.g. `0o600`), wrapped in an in-memory tar archive and sent over
    /// the Docker API.
    ///
    /// Sends the bytes directly to the daemon without running a command on the
    /// host or a shell inside the container, so secrets carried in `contents`
    /// never appear on a command line.
    #[instrument(skip(self, contents))]
    pub async fn upload_file_to_container(
        &self,
        container_id: &str,
        dest_dir: &str,
        file_name: &str,
        contents: &[u8],
        mode: u32,
    ) -> Result<(), InfraError> {
        let size = u64::try_from(contents.len()).map_err(|_| {
            InfraError::OperationFailed("file is too large for a tar archive".to_owned())
        })?;
        let mut archive = Vec::new();
        {
            let mut tar = tar::Builder::new(&mut archive);
            let mut header = tar::Header::new_gnu();
            header.set_size(size);
            header.set_mode(mode);
            header.set_uid(0);
            header.set_gid(0);
            header.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut header, file_name, contents).map_err(|e| {
                InfraError::OperationFailed(format!("failed to build tar archive: {e}"))
            })?;
            tar.finish().map_err(|e| {
                InfraError::OperationFailed(format!("failed to finish tar archive: {e}"))
            })?;
        }
        self.upload_to_container(container_id, dest_dir, archive).await
    }

    /// Find a running container matching a Docker label filter.
    ///
    /// Returns the first matching container's ID, or `None` if no match.
    #[instrument(skip_all)]
    pub async fn find_container_by_label(
        &self,
        label_key: &str,
        label_value: &str,
    ) -> Result<Option<String>, InfraError> {
        let mut filters = HashMap::new();
        filters.insert("status".to_string(), vec!["running".to_string()]);
        filters.insert("label".to_string(), vec![format!("{label_key}={label_value}")]);
        let options = ListContainersOptionsBuilder::default().filters(&filters).build();
        let containers =
            self.docker.list_containers(Some(options)).await.map_err(InfraError::Docker)?;
        Ok(containers.into_iter().next().and_then(|c| c.id))
    }

    /// Find a running container for a Swarm service by app name.
    #[instrument(skip(self))]
    pub async fn find_swarm_container(&self, app_name: &str) -> Result<Option<String>, InfraError> {
        self.find_container_by_label("com.docker.swarm.service.name", app_name).await
    }

    /// Find a running container matching a Docker container name filter.
    #[instrument(skip(self))]
    pub async fn find_running_container_by_name(
        &self,
        name: &str,
    ) -> Result<Option<String>, InfraError> {
        let mut filters = HashMap::new();
        filters.insert("status".to_string(), vec!["running".to_string()]);
        filters.insert("name".to_string(), vec![name.to_string()]);
        let options = ListContainersOptionsBuilder::default().filters(&filters).build();
        let containers =
            self.docker.list_containers(Some(options)).await.map_err(InfraError::Docker)?;
        Ok(containers
            .iter()
            .find(|c| {
                c.names
                    .as_ref()
                    .is_some_and(|names| names.iter().any(|n| container_name_matches(n, name)))
            })
            .and_then(|c| c.id.clone()))
    }

    /// Every running container carrying the label `label_key=label_value`, as
    /// this daemon holds them: a Swarm task on another node is not among them.
    #[instrument(skip_all)]
    pub async fn list_running_containers_by_label(
        &self,
        label_key: &str,
        label_value: &str,
    ) -> Result<Vec<bollard::models::ContainerSummary>, InfraError> {
        let mut filters = HashMap::new();
        filters.insert("status".to_string(), vec!["running".to_string()]);
        filters.insert("label".to_string(), vec![format!("{label_key}={label_value}")]);
        let options = ListContainersOptionsBuilder::default().filters(&filters).build();
        self.docker.list_containers(Some(options)).await.map_err(InfraError::Docker)
    }

    /// List container IDs (running or stopped) that currently mount `volume_name`.
    #[instrument(skip(self))]
    pub async fn list_containers_using_volume(
        &self,
        volume_name: &str,
    ) -> Result<Vec<String>, InfraError> {
        let mut filters = HashMap::new();
        filters.insert("volume".to_string(), vec![volume_name.to_string()]);
        let options = ListContainersOptionsBuilder::default().all(true).filters(&filters).build();
        let containers =
            self.docker.list_containers(Some(options)).await.map_err(InfraError::Docker)?;
        Ok(containers.into_iter().filter_map(|c| c.id).collect())
    }

    /// List volume names matching a Docker label filter (`key=value`).
    #[instrument(skip_all)]
    pub async fn list_volumes_by_label(
        &self,
        label_key: &str,
        label_value: &str,
    ) -> Result<Vec<String>, InfraError> {
        let mut filters = HashMap::new();
        filters.insert("label".to_string(), vec![format!("{label_key}={label_value}")]);
        let options = bollard::query_parameters::ListVolumesOptionsBuilder::default()
            .filters(&filters)
            .build();
        let resp = self.docker.list_volumes(Some(options)).await.map_err(InfraError::Docker)?;
        Ok(resp.volumes.unwrap_or_default().into_iter().map(|v| v.name).collect())
    }

    /// Find a running container for a docker-compose project+service.
    #[instrument(skip(self))]
    pub async fn find_compose_container(
        &self,
        project: &str,
        service: &str,
    ) -> Result<Option<String>, InfraError> {
        // Try docker-compose label first (plain compose)
        if let Some(id) =
            self.find_container_by_label("com.docker.compose.project", project).await?
        {
            // Narrow by service label if provided
            if !service.is_empty()
                && let Some(svc_id) =
                    self.find_container_by_label("com.docker.compose.service", service).await?
            {
                return Ok(Some(svc_id));
            }
            return Ok(Some(id));
        }
        // Fall back to stack labels
        if service.is_empty() {
            self.find_container_by_label("com.docker.stack.namespace", project).await
        } else {
            let stack_service = format!("{project}_{service}");
            self.find_container_by_label("com.docker.swarm.service.name", &stack_service).await
        }
    }

    /// Execute a command inside a running container and capture the output.
    ///
    /// Creates an exec instance, starts it, and collects stdout/stderr.
    /// Runs WITHOUT a TTY (J-23, run 6): TTY execs make tools like busybox
    /// `ls` emit ANSI-colorized output and merge stderr into the stdout
    /// stream, corrupting parsed filenames and exit-code handling.
    #[instrument(skip_all)]
    pub async fn exec_in_container(
        &self,
        container_id: &str,
        shell: &str,
        command: &str,
    ) -> Result<ExecResult, InfraError> {
        // No stdin is attached: a one-shot command that reads its stdin (mongosh among
        // them) would wait on a pipe nobody writes to, or never run its eval at all,
        // where the same command with stdin closed runs and ends. Commands that need
        // input go through `exec_with_stdin`, which attaches and feeds it.
        let create_config = bollard::exec::CreateExecOptions {
            attach_stdin: Some(false),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(false),
            cmd: Some(vec![shell.to_owned(), "-c".to_owned(), command.to_owned()]),
            ..Default::default()
        };
        let exec_id = self
            .docker
            .create_exec(container_id, create_config)
            .await
            .map_err(InfraError::Docker)?
            .id;
        let start_config =
            bollard::exec::StartExecOptions { tty: false, detach: false, output_capacity: None };
        let result = self
            .docker
            .start_exec(&exec_id, Some(start_config))
            .await
            .map_err(InfraError::Docker)?;
        match result {
            bollard::exec::StartExecResults::Attached { output, .. } => {
                use futures_util::StreamExt;
                let mut stdout = String::new();
                let mut stderr = String::new();
                let mut stream = output;
                while let Some(item) = stream.next().await {
                    match item {
                        Ok(LogOutput::StdErr { message }) => {
                            stderr.push_str(&String::from_utf8_lossy(&message));
                        }
                        Ok(LogOutput::StdOut { message } | LogOutput::Console { message }) => {
                            stdout.push_str(&String::from_utf8_lossy(&message));
                        }
                        _ => {}
                    }
                }
                // Check exit code
                let inspect =
                    self.docker.inspect_exec(&exec_id).await.map_err(InfraError::Docker)?;
                let exit_code = inspect.exit_code.unwrap_or(-1);
                Ok(ExecResult { stdout, stderr, exit_code })
            }
            bollard::exec::StartExecResults::Detached => {
                Ok(ExecResult { stdout: String::new(), stderr: String::new(), exit_code: 0 })
            }
        }
    }

    /// Run a command inside a running container with the given environment
    /// variables and the given bytes on its stdin, with no shell around it,
    /// and return what it wrote and how it ended.
    ///
    /// The command and the environment go in the exec request of the Docker
    /// API and never on the command line of a process on the host: the process
    /// list shows no password that an environment variable carries, and no
    /// quoting stands between a password and the command that reads it. The
    /// input is closed once written, which is the end of stdin for the command.
    ///
    /// The exit code is `-1` when the daemon has not given one 30 seconds
    /// after the output ended.
    #[instrument(skip_all)]
    pub async fn exec_with_stdin(
        &self,
        container_id: &str,
        cmd: &[&str],
        env: &[(&str, &str)],
        input: &[u8],
    ) -> Result<ExecResult, InfraError> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;

        let config = CreateExecOptions {
            attach_stdin: Some(true),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(false),
            env: Some(env.iter().map(|(name, value)| format!("{name}={value}")).collect()),
            cmd: Some(cmd.iter().map(|part| (*part).to_string()).collect()),
            ..Default::default()
        };
        let exec =
            self.docker.create_exec(container_id, config).await.map_err(InfraError::Docker)?;
        let start_config =
            bollard::exec::StartExecOptions { tty: false, detach: false, output_capacity: None };
        let (output, mut stdin) = match self
            .docker
            .start_exec(&exec.id, Some(start_config))
            .await
            .map_err(InfraError::Docker)?
        {
            bollard::exec::StartExecResults::Attached { output, input } => (output, input),
            bollard::exec::StartExecResults::Detached => {
                return Err(InfraError::OperationFailed(format!(
                    "the exec in {container_id} did not attach"
                )));
            }
        };

        // Both at once, as the `docker exec` client writes and reads: a command
        // that stops reading its stdin to write an error fills what the daemon
        // sends, and the daemon then stops reading what is written to it.
        let feed = async {
            let written = stdin.write_all(input).await;
            let _ = stdin.flush().await;
            // The write side of the connection, which is the end of stdin for
            // the command. Both halves hold one socket, so dropping the handle
            // would leave it open.
            let _ = stdin.shutdown().await;
            written
        };
        let drain = async {
            let mut stdout = String::new();
            let mut stderr = String::new();
            let mut stream = output;
            while let Some(item) = stream.next().await {
                match item {
                    Ok(LogOutput::StdErr { message }) => {
                        stderr.push_str(&String::from_utf8_lossy(&message));
                    }
                    Ok(LogOutput::StdOut { message } | LogOutput::Console { message }) => {
                        stdout.push_str(&String::from_utf8_lossy(&message));
                    }
                    _ => {}
                }
            }
            (stdout, stderr)
        };
        let (written, (stdout, stderr)) = tokio::join!(feed, drain);

        let exit_code = self.exec_exit_code(&exec.id).await?;
        // A command that failed says why on stderr after it stopped reading
        // its input, so a write that broke is its failure and not one of ours
        // while the exit code says so.
        if let Err(e) = written
            && exit_code == 0
        {
            return Err(InfraError::OperationFailed(format!(
                "the exec in {container_id} ended before it read all of its input: {e}"
            )));
        }
        Ok(ExecResult { stdout, stderr, exit_code })
    }

    /// Run a command inside a running container with the given environment
    /// variables, with no shell around it, and return its stdout as raw bytes,
    /// its stderr as text, and how it ended.
    ///
    /// The command and the environment go in the exec request of the Docker
    /// API and never on the command line of a process on the host: the process
    /// list shows no password that an environment variable carries, and no
    /// quoting stands between a password and the command that reads it.
    ///
    /// The exit code is `-1` when the daemon has not given one 30 seconds
    /// after the output ended.
    #[instrument(skip_all)]
    pub async fn exec_output(
        &self,
        container_id: &str,
        cmd: &[&str],
        env: &[(&str, &str)],
    ) -> Result<ExecOutput, InfraError> {
        use futures_util::StreamExt;

        let config = CreateExecOptions {
            attach_stdin: Some(false),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(false),
            env: (!env.is_empty())
                .then(|| env.iter().map(|(name, value)| format!("{name}={value}")).collect()),
            cmd: Some(cmd.iter().map(|part| (*part).to_string()).collect()),
            ..Default::default()
        };
        let exec =
            self.docker.create_exec(container_id, config).await.map_err(InfraError::Docker)?;
        let start_config = StartExecOptions { tty: false, detach: false, output_capacity: None };
        let mut stream = match self
            .docker
            .start_exec(&exec.id, Some(start_config))
            .await
            .map_err(InfraError::Docker)?
        {
            StartExecResults::Attached { output, .. } => output,
            StartExecResults::Detached => {
                return Err(InfraError::OperationFailed(format!(
                    "the exec in {container_id} did not attach"
                )));
            }
        };

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        while let Some(item) = stream.next().await {
            match item.map_err(InfraError::Docker)? {
                LogOutput::StdErr { message } => stderr.extend_from_slice(&message),
                LogOutput::StdOut { message } | LogOutput::Console { message } => {
                    stdout.extend_from_slice(&message);
                }
                LogOutput::StdIn { .. } => {}
            }
        }

        let exit_code = self.exec_exit_code(&exec.id).await?;
        Ok(ExecOutput { stdout, stderr: String::from_utf8_lossy(&stderr).into_owned(), exit_code })
    }

    /// Start a non-TTY exec inside `container_id` with no shell around it and
    /// return an [`AttachedExec`] handle that streams stdout/stderr chunks
    /// without buffering the entire output in memory.
    #[instrument(skip_all)]
    pub async fn start_exec_output(
        &self,
        container_id: &str,
        cmd: &[&str],
        env: &[(&str, &str)],
    ) -> Result<AttachedExec, InfraError> {
        self.start_exec_output_as(container_id, None, cmd, env).await
    }

    /// [`Self::start_exec_output`], run as the user `user` of the container names, which can be
    /// a number: the owner of a file the command must write as, for one.
    #[instrument(skip_all)]
    pub async fn start_exec_output_as(
        &self,
        container_id: &str,
        user: Option<&str>,
        cmd: &[&str],
        env: &[(&str, &str)],
    ) -> Result<AttachedExec, InfraError> {
        let config = CreateExecOptions {
            attach_stdin: Some(false),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(false),
            user: user.map(str::to_owned),
            env: (!env.is_empty())
                .then(|| env.iter().map(|(name, value)| format!("{name}={value}")).collect()),
            cmd: Some(cmd.iter().map(|part| (*part).to_string()).collect()),
            ..Default::default()
        };
        let exec =
            self.docker.create_exec(container_id, config).await.map_err(InfraError::Docker)?;
        let start_config = StartExecOptions { tty: false, detach: false, output_capacity: None };
        let output = match self
            .docker
            .start_exec(&exec.id, Some(start_config))
            .await
            .map_err(InfraError::Docker)?
        {
            StartExecResults::Attached { output, .. } => output,
            StartExecResults::Detached => {
                return Err(InfraError::OperationFailed(format!(
                    "the exec in {container_id} did not attach"
                )));
            }
        };
        Ok(AttachedExec { docker: self.clone(), exec_id: exec.id, output })
    }

    /// Run `cmd` inside a running container with no shell around it, marked
    /// `OXPLOY_EXEC_ID=tag` in its environment, and return an [`AttachedExec`]
    /// that streams what it writes without buffering it.
    ///
    /// [`Self::stop_tagged_exec`] ends the command through the mark.
    #[instrument(skip_all)]
    pub async fn start_exec_tagged(
        &self,
        container_id: &str,
        cmd: &[&str],
        tag: &str,
    ) -> Result<AttachedExec, InfraError> {
        self.start_exec_output_as(container_id, None, cmd, &[(EXEC_MARK, tag)]).await
    }

    /// End the exec `exec_id` in `container_id`, which `tag` marks, where what
    /// waited for it has stopped waiting.
    ///
    /// The daemon has no call that ends an exec, and a closed stream leaves it
    /// running. So every process carrying the mark is signalled from inside
    /// the container: `TERM` first, and `KILL` where the exec still runs
    /// [`STOP_GRACE`] later. Nothing else in the container is touched, and
    /// nothing ends where it has no `/proc`, `sh`, `tr` and `grep`.
    #[instrument(skip_all)]
    pub async fn stop_tagged_exec(&self, container_id: &str, exec_id: &str, tag: &str) {
        self.signal_marked(container_id, tag, "TERM").await;
        let deadline = tokio::time::Instant::now() + STOP_GRACE;
        while tokio::time::Instant::now() < deadline {
            match self.docker.inspect_exec(exec_id).await {
                Ok(inspect) if inspect.running.unwrap_or(false) => {}
                _ => return,
            }
            tokio::time::sleep(EXEC_EXIT_POLL).await;
        }
        self.signal_marked(container_id, tag, "KILL").await;
    }

    /// Signal, from inside `container_id`, every process whose environment
    /// holds `OXPLOY_EXEC_ID=tag`. The tag and the signal are arguments of the
    /// script and never part of its text.
    async fn signal_marked(&self, container_id: &str, tag: &str, signal: &str) {
        const SCRIPT: &str = "for d in /proc/[0-9]*; do \
            if tr '\\0' '\\n' <\"$d/environ\" 2>/dev/null | grep -qx \"OXPLOY_EXEC_ID=$1\"; then \
            kill -s \"$2\" \"${d#/proc/}\" 2>/dev/null; fi; \
            done";
        let _ = self
            .exec_output(container_id, &["/bin/sh", "-c", SCRIPT, "sh", tag, signal], &[])
            .await;
    }

    /// Run a command inside a running container with no shell around it,
    /// streaming `reader` into stdin without buffering the whole payload in
    /// memory, and return stdout/stderr, exit code, and bytes streamed.
    #[instrument(skip_all)]
    pub async fn exec_with_stdin_stream<R>(
        &self,
        container_id: &str,
        cmd: &[&str],
        env: &[(&str, &str)],
        reader: R,
    ) -> Result<(ExecResult, u64), InfraError>
    where
        R: tokio::io::AsyncRead + Unpin + Send,
    {
        self.exec_with_stdin_stream_tapping(container_id, cmd, env, reader, |_| {}).await
    }

    /// [`Self::exec_with_stdin_stream`], which also hands `tap` each chunk the command
    /// writes as it arrives, so that a log can be read while the command still runs. What
    /// comes back is the same.
    #[instrument(skip_all)]
    pub async fn exec_with_stdin_stream_tapping<R, F>(
        &self,
        container_id: &str,
        cmd: &[&str],
        env: &[(&str, &str)],
        mut reader: R,
        mut tap: F,
    ) -> Result<(ExecResult, u64), InfraError>
    where
        R: tokio::io::AsyncRead + Unpin + Send,
        F: FnMut(ExecChunk) + Send,
    {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;

        let config = CreateExecOptions {
            attach_stdin: Some(true),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(false),
            env: (!env.is_empty())
                .then(|| env.iter().map(|(name, value)| format!("{name}={value}")).collect()),
            cmd: Some(cmd.iter().map(|part| (*part).to_string()).collect()),
            ..Default::default()
        };
        let exec =
            self.docker.create_exec(container_id, config).await.map_err(InfraError::Docker)?;
        let start_config = StartExecOptions { tty: false, detach: false, output_capacity: None };
        let (output, mut stdin) = match self
            .docker
            .start_exec(&exec.id, Some(start_config))
            .await
            .map_err(InfraError::Docker)?
        {
            StartExecResults::Attached { output, input } => (output, input),
            StartExecResults::Detached => {
                return Err(InfraError::OperationFailed(format!(
                    "the exec in {container_id} did not attach"
                )));
            }
        };

        let feed = async {
            let copied = tokio::io::copy(&mut reader, &mut stdin).await;
            let _ = stdin.flush().await;
            let _ = stdin.shutdown().await;
            copied
        };
        let drain = async {
            let mut stdout = String::new();
            let mut stderr = String::new();
            let mut stream = output;
            while let Some(item) = stream.next().await {
                match item {
                    Ok(LogOutput::StdErr { message }) => {
                        let text = String::from_utf8_lossy(&message).into_owned();
                        if stderr.len() < 65_536 {
                            stderr.push_str(&text);
                        }
                        tap(ExecChunk::Stderr(text));
                    }
                    Ok(LogOutput::StdOut { message } | LogOutput::Console { message }) => {
                        if stdout.len() < EXEC_CAPTURE_LIMIT {
                            stdout.push_str(&String::from_utf8_lossy(&message));
                        }
                        tap(ExecChunk::Stdout(message.to_vec()));
                    }
                    _ => {}
                }
            }
            (stdout, stderr)
        };
        let (copied, (stdout, stderr)) = tokio::join!(feed, drain);

        let exit_code = self.exec_exit_code(&exec.id).await?;
        let bytes_written = match copied {
            Ok(n) => n,
            Err(e) if exit_code == 0 => {
                return Err(InfraError::OperationFailed(format!(
                    "the exec in {container_id} ended before it read all of its input: {e}"
                )));
            }
            Err(_) => 0,
        };
        Ok((ExecResult { stdout, stderr, exit_code }, bytes_written))
    }

    async fn create_helper_container(
        &self,
        image: &str,
        body: ContainerCreateBody,
    ) -> Result<String, InfraError> {
        match self.docker.create_container(None, body.clone()).await {
            Ok(resp) => Ok(resp.id),
            Err(bollard::errors::Error::DockerResponseServerError { status_code: 404, .. }) => {
                self.pull_image_blocking(image).await?;
                let resp =
                    self.docker.create_container(None, body).await.map_err(InfraError::Docker)?;
                Ok(resp.id)
            }
            Err(e) => Err(InfraError::Docker(e)),
        }
    }

    /// Run a short-lived helper container on this server's daemon and stream
    /// its stdout/stderr without buffering the entire output in memory.
    ///
    /// Callers must call [`AttachedContainer::finish`] or
    /// [`AttachedContainer::cleanup`] so the helper container is removed.
    #[instrument(skip_all)]
    pub async fn run_container_stream_output(
        &self,
        image: &str,
        cmd: &[&str],
        binds: Vec<String>,
    ) -> Result<AttachedContainer, InfraError> {
        let host_config = bollard::service::HostConfig {
            binds: (!binds.is_empty()).then_some(binds),
            auto_remove: Some(false),
            ..Default::default()
        };
        let body = ContainerCreateBody {
            image: Some(image.to_owned()),
            cmd: Some(cmd.iter().map(|s| (*s).to_owned()).collect()),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(false),
            host_config: Some(host_config),
            ..Default::default()
        };
        let container_id = self.create_helper_container(image, body).await?;

        let attach_opts = bollard::query_parameters::AttachContainerOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .stream(true)
            .build();
        let attached = match self.docker.attach_container(&container_id, Some(attach_opts)).await {
            Ok(attached) => attached,
            Err(e) => {
                let _ = self.remove_container(&container_id, true).await;
                return Err(InfraError::Docker(e));
            }
        };

        if let Err(e) = self.docker.start_container(&container_id, None).await {
            let _ = self.remove_container(&container_id, true).await;
            return Err(InfraError::Docker(e));
        }

        Ok(AttachedContainer { docker: self.clone(), container_id, output: attached.output })
    }

    /// Run a short-lived helper container on this server's daemon, streaming
    /// `reader` into its stdin without buffering the whole payload in memory,
    /// then wait for exit and remove the container.
    #[instrument(skip_all)]
    pub async fn run_container_with_stdin_stream<R>(
        &self,
        image: &str,
        cmd: &[&str],
        binds: Vec<String>,
        mut reader: R,
    ) -> Result<(ExecResult, u64), InfraError>
    where
        R: tokio::io::AsyncRead + Unpin + Send,
    {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;

        let host_config = bollard::service::HostConfig {
            binds: (!binds.is_empty()).then_some(binds),
            auto_remove: Some(false),
            ..Default::default()
        };
        let body = ContainerCreateBody {
            image: Some(image.to_owned()),
            cmd: Some(cmd.iter().map(|s| (*s).to_owned()).collect()),
            attach_stdin: Some(true),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            open_stdin: Some(true),
            stdin_once: Some(true),
            tty: Some(false),
            host_config: Some(host_config),
            ..Default::default()
        };
        let container_id = self.create_helper_container(image, body).await?;

        let attach_opts = bollard::query_parameters::AttachContainerOptionsBuilder::default()
            .stdin(true)
            .stdout(true)
            .stderr(true)
            .stream(true)
            .build();
        let attached = match self.docker.attach_container(&container_id, Some(attach_opts)).await {
            Ok(a) => a,
            Err(e) => {
                let _ = self.remove_container(&container_id, true).await;
                return Err(InfraError::Docker(e));
            }
        };

        if let Err(e) = self.docker.start_container(&container_id, None).await {
            let _ = self.remove_container(&container_id, true).await;
            return Err(InfraError::Docker(e));
        }

        let mut stdin = attached.input;
        let output = attached.output;

        let feed = async {
            let copied = tokio::io::copy(&mut reader, &mut stdin).await;
            let _ = stdin.flush().await;
            let _ = stdin.shutdown().await;
            copied
        };
        let drain = async {
            let mut stdout = String::new();
            let mut stderr = String::new();
            let mut stream = output;
            while let Some(item) = stream.next().await {
                match item {
                    Ok(LogOutput::StdErr { message }) if stderr.len() < 65_536 => {
                        stderr.push_str(&String::from_utf8_lossy(&message));
                    }
                    Ok(LogOutput::StdOut { message } | LogOutput::Console { message })
                        if stdout.len() < EXEC_CAPTURE_LIMIT =>
                    {
                        stdout.push_str(&String::from_utf8_lossy(&message));
                    }
                    _ => {}
                }
            }
            (stdout, stderr)
        };

        let (copied, (stdout, stderr)) = tokio::join!(feed, drain);

        let wait_res = self.wait_container_exit_code(&container_id).await;
        let _ = self.remove_container(&container_id, true).await;
        let exit_code = wait_res?;

        let bytes_written = match copied {
            Ok(n) => n,
            Err(e) if exit_code == 0 => {
                return Err(InfraError::OperationFailed(format!(
                    "helper container {container_id} ended before reading all input: {e}"
                )));
            }
            Err(_) => 0,
        };
        Ok((ExecResult { stdout, stderr, exit_code }, bytes_written))
    }

    /// Run one command in a throwaway container of `image`, with the image's entrypoint left
    /// out, and return how it ended: `argv` is the program and its arguments, and `user` is
    /// the user of the image it runs as, where that is not root.
    ///
    /// The container is removed whatever happens. It is for a check that has to end, such as the
    /// one an engine offers for its configuration file: it takes no stdin and writes little.
    #[instrument(skip_all)]
    pub async fn run_container_to_exit(
        &self,
        image: &str,
        user: Option<&str>,
        argv: &[String],
        binds: Vec<String>,
    ) -> Result<ExecResult, InfraError> {
        let options = RunToExitOptions { network: None, env: HashMap::new(), auto_remove: false };
        self.run_container_to_exit_inner(image, user, argv, binds, options).await
    }

    /// Like [`run_container_to_exit`](Self::run_container_to_exit) for a
    /// helper container that must not outlive a crashed panel: the daemon
    /// removes it when it exits, so an interrupted scan or screenshot leaves
    /// no container or writable layer behind.
    ///
    /// # Errors
    ///
    /// As [`run_container_to_exit`](Self::run_container_to_exit), and when
    /// the container does not end within the shared timeout.
    #[instrument(skip(self, argv, binds), fields(image = %image))]
    pub async fn run_ephemeral_container_to_exit(
        &self,
        image: &str,
        user: Option<&str>,
        argv: &[String],
        binds: Vec<String>,
    ) -> Result<ExecResult, InfraError> {
        let options = RunToExitOptions { network: None, env: HashMap::new(), auto_remove: true };
        self.run_container_to_exit_inner(image, user, argv, binds, options).await
    }

    /// Like [`Self::run_container_to_exit`], with a network mode (such as
    /// `host`, for reaching the WireGuard mesh directly) and environment
    /// variables passed in the container's environment rather than its
    /// command line.
    #[instrument(skip_all)]
    pub async fn run_container_to_exit_with(
        &self,
        image: &str,
        user: Option<&str>,
        argv: &[String],
        binds: Vec<String>,
        network: Option<&str>,
        env: HashMap<String, String>,
    ) -> Result<ExecResult, InfraError> {
        let options = RunToExitOptions { network, env, auto_remove: false };
        self.run_container_to_exit_inner(image, user, argv, binds, options).await
    }

    async fn run_container_to_exit_inner(
        &self,
        image: &str,
        user: Option<&str>,
        argv: &[String],
        binds: Vec<String>,
        options: RunToExitOptions<'_>,
    ) -> Result<ExecResult, InfraError> {
        let RunToExitOptions { network, env, auto_remove } = options;
        use futures_util::StreamExt;
        let (program, arguments) = argv.split_first().ok_or_else(|| {
            InfraError::OperationFailed("run_container_to_exit_with needs a program".to_owned())
        })?;
        let host_config = bollard::service::HostConfig {
            binds: (!binds.is_empty()).then_some(binds),
            network_mode: network.map(str::to_owned),
            auto_remove: Some(auto_remove),
            ..Default::default()
        };
        let body = ContainerCreateBody {
            image: Some(image.to_owned()),
            entrypoint: Some(vec![program.clone()]),
            cmd: Some(arguments.to_vec()),
            user: user.map(str::to_owned),
            env: (!env.is_empty())
                .then(|| env.into_iter().map(|(key, value)| format!("{key}={value}")).collect()),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(false),
            host_config: Some(host_config),
            ..Default::default()
        };
        let container_id = self.create_helper_container(image, body).await?;
        let attach_opts = bollard::query_parameters::AttachContainerOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .stream(true)
            .build();
        let attached = match self.docker.attach_container(&container_id, Some(attach_opts)).await {
            Ok(attached) => attached,
            Err(e) => {
                let _ = self.remove_container(&container_id, true).await;
                return Err(InfraError::Docker(e));
            }
        };
        if let Err(e) = self.docker.start_container(&container_id, None).await {
            let _ = self.remove_container(&container_id, true).await;
            return Err(InfraError::Docker(e));
        }

        let run = async {
            let mut stdout = String::new();
            let mut stderr = String::new();
            let mut stream = attached.output;
            let read = async {
                while let Some(item) = stream.next().await {
                    match item {
                        Ok(LogOutput::StdErr { message }) if stderr.len() < 65_536 => {
                            stderr.push_str(&String::from_utf8_lossy(&message));
                        }
                        Ok(LogOutput::StdOut { message } | LogOutput::Console { message })
                            if stdout.len() < EXEC_CAPTURE_LIMIT =>
                        {
                            stdout.push_str(&String::from_utf8_lossy(&message));
                        }
                        _ => {}
                    }
                }
                (stdout, stderr)
            };
            let wait = self.wait_container_exit_code(&container_id);
            let ((stdout, stderr), exit_code) = tokio::join!(read, wait);
            Ok::<_, InfraError>(ExecResult { stdout, stderr, exit_code: exit_code? })
        };
        let outcome = tokio::time::timeout(CONTAINER_RUN_TIMEOUT, run).await;
        if !auto_remove {
            let _ = self.remove_container(&container_id, true).await;
        }
        outcome.unwrap_or_else(|_| {
            Err(InfraError::OperationFailed(format!(
                "a one-off container of {image} did not end within {} seconds",
                CONTAINER_RUN_TIMEOUT.as_secs()
            )))
        })
    }

    /// Run one command in a throwaway container of the image of the volume file
    /// browser (`volume_files::HELPER_IMAGE`) that has the Docker volume
    /// `volume` mounted at `volume_files::VOLUME_MOUNT` and nothing else of the
    /// host, and return how it ended and what it wrote, with whether its
    /// standard output was cut at the limit the caller gave.
    ///
    /// The container has no network. Where `stdin` is given it is written to the
    /// container's standard input, which is then closed. The container is
    /// removed whatever happens, also when it has not ended within
    /// [`VOLUME_HELPER_TIMEOUT`], when it is killed first.
    #[instrument(skip_all)]
    pub async fn run_volume_helper(
        &self,
        volume: &str,
        read_only: bool,
        argv: &[String],
        stdin: Option<Vec<u8>>,
        stdout_limit: usize,
    ) -> Result<(ExecResult, bool), InfraError> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;

        let mount = format!(
            "{volume}:{}{}",
            crate::docker::volume_files::VOLUME_MOUNT,
            if read_only { ":ro" } else { "" }
        );
        let (program, arguments) = argv.split_first().ok_or_else(|| {
            InfraError::OperationFailed("run_volume_helper needs a program".to_owned())
        })?;
        let host_config = bollard::service::HostConfig {
            binds: Some(vec![mount]),
            network_mode: Some("none".to_owned()),
            auto_remove: Some(false),
            ..Default::default()
        };
        let body = ContainerCreateBody {
            image: Some(crate::docker::volume_files::HELPER_IMAGE.to_owned()),
            entrypoint: Some(vec![program.clone()]),
            cmd: Some(arguments.to_vec()),
            attach_stdin: stdin.as_ref().map(|_| true),
            open_stdin: stdin.as_ref().map(|_| true),
            stdin_once: stdin.as_ref().map(|_| true),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(false),
            host_config: Some(host_config),
            ..Default::default()
        };
        let container_id =
            self.create_helper_container(crate::docker::volume_files::HELPER_IMAGE, body).await?;
        let mut attach = bollard::query_parameters::AttachContainerOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .stream(true);
        if stdin.is_some() {
            attach = attach.stdin(true);
        }
        let attach_opts = attach.build();
        let attached = match self.docker.attach_container(&container_id, Some(attach_opts)).await {
            Ok(attached) => attached,
            Err(e) => {
                let _ = self.remove_container(&container_id, true).await;
                return Err(InfraError::Docker(e));
            }
        };
        if let Err(e) = self.docker.start_container(&container_id, None).await {
            let _ = self.remove_container(&container_id, true).await;
            return Err(InfraError::Docker(e));
        }

        let run = async {
            let feed = async {
                if let Some(bytes) = stdin {
                    let mut input = attached.input;
                    let _ = input.write_all(&bytes).await;
                    let _ = input.flush().await;
                    let _ = input.shutdown().await;
                }
            };
            let drain = async {
                let mut stdout = String::new();
                let mut stderr = String::new();
                let mut truncated = false;
                let mut stream = attached.output;
                while let Some(item) = stream.next().await {
                    let message = match item {
                        Ok(LogOutput::StdErr { message }) => {
                            if stderr.len() < VOLUME_HELPER_STDERR_LIMIT {
                                stderr.push_str(&String::from_utf8_lossy(&message));
                            }
                            continue;
                        }
                        Ok(LogOutput::StdOut { message } | LogOutput::Console { message }) => {
                            message
                        }
                        Ok(LogOutput::StdIn { .. }) | Err(_) => continue,
                    };
                    let room = stdout_limit.saturating_sub(stdout.len());
                    if room == 0 {
                        truncated = true;
                        continue;
                    }
                    let text = String::from_utf8_lossy(&message);
                    let cutoff = text.floor_char_boundary(room.min(text.len()));
                    if cutoff < text.len() {
                        truncated = true;
                    }
                    stdout.push_str(&text[..cutoff]);
                }
                (stdout, stderr, truncated)
            };
            let ((), (stdout, stderr, truncated)) = tokio::join!(feed, drain);
            let exit_code = self.wait_container_exit_code(&container_id).await?;
            Ok::<_, InfraError>((ExecResult { stdout, stderr, exit_code }, truncated))
        };
        let outcome = tokio::time::timeout(VOLUME_HELPER_TIMEOUT, run).await;
        let _ = self.remove_container(&container_id, true).await;
        outcome.unwrap_or_else(|_| {
            Err(InfraError::OperationFailed(format!(
                "the helper container on volume {volume} did not end within {} seconds",
                VOLUME_HELPER_TIMEOUT.as_secs()
            )))
        })
    }

    async fn wait_container_exit_code(&self, container_id: &str) -> Result<i64, InfraError> {
        use futures_util::StreamExt;
        let options = bollard::query_parameters::WaitContainerOptionsBuilder::default()
            .condition("not-running")
            .build();
        let mut wait_stream = self.docker.wait_container(container_id, Some(options));
        if let Some(item) = wait_stream.next().await {
            // Bollard turns every positive exit code of a wait into this
            // error, code included; an ended container that exits 3 is not
            // a failed wait, so the code is the answer either way.
            return match item {
                Ok(resp) => Ok(resp.status_code),
                Err(bollard::errors::Error::DockerContainerWaitError { code, .. }) => Ok(code),
                Err(error) => Err(InfraError::Docker(error)),
            };
        }
        Ok(-1)
    }

    /// The exit code of an ended exec.
    ///
    /// The output of an exec can end before the daemon has recorded how the
    /// exec ended, so the daemon is asked until it says the exec is no longer
    /// running, or 30 seconds have passed, and the code is then `-1`.
    #[instrument(skip(self))]
    async fn exec_exit_code(&self, exec_id: &str) -> Result<i64, InfraError> {
        let deadline = tokio::time::Instant::now() + EXEC_EXIT_GRACE;
        loop {
            let inspect = self.docker.inspect_exec(exec_id).await.map_err(InfraError::Docker)?;
            if !inspect.running.unwrap_or(false) {
                return Ok(inspect.exit_code.unwrap_or(-1));
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(-1);
            }
            tokio::time::sleep(EXEC_EXIT_POLL).await;
        }
    }

    // ---------------------------------------------------------------------------
    // Swarm service operations
    // ---------------------------------------------------------------------------

    /// Deploy a Docker Swarm service.
    #[instrument(skip_all)]
    pub async fn create_service(
        &self,
        config: ServiceSpec,
    ) -> Result<bollard::models::ServiceCreateResponse, InfraError> {
        self.docker.create_service(config, None).await.map_err(InfraError::Docker)
    }

    /// Deploy a Docker Swarm service with optional registry credentials.
    #[instrument(skip_all)]
    pub async fn create_service_with_auth(
        &self,
        config: ServiceSpec,
        auth: Option<bollard::auth::DockerCredentials>,
    ) -> Result<bollard::models::ServiceCreateResponse, InfraError> {
        self.docker.create_service(config, auth).await.map_err(InfraError::Docker)
    }

    /// Inspect a Swarm service by name or ID.
    #[instrument(skip(self))]
    pub async fn inspect_service(
        &self,
        name: &str,
    ) -> Result<bollard::models::Service, InfraError> {
        self.docker.inspect_service(name, None).await.map_err(InfraError::Docker)
    }

    /// Update a Swarm service (for rolling deploys).
    ///
    /// `version` is the current service version index obtained from
    /// `inspect_service`. The Docker API rejects stale version numbers.
    #[instrument(skip_all)]
    pub async fn update_service(
        &self,
        name: &str,
        spec: ServiceSpec,
        version: u64,
    ) -> Result<(), InfraError> {
        let version_i32: i32 = version
            .try_into()
            .map_err(|_| InfraError::OperationFailed("Service version too large for i32".into()))?;
        let options = UpdateServiceOptionsBuilder::default().version(version_i32).build();
        self.docker.update_service(name, spec, options, None).await.map_err(InfraError::Docker)?;
        Ok(())
    }

    /// Update a Swarm service with optional registry credentials.
    #[instrument(skip_all)]
    pub async fn update_service_with_auth(
        &self,
        name: &str,
        spec: ServiceSpec,
        version: u64,
        auth: Option<bollard::auth::DockerCredentials>,
    ) -> Result<(), InfraError> {
        let version_i32: i32 = version
            .try_into()
            .map_err(|_| InfraError::OperationFailed("Service version too large for i32".into()))?;
        let options = UpdateServiceOptionsBuilder::default().version(version_i32).build();
        self.docker.update_service(name, spec, options, auth).await.map_err(InfraError::Docker)?;
        Ok(())
    }

    /// Remove a Swarm service.
    #[instrument(skip(self))]
    pub async fn remove_service(&self, name: &str) -> Result<(), InfraError> {
        self.docker.delete_service(name).await.map_err(InfraError::Docker)
    }

    /// Scale a Swarm service to the given number of replicas, without
    /// registry credentials for its nodes; [`Self::scale_service_with_auth`]
    /// gives them (DCK-022).
    ///
    /// Fetches the current service spec and version index, updates the replica
    /// count, and applies the change.
    #[instrument(skip(self))]
    pub async fn scale_service(&self, name: &str, replicas: u64) -> Result<(), InfraError> {
        let service = self.inspect_service(name).await?;
        let version = service.version.and_then(|v| v.index).ok_or_else(|| {
            InfraError::OperationFailed(format!("Service '{name}' has no version index"))
        })?;

        let mut spec: ServiceSpec = service
            .spec
            .ok_or_else(|| InfraError::OperationFailed(format!("Service '{name}' has no spec")))?;

        spec.mode = Some(ServiceSpecMode {
            replicated: Some(ServiceSpecModeReplicated { replicas: Some(replicas as i64) }),
            ..Default::default()
        });

        self.update_service(name, spec, version).await
    }

    /// Scale a Swarm service to the given number of replicas, giving its
    /// nodes `auth` to pull the image with (DCK-022).
    ///
    /// Fetches the current service spec and version index, updates the replica
    /// count, and applies the change with `auth`, so that a node which lacks
    /// the image pulls it with the credentials of its registry.
    ///
    /// This stands beside [`Self::scale_service`] with its own body, as
    /// [`Self::update_service_with_auth`] does: the future of that one is
    /// inlined into callers that sit just under the size `clippy::large_futures`
    /// allows, and a wrapper would carry the credentials into each of them.
    #[instrument(skip(self, auth))]
    pub async fn scale_service_with_auth(
        &self,
        name: &str,
        replicas: u64,
        auth: Option<bollard::auth::DockerCredentials>,
    ) -> Result<(), InfraError> {
        let service = self.inspect_service(name).await?;
        let version = service.version.and_then(|v| v.index).ok_or_else(|| {
            InfraError::OperationFailed(format!("Service '{name}' has no version index"))
        })?;

        let mut spec: ServiceSpec = service
            .spec
            .ok_or_else(|| InfraError::OperationFailed(format!("Service '{name}' has no spec")))?;

        spec.mode = Some(ServiceSpecMode {
            replicated: Some(ServiceSpecModeReplicated { replicas: Some(replicas as i64) }),
            ..Default::default()
        });

        self.update_service_with_auth(name, spec, version, auth).await
    }

    /// Change a Swarm service from the spec it holds now, as `docker service
    /// update` does: `change` edits the spec of the `service` that was just
    /// inspected under the name `name`, and the result goes back under that
    /// service's version index, so an edit made in between is refused by
    /// Docker instead of overwritten.
    ///
    /// `auth` goes with the update (DCK-022): the credentials of the registry
    /// the image of the service comes from, so that a node which lacks the
    /// image pulls it, and `None` where a task cannot start from the change.
    pub async fn update_service_from<F>(
        &self,
        name: &str,
        service: &bollard::models::Service,
        auth: Option<bollard::auth::DockerCredentials>,
        change: F,
    ) -> Result<(), InfraError>
    where
        F: FnOnce(&mut ServiceSpec),
    {
        let version = service.version.as_ref().and_then(|v| v.index).ok_or_else(|| {
            InfraError::OperationFailed(format!("Service '{name}' has no version index"))
        })?;
        let mut spec: ServiceSpec = service
            .spec
            .clone()
            .ok_or_else(|| InfraError::OperationFailed(format!("Service '{name}' has no spec")))?;
        change(&mut spec);
        self.update_service_with_auth(name, spec, version, auth).await
    }

    /// List Swarm services, optionally filtered by label selectors.
    #[instrument(skip(self))]
    pub async fn list_services(
        &self,
        filter: Option<HashMap<String, Vec<String>>>,
    ) -> Result<Vec<bollard::models::Service>, InfraError> {
        let options = ListServicesOptions { filters: filter, status: None };
        self.docker.list_services(Some(options)).await.map_err(InfraError::Docker)
    }

    // ---------------------------------------------------------------------------
    // Image operations
    // ---------------------------------------------------------------------------

    /// Pull an image from a registry.
    ///
    /// Returns a stream of [`CreateImageInfo`] progress events.
    #[instrument(skip(self))]
    pub fn pull_image(
        &self,
        image: &str,
    ) -> impl Stream<Item = Result<bollard::models::CreateImageInfo, bollard::errors::Error>> {
        self.pull_image_with_auth(image, None)
    }

    /// Pull an image from a registry with optional authentication.
    ///
    /// Returns a stream of [`CreateImageInfo`] progress events.
    /// When `auth` is provided, it is used to authenticate against private registries.
    #[instrument(skip(self, auth))]
    pub fn pull_image_with_auth(
        &self,
        image: &str,
        auth: Option<bollard::auth::DockerCredentials>,
    ) -> impl Stream<Item = Result<bollard::models::CreateImageInfo, bollard::errors::Error>> {
        let options = CreateImageOptionsBuilder::default().from_image(image).build();
        self.docker.create_image(Some(options), None, auth)
    }

    /// Pull an image from a registry, consuming the entire stream.
    ///
    /// Blocks until the pull completes or an error occurs.
    #[instrument(skip(self))]
    pub async fn pull_image_blocking(&self, image: &str) -> Result<(), InfraError> {
        self.pull_image_blocking_with_auth(image, None).await
    }

    /// Pull an image from a registry with optional auth, consuming the entire stream.
    ///
    /// Blocks until the pull completes or an error occurs.
    #[instrument(skip(self, auth))]
    pub async fn pull_image_blocking_with_auth(
        &self,
        image: &str,
        auth: Option<bollard::auth::DockerCredentials>,
    ) -> Result<(), InfraError> {
        use futures_util::StreamExt;
        let mut stream = self.pull_image_with_auth(image, auth);
        while let Some(result) = stream.next().await {
            let info = result.map_err(InfraError::Docker)?;
            if let Some(detail) = info.error_detail {
                let message = detail.message.unwrap_or_else(|| "image pull failed".to_owned());
                return Err(InfraError::OperationFailed(message));
            }
        }
        Ok(())
    }

    /// Push an image to a registry with optional authentication.
    ///
    /// Returns a stream of push progress events.
    #[instrument(skip(self, auth))]
    pub fn push_image(
        &self,
        image: &str,
        auth: Option<bollard::auth::DockerCredentials>,
    ) -> impl Stream<Item = Result<bollard::models::PushImageInfo, bollard::errors::Error>> {
        use bollard::query_parameters::PushImageOptions;
        let last_slash = image.rfind('/').map_or(0, |i| i + 1);
        let (repo, tag) = image[last_slash..].find(':').map_or((image, None), |rel_colon| {
            let idx = last_slash + rel_colon;
            (&image[..idx], Some(image[idx + 1..].to_owned()))
        });
        let options = PushImageOptions { tag, platform: None };
        self.docker.push_image(repo, Some(options), auth)
    }

    /// Push an image to a registry with optional auth, consuming the entire stream.
    ///
    /// Blocks until the push completes or an error occurs.
    #[instrument(skip(self, auth))]
    pub async fn push_image_blocking(
        &self,
        image: &str,
        auth: Option<bollard::auth::DockerCredentials>,
    ) -> Result<(), InfraError> {
        use futures_util::StreamExt;
        let mut stream = self.push_image(image, auth);
        while let Some(result) = stream.next().await {
            let info = result.map_err(InfraError::Docker)?;
            if let Some(detail) = info.error_detail {
                let message = detail.message.unwrap_or_else(|| "image push failed".to_owned());
                return Err(InfraError::OperationFailed(message));
            }
        }
        Ok(())
    }

    /// Start an existing stopped container.
    #[instrument(skip(self))]
    pub async fn start_container_by_name(&self, name: &str) -> Result<(), InfraError> {
        self.docker.start_container(name, None).await.map_err(InfraError::Docker)
    }

    /// Give a container the restart policy `unless-stopped`, leaving it as it
    /// runs. Says whether the policy had to change.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] when the daemon cannot inspect or update it.
    #[instrument(skip(self))]
    pub async fn restart_unless_stopped(&self, name: &str) -> Result<bool, InfraError> {
        use bollard::models::{ContainerUpdateBody, RestartPolicy, RestartPolicyNameEnum};

        let policy = self
            .inspect_container(name)
            .await?
            .host_config
            .and_then(|host| host.restart_policy)
            .and_then(|policy| policy.name);
        if policy == Some(RestartPolicyNameEnum::UNLESS_STOPPED) {
            return Ok(false);
        }
        let update = ContainerUpdateBody {
            restart_policy: Some(RestartPolicy {
                name: Some(RestartPolicyNameEnum::UNLESS_STOPPED),
                maximum_retry_count: Some(0),
            }),
            ..Default::default()
        };
        self.docker.update_container(name, update).await.map_err(InfraError::Docker)?;
        Ok(true)
    }

    /// Build a Docker image from a build context directory.
    ///
    /// Creates a tar archive of `dockerfile_path`, then sends it to the Docker
    /// daemon with the given tag and build arguments.
    ///
    /// Returns a stream of [`BuildInfo`] progress events.
    #[instrument(skip(self, build_args))]
    pub fn build_image(
        &self,
        dockerfile_path: &str,
        tag: &str,
        build_args: HashMap<String, String>,
    ) -> impl Stream<Item = Result<bollard::models::BuildInfo, bollard::errors::Error>> {
        self.build_image_with_auth(dockerfile_path, tag, build_args, None)
    }

    /// Build a Docker image from a build context directory with optional registry auth.
    ///
    /// Creates a tar archive of `dockerfile_path`, then sends it to the Docker
    /// daemon with the given tag, build arguments, and optional auth config
    /// for pulling base images from private registries.
    ///
    /// Returns a stream of [`BuildInfo`] progress events.
    #[instrument(skip(self, build_args, auth))]
    pub fn build_image_with_auth(
        &self,
        dockerfile_path: &str,
        tag: &str,
        build_args: HashMap<String, String>,
        auth: Option<bollard::auth::DockerCredentials>,
    ) -> impl Stream<Item = Result<bollard::models::BuildInfo, bollard::errors::Error>> {
        let tar_data = build_tar_from_path(dockerfile_path);

        let options = BuildImageOptionsBuilder::default()
            .dockerfile("Dockerfile")
            .t(tag)
            .buildargs(&build_args)
            .rm(true)
            .build();

        let creds = auth.map(|c| {
            let addr = c.serveraddress.clone().unwrap_or_default();
            let mut map = HashMap::new();
            map.insert(addr, c);
            map
        });

        self.docker.build_image(options, creds, Some(body_full(tar_data.into())))
    }

    /// Tag an existing image with a new repository and optional tag.
    #[instrument(skip(self), fields(source = %source, repo = %repo, tag = ?tag))]
    pub async fn tag_image(
        &self,
        source: &str,
        repo: &str,
        tag: Option<&str>,
    ) -> Result<(), InfraError> {
        let options = bollard::query_parameters::TagImageOptions {
            repo: Some(repo.to_owned()),
            tag: tag.map(str::to_owned),
        };
        self.docker.tag_image(source, Some(options)).await.map_err(InfraError::Docker)
    }

    /// Remove an image from the local daemon.
    #[instrument(skip(self))]
    pub async fn remove_image(
        &self,
        name: &str,
    ) -> Result<Vec<bollard::models::ImageDeleteResponseItem>, InfraError> {
        self.docker
            .remove_image(name, None::<bollard::query_parameters::RemoveImageOptions>, None)
            .await
            .map_err(InfraError::Docker)
    }

    /// List images on the Docker daemon.
    #[instrument(skip(self))]
    pub async fn list_images(&self) -> Result<Vec<bollard::models::ImageSummary>, InfraError> {
        self.docker
            .list_images(None::<bollard::query_parameters::ListImagesOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    /// Inspect an image (config, layers, env) by reference.
    ///
    /// Maps to upstream `getImageConfig` (docker-image router).
    #[instrument(skip(self), fields(image = %image_ref))]
    pub async fn inspect_image(
        &self,
        image_ref: &str,
    ) -> Result<bollard::models::ImageInspect, InfraError> {
        self.docker.inspect_image(image_ref).await.map_err(InfraError::Docker)
    }

    /// The history of an image, as `docker image history` reads it: the
    /// layers that made it, the oldest last.
    #[instrument(skip(self), fields(image = %image_ref))]
    pub async fn image_history(
        &self,
        image_ref: &str,
    ) -> Result<Vec<bollard::models::HistoryResponseItem>, InfraError> {
        self.docker.image_history(image_ref).await.map_err(InfraError::Docker)
    }

    // ---------------------------------------------------------------------------
    // Network operations
    // ---------------------------------------------------------------------------

    /// Create a Docker network with the given name and driver.
    #[instrument(skip(self))]
    pub async fn create_network(
        &self,
        name: &str,
        driver: &str,
    ) -> Result<bollard::models::NetworkCreateResponse, InfraError> {
        let mut config = NetworkCreateRequest {
            name: name.to_string(),
            driver: Some(driver.to_string()),
            ..Default::default()
        };
        // Make overlay networks attachable for standalone containers
        if driver == "overlay" {
            config.attachable = Some(true);
        }
        self.docker.create_network(config).await.map_err(InfraError::Docker)
    }

    /// Ensure a Docker network exists with the requested driver and flags.
    ///
    /// Returns the Docker network ID if available (reusing an existing network
    /// idempotently). Overlay networks are always created `attachable: true` so
    /// the standalone reverse-proxy container can join them.
    #[instrument(skip(self))]
    pub async fn ensure_network(
        &self,
        name: &str,
        driver: &str,
        internal: bool,
        attachable: bool,
    ) -> Result<Option<String>, InfraError> {
        if let Ok(inspect) = self.inspect_network(name).await {
            return Ok(inspect.id);
        }
        let config = NetworkCreateRequest {
            name: name.to_owned(),
            driver: Some(driver.to_owned()),
            internal: internal.then_some(true),
            attachable: if driver == "overlay" || attachable { Some(true) } else { None },
            ..Default::default()
        };
        let created = self.docker.create_network(config).await.map_err(InfraError::Docker)?;
        Ok(Some(created.id))
    }

    /// Connect every running Oxploy reverse-proxy container (`oxploy-traefik`,
    /// `oxploy-caddy`) on this Docker host to `network` so apps deployed on
    /// that network remain reachable through the proxy (RUN-024).
    ///
    /// Idempotent and best-effort: skips already-connected or absent proxy
    /// containers (bring-your-own proxy mode per D-08) and returns the names
    /// of proxy containers verified or newly attached.
    #[instrument(skip(self))]
    pub async fn connect_proxy_containers_to_network(&self, network: &str) -> Vec<String> {
        const PROXY_CONTAINERS: &[&str] = &["oxploy-traefik", "oxploy-caddy"];

        if network.is_empty() || oxploy_domain::is_system_docker_network(network) {
            return Vec::new();
        }

        let mut attached = Vec::new();
        for &proxy_name in PROXY_CONTAINERS {
            let Ok(info) = self.inspect_container(proxy_name).await else {
                continue;
            };
            let already_connected = info
                .network_settings
                .as_ref()
                .and_then(|ns| ns.networks.as_ref())
                .is_some_and(|nets| nets.contains_key(network));
            if already_connected {
                attached.push(proxy_name.to_owned());
                continue;
            }
            let target_id = info.id.as_deref().unwrap_or(proxy_name);
            match self.connect_container_to_network(network, target_id, Vec::new()).await {
                Ok(()) => {
                    tracing::info!(
                        network = %network,
                        container = %proxy_name,
                        "connected reverse proxy container to network"
                    );
                    attached.push(proxy_name.to_owned());
                }
                Err(e) => {
                    tracing::warn!(
                        network = %network,
                        container = %proxy_name,
                        error = %e,
                        "failed to connect reverse proxy container to network"
                    );
                }
            }
        }
        attached
    }

    /// Disconnect every Oxploy reverse-proxy container (`oxploy-traefik`,
    /// `oxploy-caddy`) from `network` before removing the network (best-effort).
    #[instrument(skip(self))]
    pub async fn disconnect_proxy_containers_from_network(&self, network: &str) {
        const PROXY_CONTAINERS: &[&str] = &["oxploy-traefik", "oxploy-caddy"];

        if network.is_empty()
            || network == oxploy_domain::compose::OXPLOY_NETWORK
            || oxploy_domain::is_system_docker_network(network)
        {
            return;
        }

        for &proxy_name in PROXY_CONTAINERS {
            let Ok(info) = self.inspect_container(proxy_name).await else {
                continue;
            };
            let connected = info
                .network_settings
                .as_ref()
                .and_then(|ns| ns.networks.as_ref())
                .is_some_and(|nets| nets.contains_key(network));
            if !connected {
                continue;
            }
            let target_id = info.id.as_deref().unwrap_or(proxy_name);
            let req = bollard::models::NetworkDisconnectRequest {
                container: target_id.to_owned(),
                force: Some(false),
            };
            if let Err(e) = self.docker.disconnect_network(network, req).await {
                tracing::debug!(
                    network = %network,
                    container = %proxy_name,
                    error = %e,
                    "failed to disconnect proxy container from network"
                );
            }
        }
    }

    /// Remove a Docker network by name.
    #[instrument(skip(self))]
    pub async fn remove_network(&self, name: &str) -> Result<(), InfraError> {
        self.docker.remove_network(name).await.map_err(InfraError::Docker)
    }

    /// Remove every network no container is attached to, and return their names (DCK-011).
    #[instrument(skip(self))]
    pub async fn prune_networks(&self) -> Result<Vec<String>, InfraError> {
        self.docker
            .prune_networks(None::<bollard::query_parameters::PruneNetworksOptions>)
            .await
            .map(|pruned| pruned.networks_deleted.unwrap_or_default())
            .map_err(InfraError::Docker)
    }

    /// List Docker networks.
    #[instrument(skip(self))]
    pub async fn list_networks(&self) -> Result<Vec<bollard::models::Network>, InfraError> {
        self.docker
            .list_networks(None::<bollard::query_parameters::ListNetworksOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    // ---------------------------------------------------------------------------
    // Volume operations
    // ---------------------------------------------------------------------------

    /// Create a Docker volume with the given name.
    #[instrument(skip(self))]
    pub async fn create_volume(&self, name: &str) -> Result<bollard::models::Volume, InfraError> {
        let config = VolumeCreateRequest { name: Some(name.to_string()), ..Default::default() };
        self.docker.create_volume(config).await.map_err(InfraError::Docker)
    }

    /// Remove a Docker volume by name.
    #[instrument(skip(self))]
    pub async fn remove_volume(&self, name: &str) -> Result<(), InfraError> {
        self.docker
            .remove_volume(name, None::<bollard::query_parameters::RemoveVolumeOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    /// List Docker volumes.
    #[instrument(skip(self))]
    pub async fn list_volumes(&self) -> Result<bollard::models::VolumeListResponse, InfraError> {
        self.docker
            .list_volumes(None::<bollard::query_parameters::ListVolumesOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    // ---------------------------------------------------------------------------
    // Swarm cluster operations
    // ---------------------------------------------------------------------------

    /// Inspect the Docker system (returns system info including Swarm state).
    #[instrument(skip(self))]
    pub async fn inspect_system(&self) -> Result<bollard::models::SystemInfo, InfraError> {
        self.docker.info().await.map_err(InfraError::Docker)
    }

    /// Check if Docker Swarm is active on this host.
    #[instrument(skip(self))]
    pub async fn is_swarm_active(&self) -> Result<bool, InfraError> {
        let info = self.docker.info().await.map_err(InfraError::Docker)?;
        Ok(swarm_is_active(&info))
    }

    // ---------------------------------------------------------------------------
    // Cleanup / prune operations
    // ---------------------------------------------------------------------------

    /// Prune unused (dangling) images, excluding any image explicitly labeled as
    /// a retained rollback image.
    #[instrument(skip(self))]
    pub async fn prune_images(&self) -> Result<bollard::models::ImagePruneResponse, InfraError> {
        let mut filters = HashMap::new();
        filters.insert(
            "label!".to_owned(),
            vec![format!("{}=true", oxploy_domain::rollback::ROLLBACK_IMAGE_LABEL)],
        );
        let options = bollard::query_parameters::PruneImagesOptions { filters: Some(filters) };
        self.docker.prune_images(Some(options)).await.map_err(InfraError::Docker)
    }

    /// Prune stopped containers.
    #[instrument(skip(self))]
    pub async fn prune_containers(
        &self,
    ) -> Result<bollard::models::ContainerPruneResponse, InfraError> {
        self.docker
            .prune_containers(None::<bollard::query_parameters::PruneContainersOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    /// Prune unused volumes.
    #[instrument(skip(self))]
    pub async fn prune_volumes(&self) -> Result<bollard::models::VolumePruneResponse, InfraError> {
        self.docker
            .prune_volumes(None::<bollard::query_parameters::PruneVolumesOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    /// Prune the build cache.
    #[instrument(skip(self))]
    pub async fn prune_build_cache(
        &self,
    ) -> Result<bollard::models::BuildPruneResponse, InfraError> {
        self.docker
            .prune_build(None::<bollard::query_parameters::PruneBuildOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    /// Prune the build cache of the daemon's own builder, as `docker buildx
    /// prune` does there: with `all`, every type of cache goes, not only the
    /// records nothing refers to; `reserved_space` bytes of it stay where
    /// given.
    #[instrument(skip(self))]
    pub async fn prune_build_cache_with(
        &self,
        all: bool,
        reserved_space_bytes: Option<i64>,
    ) -> Result<bollard::models::BuildPruneResponse, InfraError> {
        let mut options = bollard::query_parameters::PruneBuildOptionsBuilder::default().all(all);
        if let Some(reserved) = reserved_space_bytes {
            options = options.reserved_space(reserved);
        }
        self.docker.prune_build(Some(options.build())).await.map_err(InfraError::Docker)
    }

    /// Initialize Docker Swarm on this host.
    ///
    /// `advertise_addr` is the address other nodes use to reach this one.
    /// With `None`, the daemon chooses, and it returns an error naming the
    /// problem if the host has several addresses to choose from.
    #[instrument(skip(self))]
    pub async fn init_swarm(&self, advertise_addr: Option<&str>) -> Result<String, InfraError> {
        let request = bollard::models::SwarmInitRequest {
            listen_addr: Some("0.0.0.0:2377".to_string()),
            advertise_addr: advertise_addr.map(str::to_owned),
            force_new_cluster: Some(false),
            ..Default::default()
        };

        let node_id = self.docker.init_swarm(request).await.map_err(InfraError::Docker)?;

        tracing::info!(node_id = %node_id, "initialized Docker Swarm");
        Ok(node_id)
    }

    /// Join a Docker Swarm cluster.
    #[instrument(skip_all, fields(remote_address = %remote_address))]
    pub async fn join_swarm(
        &self,
        remote_address: &str,
        join_token: &str,
    ) -> Result<(), InfraError> {
        use bollard::models::SwarmJoinRequest;

        let config = SwarmJoinRequest {
            listen_addr: Some("0.0.0.0:2377".to_string()),
            remote_addrs: Some(vec![remote_address.to_string()]),
            join_token: Some(join_token.to_string()),
            advertise_addr: None,
            data_path_addr: None,
        };

        self.docker.join_swarm(config).await.map_err(InfraError::Docker)?;

        tracing::info!(remote_address, "joined Docker Swarm");
        Ok(())
    }

    /// Leave the Docker Swarm cluster.
    ///
    /// If `force` is true, the node leaves even if it is a manager.
    #[instrument(skip(self))]
    pub async fn leave_swarm(&self, force: bool) -> Result<(), InfraError> {
        use bollard::query_parameters::LeaveSwarmOptionsBuilder;

        let options = LeaveSwarmOptionsBuilder::default().force(force).build();

        self.docker.leave_swarm(Some(options)).await.map_err(InfraError::Docker)?;

        tracing::info!(force, "left Docker Swarm");
        Ok(())
    }

    /// List Docker Swarm nodes.
    #[instrument(skip(self))]
    pub async fn list_nodes(&self) -> Result<Vec<bollard::models::Node>, InfraError> {
        self.docker
            .list_nodes(None::<bollard::query_parameters::ListNodesOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    /// Inspect a single Swarm node by ID.
    ///
    /// Maps to upstream cluster `getNodeInfo` (servers-monitoring task 8).
    #[instrument(skip(self))]
    pub async fn inspect_node(&self, node_id: &str) -> Result<bollard::models::Node, InfraError> {
        self.docker.inspect_node(node_id).await.map_err(InfraError::Docker)
    }

    /// Remove a Swarm node from the cluster.
    ///
    /// Maps to upstream cluster remove node — servers-monitoring task 7.
    #[instrument(skip(self), fields(node_id = %node_id))]
    pub async fn remove_node(&self, node_id: &str, force: bool) -> Result<(), InfraError> {
        let options =
            bollard::query_parameters::DeleteNodeOptionsBuilder::default().force(force).build();
        self.docker.delete_node(node_id, Some(options)).await.map_err(InfraError::Docker)
    }

    /// Fetch Swarm join tokens (worker + manager) from the local swarm.
    ///
    /// Maps to upstream cluster join-token procedures — task 7.
    #[instrument(skip(self))]
    pub async fn swarm_join_tokens(&self) -> Result<(String, String), InfraError> {
        let swarm = self.docker.inspect_swarm().await.map_err(InfraError::Docker)?;
        let tokens = swarm.join_tokens.ok_or_else(|| {
            InfraError::OperationFailed("swarm inspect returned no join tokens".into())
        })?;
        let worker = tokens.worker.filter(|t| !t.is_empty()).ok_or_else(|| {
            InfraError::OperationFailed("swarm inspect returned no worker token".into())
        })?;
        let manager = tokens.manager.filter(|t| !t.is_empty()).ok_or_else(|| {
            InfraError::OperationFailed("swarm inspect returned no manager token".into())
        })?;
        Ok((worker, manager))
    }

    /// List swarm tasks (optionally filtered, e.g. by service or node).
    ///
    /// Maps to upstream swarm `getServices`/node-app inspection — task 8.
    #[instrument(skip(self))]
    pub async fn list_tasks(
        &self,
        filter: Option<HashMap<String, Vec<String>>>,
    ) -> Result<Vec<bollard::models::Task>, InfraError> {
        let options = bollard::query_parameters::ListTasksOptions { filters: filter };
        self.docker.list_tasks(Some(options)).await.map_err(InfraError::Docker)
    }

    /// Docker daemon version info (server health).
    ///
    /// Maps to upstream docker `getServerHealth`/version — task 9.
    #[instrument(skip(self))]
    pub async fn version(&self) -> Result<bollard::models::SystemVersion, InfraError> {
        self.docker.version().await.map_err(InfraError::Docker)
    }

    /// Total memory of the host the daemon runs on, in bytes, as the daemon
    /// reports it: `0` when it reports none.
    #[instrument(skip(self))]
    pub async fn host_memory_bytes(&self) -> Result<u64, InfraError> {
        self.docker
            .info()
            .await
            .map(|info| u64::try_from(info.mem_total.unwrap_or(0)).unwrap_or(0))
            .map_err(InfraError::Docker)
    }

    /// Collect a bounded window of Docker daemon events.
    ///
    /// Maps to upstream docker `getEvents` (tRPC subscription). Oxploy has a
    /// fixed six-endpoint WebSocket surface (CLAUDE.md invariant), so events
    /// are exposed as a polled, bounded collection instead of a new WS
    /// endpoint: historical events from the last `since_secs` seconds,
    /// capped at `limit`. The `until` bound makes the daemon-side stream
    /// terminate on its own.
    #[instrument(skip(self), fields(since_secs, limit))]
    pub async fn recent_events(
        &self,
        since_secs: u64,
        limit: usize,
        hide_health_checks: bool,
    ) -> Result<Vec<bollard::models::EventMessage>, InfraError> {
        use futures_util::StreamExt;

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        let since = now.saturating_sub(since_secs);
        let options = bollard::query_parameters::EventsOptionsBuilder::default()
            .since(&since.to_string())
            .until(&now.to_string())
            .build();
        let mut stream = self.docker.events(Some(options));
        let mut events = Vec::new();
        while let Some(item) = stream.next().await {
            match item {
                Ok(event) if hide_health_checks && is_health_check_event(&event) => {}
                Ok(event) => {
                    if events.len() < limit {
                        events.push(event);
                    }
                    if events.len() >= limit {
                        break;
                    }
                }
                Err(e) => {
                    return Err(InfraError::OperationFailed(format!(
                        "docker events stream failed: {e}"
                    )));
                }
            }
        }
        Ok(events)
    }

    /// Inspect a Docker network by name or ID.
    ///
    /// Maps to upstream network router inspect/sync — task 12.
    #[instrument(skip(self))]
    pub async fn inspect_network(
        &self,
        name: &str,
    ) -> Result<bollard::models::NetworkInspect, InfraError> {
        self.docker.inspect_network(name, None).await.map_err(InfraError::Docker)
    }

    /// Create a Docker network with full driver/IPAM options.
    ///
    /// Maps to upstream network router create — task 12.
    #[instrument(skip_all)]
    pub async fn create_network_full(
        &self,
        config: NetworkCreateRequest,
    ) -> Result<bollard::models::NetworkCreateResponse, InfraError> {
        self.docker.create_network(config).await.map_err(InfraError::Docker)
    }

    /// Inspect a Docker volume by name (config: driver, options, labels).
    ///
    /// Maps to upstream docker-volume `getConfig` — task 10.
    #[instrument(skip(self))]
    pub async fn inspect_volume(&self, name: &str) -> Result<bollard::models::Volume, InfraError> {
        self.docker.inspect_volume(name).await.map_err(InfraError::Docker)
    }
}

/// Whether a Docker error says the resource already exists (HTTP 409).
#[must_use]
pub const fn is_conflict(err: &InfraError) -> bool {
    matches!(
        err,
        InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 409,
            ..
        })
    )
}

/// Whether this daemon's node is an active member of a Swarm.
fn swarm_is_active(info: &bollard::models::SystemInfo) -> bool {
    matches!(
        info.swarm.as_ref().and_then(|s| s.local_node_state.as_ref()),
        Some(bollard::models::LocalNodeState::ACTIVE)
    )
}

/// Build a tar archive from a filesystem path for use as a Docker build context.
///
/// Recursively archives the directory contents. If the path points to a file,
/// archives the parent directory.
fn build_tar_from_path(dockerfile_path: &str) -> Vec<u8> {
    let path = Path::new(dockerfile_path);
    let base = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| path.to_path_buf())
    };

    let mut archive = Vec::new();
    {
        let mut tar = tar::Builder::new(&mut archive);
        if let Err(e) = walk_dir_into_tar(&base, &mut tar) {
            tracing::warn!(path = %dockerfile_path, error = %e, "failed to archive build context");
        }
        let _ = tar.finish();
    }
    archive
}

/// Recursively walk a directory and append its contents to a tar archive.
fn walk_dir_into_tar<W: std::io::Write>(
    dir: &Path,
    tar: &mut tar::Builder<W>,
) -> Result<(), std::io::Error> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = path
            .strip_prefix(dir)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;

        if path.is_dir() {
            tar.append_dir(name, &path)?;
            walk_dir_into_tar(&path, tar)?;
        } else {
            let mut file = std::fs::File::open(&path)?;
            tar.append_file(name, &mut file)?;
        }
    }
    Ok(())
}

/// Result of executing a command inside a container.
#[derive(Debug, Clone)]
pub struct ExecResult {
    /// Captured stdout.
    pub stdout: String,
    /// Captured stderr.
    pub stderr: String,
    /// Process exit code (-1 if unknown).
    pub exit_code: i64,
}

/// Raw output of executing a command inside a container.
#[derive(Debug, Clone)]
pub struct ExecOutput {
    /// Captured stdout bytes.
    pub stdout: Vec<u8>,
    /// Captured stderr text.
    pub stderr: String,
    /// Process exit code (-1 if unknown).
    pub exit_code: i64,
}

/// One streamed chunk from a container exec or helper container.
#[derive(Debug, Clone)]
pub enum ExecChunk {
    /// Raw stdout bytes.
    Stdout(Vec<u8>),
    /// Lossy-decoded stderr text.
    Stderr(String),
}

/// Streaming handle for an attached container exec.
pub struct AttachedExec {
    docker: DockerClient,
    exec_id: String,
    output: std::pin::Pin<Box<dyn Stream<Item = Result<LogOutput, bollard::errors::Error>> + Send>>,
}

impl std::fmt::Debug for AttachedExec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachedExec").field("exec_id", &self.exec_id).finish_non_exhaustive()
    }
}

impl AttachedExec {
    /// Read the next stdout or stderr chunk, or `None` when the stream ends.
    pub async fn next_chunk(&mut self) -> Result<Option<ExecChunk>, InfraError> {
        use futures_util::StreamExt;
        while let Some(item) = self.output.next().await {
            match item.map_err(InfraError::Docker)? {
                LogOutput::StdOut { message } | LogOutput::Console { message } => {
                    return Ok(Some(ExecChunk::Stdout(message.to_vec())));
                }
                LogOutput::StdErr { message } => {
                    return Ok(Some(ExecChunk::Stderr(
                        String::from_utf8_lossy(&message).into_owned(),
                    )));
                }
                LogOutput::StdIn { .. } => {}
            }
        }
        Ok(None)
    }

    /// Wait for the exec to finish and return its exit code.
    pub async fn finish(self) -> Result<i64, InfraError> {
        self.docker.exec_exit_code(&self.exec_id).await
    }

    /// The exit code of the exec once its output ended, leaving the handle
    /// that can end it ([`DockerClient::stop_tagged_exec`]).
    ///
    /// The future owns what it needs and borrows nothing of the handle, so
    /// the handle can be held through it by a future that must be `Send`.
    pub fn exit_code(&self) -> impl Future<Output = Result<i64, InfraError>> + Send + 'static {
        let docker = self.docker.clone();
        let exec_id = self.exec_id.clone();
        async move { docker.exec_exit_code(&exec_id).await }
    }

    /// The id the daemon gave the exec.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.exec_id
    }
}

/// Streaming handle for an attached short-lived helper container.
pub struct AttachedContainer {
    docker: DockerClient,
    container_id: String,
    output: std::pin::Pin<Box<dyn Stream<Item = Result<LogOutput, bollard::errors::Error>> + Send>>,
}

impl std::fmt::Debug for AttachedContainer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AttachedContainer")
            .field("container_id", &self.container_id)
            .finish_non_exhaustive()
    }
}

impl AttachedContainer {
    /// Read the next stdout or stderr chunk, or `None` when the stream ends.
    pub async fn next_chunk(&mut self) -> Result<Option<ExecChunk>, InfraError> {
        use futures_util::StreamExt;
        while let Some(item) = self.output.next().await {
            match item.map_err(InfraError::Docker)? {
                LogOutput::StdOut { message } | LogOutput::Console { message } => {
                    return Ok(Some(ExecChunk::Stdout(message.to_vec())));
                }
                LogOutput::StdErr { message } => {
                    return Ok(Some(ExecChunk::Stderr(
                        String::from_utf8_lossy(&message).into_owned(),
                    )));
                }
                LogOutput::StdIn { .. } => {}
            }
        }
        Ok(None)
    }

    /// Wait for the helper container to exit, remove it, and return its exit code.
    pub async fn finish(self) -> Result<i64, InfraError> {
        let exit = self.docker.wait_container_exit_code(&self.container_id).await;
        let _ = self.docker.remove_container(&self.container_id, true).await;
        exit
    }

    /// Force-remove the helper container without waiting (for early aborts).
    pub async fn cleanup(self) {
        let _ = self.docker.remove_container(&self.container_id, true).await;
    }
}

fn is_health_check_event(event: &bollard::models::EventMessage) -> bool {
    event
        .action
        .as_deref()
        .is_some_and(|action| action.starts_with("exec_") || action.starts_with("health_status"))
}

#[cfg(test)]
mod tests {
    use bollard::models::{LocalNodeState, SwarmInfo, SystemInfo};

    fn info_with_state(state: Option<LocalNodeState>) -> SystemInfo {
        SystemInfo {
            swarm: Some(SwarmInfo { local_node_state: state, ..Default::default() }),
            ..Default::default()
        }
    }

    #[test]
    fn is_conflict_only_matches_http_409() {
        let with_status = |status_code| {
            crate::error::InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
                status_code,
                message: "x".to_owned(),
            })
        };
        assert!(super::is_conflict(&with_status(409)));
        assert!(!super::is_conflict(&with_status(500)));
        assert!(!super::is_conflict(&with_status(403)));
    }

    /// Regression (P00.S09): an `inactive` node reported Swarm as active, so
    /// `oxploy setup` never initialized it and every deploy failed.
    #[test]
    fn swarm_is_active_only_for_the_active_state() {
        assert!(super::swarm_is_active(&info_with_state(Some(LocalNodeState::ACTIVE))));
        for state in [
            LocalNodeState::INACTIVE,
            LocalNodeState::PENDING,
            LocalNodeState::ERROR,
            LocalNodeState::LOCKED,
            LocalNodeState::EMPTY,
        ] {
            assert!(!super::swarm_is_active(&info_with_state(Some(state))), "{state:?}");
        }
        assert!(!super::swarm_is_active(&info_with_state(None)));
        assert!(!super::swarm_is_active(&SystemInfo::default()));
    }

    use super::*;

    #[test]
    fn container_name_matches_both_oxploy_forms_and_swarm_tasks() {
        assert!(super::container_name_matches("/oxploy-placed-r0", "oxploy-placed-r0"));
        assert!(super::container_name_matches("/oxploy-placed-r0", "placed-r0"));
        assert!(super::container_name_matches("/oxploy-web.1.abc", "web"));
        assert!(super::container_name_matches("/web", "oxploy-web"));
        assert!(!super::container_name_matches("/oxploy-pgplan17", "pgplan"));
        assert!(!super::container_name_matches("/other", "oxploy-placed-r0"));
    }

    #[test]
    fn exec_result_default_values() {
        let result = ExecResult { stdout: String::new(), stderr: String::new(), exit_code: 0 };
        assert_eq!(result.stdout, "");
        assert_eq!(result.stderr, "");
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn exec_result_with_output() {
        let result = ExecResult {
            stdout: "hello\n".to_string(),
            stderr: "warning\n".to_string(),
            exit_code: 1,
        };
        assert_eq!(result.stdout, "hello\n");
        assert_eq!(result.stderr, "warning\n");
        assert_eq!(result.exit_code, 1);
    }
}
