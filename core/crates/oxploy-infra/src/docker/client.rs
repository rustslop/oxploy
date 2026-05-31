//! Docker client wrapper using bollard 0.20.

#![allow(
    clippy::missing_errors_doc,
    clippy::redundant_closure,
    clippy::result_large_err,
    clippy::cast_possible_wrap,
    clippy::map_unwrap_or,
    clippy::needless_pass_by_value
)]

use std::collections::HashMap;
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

/// Wrapper around the bollard Docker client.
#[derive(Debug, Clone)]
pub struct DockerClient {
    docker: Docker,
}

impl DockerClient {
    /// Connect to Docker via a Unix socket at the given path.
    #[instrument(skip_all)]
    pub fn connect(socket_path: &str) -> Result<Self, InfraError> {
        let version = ClientVersion { major_version: 1, minor_version: 45 };
        let docker =
            Docker::connect_with_socket(socket_path, 120, &version).map_err(InfraError::Docker)?;
        Ok(Self { docker })
    }

    /// Connect using platform defaults (tries socket, then TCP).
    #[instrument]
    pub fn connect_defaults() -> Result<Self, InfraError> {
        let docker = Docker::connect_with_defaults().map_err(InfraError::Docker)?;
        Ok(Self { docker })
    }

    /// Get a reference to the underlying bollard Docker client.
    pub fn raw(&self) -> &Docker {
        &self.docker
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
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. Create a local TCP listener on an ephemeral port
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| InfraError::ssh_msg(format!("failed to bind local tunnel port: {e}")))?;
        let local_port = listener
            .local_addr()
            .map_err(|e| InfraError::ssh_msg(format!("failed to get local port: {e}")))?
            .port();

        let remote_host = remote_docker_host.to_owned();
        let remote_port = u32::from(remote_docker_port);

        // 2. Spawn a background task that accepts local connections and
        //    forwards each through an SSH direct-tcpip channel
        tokio::spawn(async move {
            loop {
                let Ok((mut local_stream, _addr)) = listener.accept().await else {
                    tracing::debug!("SSH tunnel listener closed");
                    break;
                };

                // Open a direct-tcpip channel through the SSH session
                let channel = ssh_client
                    .handle()
                    .channel_open_direct_tcpip(&remote_host, remote_port, "127.0.0.1", 0)
                    .await;

                match channel {
                    Ok(mut channel) => {
                        // Bidirectional copy between local TCP stream and SSH channel
                        tokio::spawn(async move {
                            let mut buf_local = vec![0u8; 8192];

                            loop {
                                tokio::select! {
                                    // Local -> Remote (SSH channel)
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
                                    // Remote (SSH channel) -> Local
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

                            let _ = channel.eof().await;
                            let _ = local_stream.shutdown().await;
                        });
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

        // 3. Connect bollard to the local forwarded port
        let version = ClientVersion { major_version: 1, minor_version: 45 };
        let addr = format!("127.0.0.1:{local_port}");
        let docker =
            Docker::connect_with_http(addr.as_str(), 120, &version).map_err(InfraError::Docker)?;

        Ok(Self { docker })
    }

    /// Ping the Docker daemon.
    #[instrument(skip(self))]
    pub async fn ping(&self) -> Result<String, InfraError> {
        let result = self.docker.ping().await.map_err(InfraError::Docker)?;
        Ok(result)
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
        let env_vec: Vec<String> = env.into_iter().map(|(k, v)| format!("{k}={v}")).collect();

        let port_bindings_map = if port_bindings.is_empty() {
            None
        } else {
            let mut map = HashMap::new();
            for (host_port, container_port, proto) in &port_bindings {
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

        let exposed_ports_vec = if port_bindings.is_empty() {
            None
        } else {
            let mut v = Vec::new();
            for (_host_port, container_port, proto) in &port_bindings {
                v.push(format!("{container_port}/{proto}"));
            }
            Some(v)
        };

        let restart = restart_policy.and_then(|p| match p {
            "always" => Some(bollard::service::RestartPolicyNameEnum::ALWAYS),
            "unless-stopped" => Some(bollard::service::RestartPolicyNameEnum::UNLESS_STOPPED),
            "on-failure" => Some(bollard::service::RestartPolicyNameEnum::ON_FAILURE),
            "no" => Some(bollard::service::RestartPolicyNameEnum::NO),
            _ => None,
        });

        let host_config = bollard::service::HostConfig {
            binds: if binds.is_empty() { None } else { Some(binds) },
            port_bindings: port_bindings_map,
            network_mode: network.map(|n| n.to_owned()),
            restart_policy: restart.map(|name| bollard::service::RestartPolicy {
                name: Some(name),
                maximum_retry_count: Some(0),
            }),
            ..Default::default()
        };

        let body = ContainerCreateBody {
            image: Some(image.to_string()),
            env: Some(env_vec),
            labels: Some(labels),
            exposed_ports: exposed_ports_vec,
            host_config: Some(host_config),
            cmd: if cmd.is_empty() { None } else { Some(cmd) },
            ..Default::default()
        };

        let options = CreateContainerOptionsBuilder::default().name(name).build();

        let result =
            self.docker.create_container(Some(options), body).await.map_err(InfraError::Docker)?;

        self.docker.start_container(&result.id, None).await.map_err(InfraError::Docker)?;

        Ok(result.id)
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
    #[instrument(skip(self))]
    pub async fn create_exec(
        &self,
        container_id: &str,
        cmd: &[&str],
    ) -> Result<String, InfraError> {
        let config = CreateExecOptions {
            attach_stdin: Some(true),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(true),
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

    /// Find a running container matching a Docker label filter.
    ///
    /// Returns the first matching container's ID, or `None` if no match.
    #[instrument(skip(self))]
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
    #[instrument(skip(self))]
    pub async fn exec_in_container(
        &self,
        container_id: &str,
        shell: &str,
        command: &str,
    ) -> Result<ExecResult, InfraError> {
        let exec_id = self.create_exec(container_id, &[shell, "-c", command]).await?;
        let result = self.docker.start_exec(&exec_id, None).await.map_err(InfraError::Docker)?;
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

    // ---------------------------------------------------------------------------
    // Swarm service operations
    // ---------------------------------------------------------------------------

    /// Deploy a Docker Swarm service.
    #[instrument(skip(self))]
    pub async fn create_service(
        &self,
        config: ServiceSpec,
    ) -> Result<bollard::models::ServiceCreateResponse, InfraError> {
        self.docker.create_service(config, None).await.map_err(InfraError::Docker)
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
    #[instrument(skip(self))]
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

    /// Remove a Swarm service.
    #[instrument(skip(self))]
    pub async fn remove_service(&self, name: &str) -> Result<(), InfraError> {
        self.docker.delete_service(name).await.map_err(InfraError::Docker)
    }

    /// Scale a Swarm service to the given number of replicas.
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
            result.map_err(InfraError::Docker)?;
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
        let options = PushImageOptions { tag: Some(image.to_string()), platform: None };
        self.docker.push_image(image, Some(options), auth)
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
            result.map_err(InfraError::Docker)?;
        }
        Ok(())
    }

    /// Start an existing stopped container.
    #[instrument(skip(self))]
    pub async fn start_container_by_name(&self, name: &str) -> Result<(), InfraError> {
        self.docker.start_container(name, None).await.map_err(InfraError::Docker)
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

    /// Create a Docker overlay network suitable for Swarm services.
    ///
    /// Overlay networks are always marked as attachable so standalone
    /// containers (not managed by Swarm) can also connect to them.
    /// Optional driver-specific options (e.g. MTU) can be passed via
    /// `driver_opts`.
    ///
    /// Maps to: `dokploy/packages/server/src/setup/setup.ts` -> `initializeNetwork`
    #[instrument(skip(self, driver_opts, labels))]
    pub async fn create_overlay_network(
        &self,
        name: &str,
        driver_opts: Option<HashMap<String, String>>,
        labels: Option<HashMap<String, String>>,
    ) -> Result<bollard::models::NetworkCreateResponse, InfraError> {
        let config = NetworkCreateRequest {
            name: name.to_string(),
            driver: Some("overlay".to_string()),
            attachable: Some(true),
            options: driver_opts,
            labels,
            ..Default::default()
        };
        self.docker.create_network(config).await.map_err(InfraError::Docker)
    }

    /// Remove a Docker network by name or ID.
    #[instrument(skip(self))]
    pub async fn remove_network(&self, name: &str) -> Result<(), InfraError> {
        self.docker.remove_network(name).await.map_err(InfraError::Docker)
    }

    /// List Docker networks (no filters).
    #[instrument(skip(self))]
    pub async fn list_networks(&self) -> Result<Vec<bollard::models::Network>, InfraError> {
        self.docker
            .list_networks(None::<bollard::query_parameters::ListNetworksOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    /// List Docker networks filtered by the given filter map.
    ///
    /// Filter keys follow Docker API conventions:
    /// - `"driver"` -- network driver (bridge, overlay, etc.)
    /// - `"name"` -- network name (partial match)
    /// - `"label"` -- label filter (`key` or `key=value`)
    /// - `"scope"` -- `local` or `swarm`
    /// - `"type"` -- `custom` or `builtin`
    #[instrument(skip(self, filters))]
    pub async fn list_networks_filtered(
        &self,
        filters: HashMap<String, Vec<String>>,
    ) -> Result<Vec<bollard::models::Network>, InfraError> {
        use bollard::query_parameters::ListNetworksOptionsBuilder;
        let options = ListNetworksOptionsBuilder::default().filters(&filters).build();
        self.docker.list_networks(Some(options)).await.map_err(InfraError::Docker)
    }

    /// Inspect a Docker network by name or ID.
    #[instrument(skip(self))]
    pub async fn inspect_network(
        &self,
        name: &str,
    ) -> Result<bollard::models::NetworkInspect, InfraError> {
        self.docker
            .inspect_network(name, None::<bollard::query_parameters::InspectNetworkOptions>)
            .await
            .map_err(InfraError::Docker)
    }

    /// Check whether a Docker network exists.
    #[instrument(skip(self))]
    pub async fn network_exists(&self, name: &str) -> Result<bool, InfraError> {
        match self.inspect_network(name).await {
            Ok(_) => Ok(true),
            Err(InfraError::Docker(e)) => {
                // bollard returns a DockerResponseError with 404 status
                let s = format!("{e}");
                if s.contains("404") || s.contains("not found") || s.contains("No such network") {
                    Ok(false)
                } else {
                    Err(InfraError::Docker(e))
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Connect a container to a network.
    ///
    /// Maps to: Docker API `POST /networks/{id}/connect`
    #[instrument(skip(self))]
    pub async fn connect_container_to_network(
        &self,
        network_name: &str,
        container_id: &str,
        aliases: Option<Vec<String>>,
        ipv4_address: Option<String>,
        ipv6_address: Option<String>,
    ) -> Result<(), InfraError> {
        let ipam_config = if ipv4_address.is_some() || ipv6_address.is_some() {
            Some(bollard::models::EndpointIpamConfig {
                ipv4_address,
                ipv6_address,
                ..Default::default()
            })
        } else {
            None
        };

        let endpoint_config = bollard::models::EndpointSettings {
            ipam_config,
            aliases,
            ..Default::default()
        };

        let config = bollard::models::NetworkConnectRequest {
            container: container_id.to_string(),
            endpoint_config: Some(endpoint_config),
        };

        self.docker.connect_network(network_name, config).await.map_err(InfraError::Docker)
    }

    /// Disconnect a container from a network.
    ///
    /// Maps to: Docker API `POST /networks/{id}/disconnect`
    #[instrument(skip(self))]
    pub async fn disconnect_container_from_network(
        &self,
        network_name: &str,
        container_id: &str,
        force: bool,
    ) -> Result<(), InfraError> {
        let config = bollard::models::NetworkDisconnectRequest {
            container: container_id.to_string(),
            force: Some(force),
        };

        self.docker.disconnect_network(network_name, config).await.map_err(InfraError::Docker)
    }

    /// Prune unused Docker networks.
    #[instrument(skip(self))]
    pub async fn prune_networks(
        &self,
    ) -> Result<bollard::models::NetworkPruneResponse, InfraError> {
        self.docker
            .prune_networks(None::<bollard::query_parameters::PruneNetworksOptions>)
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
        Ok(info.swarm.is_some()
            && info.swarm.as_ref().is_some_and(|s| s.local_node_state.is_some()))
    }

    // ---------------------------------------------------------------------------
    // Cleanup / prune operations
    // ---------------------------------------------------------------------------

    /// Prune unused images.
    #[instrument(skip(self))]
    pub async fn prune_images(&self) -> Result<bollard::models::ImagePruneResponse, InfraError> {
        self.docker
            .prune_images(None::<bollard::query_parameters::PruneImagesOptions>)
            .await
            .map_err(InfraError::Docker)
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

    /// Initialize Docker Swarm on this host.
    #[instrument(skip(self))]
    pub async fn init_swarm(&self) -> Result<String, InfraError> {
        // bollard's init_swarm takes an optional SwarmInitRequest
        // Use a simple default initialization
        let request = bollard::models::SwarmInitRequest {
            listen_addr: Some("0.0.0.0:2377".to_string()),
            advertise_addr: Some("127.0.0.1".to_string()),
            force_new_cluster: Some(false),
            ..Default::default()
        };

        let node_id = self.docker.init_swarm(request).await.map_err(InfraError::Docker)?;

        tracing::info!(node_id = %node_id, "initialized Docker Swarm");
        Ok(node_id)
    }

    /// Join a Docker Swarm cluster.
    #[instrument(skip(self), fields(remote_address = %remote_address))]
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

    // ---------------------------------------------------------------------------
    // Swarm node management (inspect, drain, activate, pause, remove, promote, demote)
    //
    // Maps to: dokploy/apps/dokploy/server/api/routers/cluster.ts -> removeWorker
    // ---------------------------------------------------------------------------

    /// Inspect a single Swarm node by ID or name.
    #[instrument(skip(self))]
    pub async fn inspect_node(
        &self,
        node_id: &str,
    ) -> Result<bollard::models::Node, InfraError> {
        self.docker.inspect_node(node_id).await.map_err(InfraError::Docker)
    }

    /// Inspect the Swarm cluster configuration (join tokens, etc.).
    #[instrument(skip(self))]
    pub async fn inspect_swarm(&self) -> Result<bollard::models::Swarm, InfraError> {
        self.docker.inspect_swarm().await.map_err(InfraError::Docker)
    }

    /// Get the Docker engine version.
    #[instrument(skip(self))]
    pub async fn docker_version(&self) -> Result<bollard::models::SystemVersion, InfraError> {
        self.docker.version().await.map_err(InfraError::Docker)
    }

    /// Generate the join command for adding a worker node to the cluster.
    ///
    /// Returns the full `docker swarm join` command and the Docker engine version
    /// that should be installed on the joining node for compatibility.
    ///
    /// Maps to: `dokploy/apps/dokploy/server/api/routers/cluster.ts` -> `addWorker`
    #[instrument(skip(self))]
    pub async fn get_worker_join_command(
        &self,
        manager_ip: &str,
    ) -> Result<JoinCommand, InfraError> {
        let swarm = self.inspect_swarm().await?;
        let version = self.docker_version().await?;

        let token = swarm
            .join_tokens
            .as_ref()
            .and_then(|t| t.worker.clone())
            .ok_or_else(|| {
                InfraError::OperationFailed("Worker join token not available".into())
            })?;

        let docker_version = version.version.unwrap_or_else(|| "latest".to_string());
        let command = format!("docker swarm join --token {token} {manager_ip}:2377");

        Ok(JoinCommand { command, version: docker_version })
    }

    /// Generate the join command for adding a manager node to the cluster.
    ///
    /// Returns the full `docker swarm join` command and the Docker engine version.
    ///
    /// Maps to: `dokploy/apps/dokploy/server/api/routers/cluster.ts` -> `addManager`
    #[instrument(skip(self))]
    pub async fn get_manager_join_command(
        &self,
        manager_ip: &str,
    ) -> Result<JoinCommand, InfraError> {
        let swarm = self.inspect_swarm().await?;
        let version = self.docker_version().await?;

        let token = swarm
            .join_tokens
            .as_ref()
            .and_then(|t| t.manager.clone())
            .ok_or_else(|| {
                InfraError::OperationFailed("Manager join token not available".into())
            })?;

        let docker_version = version.version.unwrap_or_else(|| "latest".to_string());
        let command = format!("docker swarm join --token {token} {manager_ip}:2377");

        Ok(JoinCommand { command, version: docker_version })
    }

    /// Update a Swarm node spec (availability, role, labels).
    #[instrument(skip(self))]
    pub async fn update_node_spec(
        &self,
        node_id: &str,
        spec: bollard::models::NodeSpec,
        version: i64,
    ) -> Result<(), InfraError> {
        use bollard::query_parameters::UpdateNodeOptionsBuilder;
        let options = UpdateNodeOptionsBuilder::default().version(version).build();
        self.docker.update_node(node_id, spec, options).await.map_err(InfraError::Docker)?;
        tracing::info!(node_id, version, "updated Swarm node spec");
        Ok(())
    }

    /// Drain a Swarm node (set availability to drain).
    /// Maps to: docker node update --availability drain <node_id>
    #[instrument(skip(self))]
    pub async fn drain_node(&self, node_id: &str) -> Result<(), InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node_version_i64(node_id, &node)?;
        let mut spec = node.spec.ok_or_else(|| {
            InfraError::OperationFailed(format!("node {node_id} has no spec"))
        })?;
        spec.availability = Some(bollard::models::NodeSpecAvailabilityEnum::DRAIN);
        self.update_node_spec(node_id, spec, version).await?;
        tracing::info!(node_id, "drained Swarm node");
        Ok(())
    }

    /// Activate a Swarm node (set availability to active).
    #[instrument(skip(self))]
    pub async fn activate_node(&self, node_id: &str) -> Result<(), InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node_version_i64(node_id, &node)?;
        let mut spec = node.spec.ok_or_else(|| {
            InfraError::OperationFailed(format!("node {node_id} has no spec"))
        })?;
        spec.availability = Some(bollard::models::NodeSpecAvailabilityEnum::ACTIVE);
        self.update_node_spec(node_id, spec, version).await?;
        tracing::info!(node_id, "activated Swarm node");
        Ok(())
    }

    /// Pause a Swarm node (set availability to pause).
    #[instrument(skip(self))]
    pub async fn pause_node(&self, node_id: &str) -> Result<(), InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node_version_i64(node_id, &node)?;
        let mut spec = node.spec.ok_or_else(|| {
            InfraError::OperationFailed(format!("node {node_id} has no spec"))
        })?;
        spec.availability = Some(bollard::models::NodeSpecAvailabilityEnum::PAUSE);
        self.update_node_spec(node_id, spec, version).await?;
        tracing::info!(node_id, "paused Swarm node");
        Ok(())
    }

    /// Remove a Swarm node from the cluster.
    /// Maps to: docker node rm [--force] <node_id>
    #[instrument(skip(self))]
    pub async fn remove_node(&self, node_id: &str, force: bool) -> Result<(), InfraError> {
        use bollard::query_parameters::DeleteNodeOptionsBuilder;
        let options = DeleteNodeOptionsBuilder::default().force(force).build();
        self.docker.delete_node(node_id, Some(options)).await.map_err(InfraError::Docker)?;
        tracing::info!(node_id, force, "removed Swarm node from cluster");
        Ok(())
    }

    /// Drain a node, then force-remove it (graceful removal).
    /// Maps to: dokploy cluster.ts -> removeWorker
    #[instrument(skip(self))]
    pub async fn drain_and_remove_node(&self, node_id: &str) -> Result<(), InfraError> {
        self.drain_node(node_id).await?;
        self.remove_node(node_id, true).await?;
        tracing::info!(node_id, "drained and removed Swarm node");
        Ok(())
    }

    /// Promote a Swarm worker node to manager.
    /// Maps to: docker node promote <node_id>
    #[instrument(skip(self))]
    pub async fn promote_node(&self, node_id: &str) -> Result<(), InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node_version_i64(node_id, &node)?;
        let mut spec = node.spec.ok_or_else(|| {
            InfraError::OperationFailed(format!("node {node_id} has no spec"))
        })?;
        spec.role = Some(bollard::models::NodeSpecRoleEnum::MANAGER);
        self.update_node_spec(node_id, spec, version).await?;
        tracing::info!(node_id, "promoted Swarm node to manager");
        Ok(())
    }

    /// Demote a Swarm manager node to worker.
    /// Maps to: docker node demote <node_id>
    #[instrument(skip(self))]
    pub async fn demote_node(&self, node_id: &str) -> Result<(), InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node_version_i64(node_id, &node)?;
        let mut spec = node.spec.ok_or_else(|| {
            InfraError::OperationFailed(format!("node {node_id} has no spec"))
        })?;
        spec.role = Some(bollard::models::NodeSpecRoleEnum::WORKER);
        self.update_node_spec(node_id, spec, version).await?;
        tracing::info!(node_id, "demoted Swarm node to worker");
        Ok(())
    }

    // ---------------------------------------------------------------------------
    // Swarm node label management
    // ---------------------------------------------------------------------------

    /// Get all labels currently set on a Swarm node.
    ///
    /// Returns a clone of the label map from the node spec. Returns an empty
    /// map if the node has no labels configured.
    ///
    /// Maps to: `docker node inspect <node_id>` (extracting `.Spec.Labels`)
    #[instrument(skip(self))]
    pub async fn get_node_labels(
        &self,
        node_id: &str,
    ) -> Result<HashMap<String, String>, InfraError> {
        let node = self.inspect_node(node_id).await?;
        let labels =
            node.spec.and_then(|s| s.labels).unwrap_or_default();
        Ok(labels)
    }

    /// Add or update a single label on a Swarm node.
    ///
    /// This is the equivalent of `docker node update --label-add <key>=<value> <node_id>`.
    /// Existing labels are preserved; only the specified key is added or updated.
    ///
    /// Maps to: `dokploy/packages/server/src/utils/gpu-setup.ts` -> `addGpuLabel`
    /// (which uses `docker node update --label-add gpu=true <nodeId>`)
    #[instrument(skip(self))]
    pub async fn add_node_label(
        &self,
        node_id: &str,
        key: &str,
        value: &str,
    ) -> Result<(), InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node_version_i64(node_id, &node)?;
        let mut spec = node.spec.ok_or_else(|| {
            InfraError::OperationFailed(format!("node {node_id} has no spec"))
        })?;

        let labels = spec.labels.get_or_insert_with(HashMap::new);
        labels.insert(key.to_string(), value.to_string());

        self.update_node_spec(node_id, spec, version).await?;

        tracing::info!(node_id, key, value, "added label to Swarm node");
        Ok(())
    }

    /// Remove a single label from a Swarm node.
    ///
    /// This is the equivalent of `docker node update --label-rm <key> <node_id>`.
    /// If the label does not exist, this is a no-op (the node spec is still
    /// updated with the current version to maintain consistency).
    #[instrument(skip(self))]
    pub async fn remove_node_label(
        &self,
        node_id: &str,
        key: &str,
    ) -> Result<(), InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node_version_i64(node_id, &node)?;
        let mut spec = node.spec.ok_or_else(|| {
            InfraError::OperationFailed(format!("node {node_id} has no spec"))
        })?;

        if let Some(labels) = &mut spec.labels {
            let removed = labels.remove(key).is_some();
            if !removed {
                tracing::debug!(node_id, key, "label not found on node, no-op");
            }
        }

        self.update_node_spec(node_id, spec, version).await?;

        tracing::info!(node_id, key, "removed label from Swarm node");
        Ok(())
    }

    /// Replace all labels on a Swarm node with the provided map.
    ///
    /// This fully replaces the existing label set. Pass an empty map to clear
    /// all labels. This is the equivalent of editing the node spec's Labels
    /// field directly.
    #[instrument(skip(self, labels))]
    pub async fn set_node_labels(
        &self,
        node_id: &str,
        labels: HashMap<String, String>,
    ) -> Result<(), InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node_version_i64(node_id, &node)?;
        let mut spec = node.spec.ok_or_else(|| {
            InfraError::OperationFailed(format!("node {node_id} has no spec"))
        })?;

        let count = labels.len();
        spec.labels = if labels.is_empty() { None } else { Some(labels) };

        self.update_node_spec(node_id, spec, version).await?;

        tracing::info!(node_id, count, "set labels on Swarm node");
        Ok(())
    }
}

/// Extract the version index from a node, converting u64 -> i64.
fn node_version_i64(node_id: &str, node: &bollard::models::Node) -> Result<i64, InfraError> {
    node.version
        .as_ref()
        .and_then(|v| v.index)
        .map(|v| v as i64)
        .ok_or_else(|| InfraError::OperationFailed(format!("node {node_id} has no version")))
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

/// A generated Docker Swarm join command.
///
/// Contains the full `docker swarm join` command string and the Docker engine
/// version that should be installed on the joining node for compatibility.
#[derive(Debug, Clone, serde::Serialize)]
pub struct JoinCommand {
    /// The full `docker swarm join --token <token> <ip>:2377` command.
    pub command: String,
    /// Docker engine version of the manager (for installing matching version on the new node).
    pub version: String,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_result_default_values() {
        let result = ExecResult { stdout: String::new(), stderr: String::new(), exit_code: 0 };
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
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

    // ---- Swarm node management tests ----

    #[test]
    fn node_spec_drain_availability() {
        let spec = bollard::models::NodeSpec {
            availability: Some(bollard::models::NodeSpecAvailabilityEnum::DRAIN),
            role: Some(bollard::models::NodeSpecRoleEnum::WORKER),
            name: None,
            labels: None,
        };
        assert_eq!(spec.availability, Some(bollard::models::NodeSpecAvailabilityEnum::DRAIN));
    }

    #[test]
    fn node_spec_active_availability() {
        let spec = bollard::models::NodeSpec {
            availability: Some(bollard::models::NodeSpecAvailabilityEnum::ACTIVE),
            role: Some(bollard::models::NodeSpecRoleEnum::WORKER),
            name: None,
            labels: None,
        };
        assert_eq!(spec.availability, Some(bollard::models::NodeSpecAvailabilityEnum::ACTIVE));
    }

    #[test]
    fn node_spec_pause_availability() {
        let spec = bollard::models::NodeSpec {
            availability: Some(bollard::models::NodeSpecAvailabilityEnum::PAUSE),
            role: Some(bollard::models::NodeSpecRoleEnum::WORKER),
            name: None,
            labels: None,
        };
        assert_eq!(spec.availability, Some(bollard::models::NodeSpecAvailabilityEnum::PAUSE));
    }

    #[test]
    fn node_spec_promote_to_manager() {
        let spec = bollard::models::NodeSpec {
            availability: Some(bollard::models::NodeSpecAvailabilityEnum::ACTIVE),
            role: Some(bollard::models::NodeSpecRoleEnum::MANAGER),
            name: None,
            labels: None,
        };
        assert_eq!(spec.role, Some(bollard::models::NodeSpecRoleEnum::MANAGER));
    }

    #[test]
    fn node_spec_demote_to_worker() {
        let spec = bollard::models::NodeSpec {
            availability: Some(bollard::models::NodeSpecAvailabilityEnum::ACTIVE),
            role: Some(bollard::models::NodeSpecRoleEnum::WORKER),
            name: None,
            labels: None,
        };
        assert_eq!(spec.role, Some(bollard::models::NodeSpecRoleEnum::WORKER));
    }

    #[test]
    fn node_spec_serialization_drain() {
        let spec = bollard::models::NodeSpec {
            availability: Some(bollard::models::NodeSpecAvailabilityEnum::DRAIN),
            role: Some(bollard::models::NodeSpecRoleEnum::WORKER),
            name: Some("worker-01".to_string()),
            labels: None,
        };
        let json = serde_json::to_string(&spec).expect("serialize");
        assert!(json.contains("drain"), "expected drain: {json}");
    }

    #[test]
    fn delete_node_options_default_not_force() {
        use bollard::query_parameters::DeleteNodeOptionsBuilder;
        let opts = DeleteNodeOptionsBuilder::default().build();
        assert!(!opts.force);
    }

    #[test]
    fn delete_node_options_force() {
        use bollard::query_parameters::DeleteNodeOptionsBuilder;
        let opts = DeleteNodeOptionsBuilder::default().force(true).build();
        assert!(opts.force);
    }

    #[test]
    fn update_node_options_version() {
        use bollard::query_parameters::UpdateNodeOptionsBuilder;
        let opts = UpdateNodeOptionsBuilder::default().version(42).build();
        assert_eq!(opts.version, 42);
    }

    #[test]
    fn node_version_i64_extracts_version() {
        let node = bollard::models::Node {
            id: Some("test-node".to_string()),
            version: Some(bollard::models::ObjectVersion { index: Some(7) }),
            ..Default::default()
        };
        let v = node_version_i64("test-node", &node).expect("version");
        assert_eq!(v, 7);
    }

    #[test]
    fn node_version_i64_returns_error_when_missing() {
        let node = bollard::models::Node {
            id: Some("test-node".to_string()),
            version: None,
            ..Default::default()
        };
        let result = node_version_i64("test-node", &node);
        assert!(result.is_err());
    }

    // ---- JoinCommand ----

    #[test]
    fn join_command_worker_serialize() {
        let cmd = JoinCommand {
            command: "docker swarm join --token SWMTKN-1-abc 10.0.0.1:2377".to_string(),
            version: "24.0.7".to_string(),
        };
        let json = serde_json::to_value(&cmd).expect("serialize");
        assert_eq!(
            json["command"],
            "docker swarm join --token SWMTKN-1-abc 10.0.0.1:2377"
        );
        assert_eq!(json["version"], "24.0.7");
    }

    #[test]
    fn join_command_manager_serialize() {
        let cmd = JoinCommand {
            command: "docker swarm join --token SWMTKN-1-mgr-xyz 192.168.1.10:2377".to_string(),
            version: "25.0.0".to_string(),
        };
        let json = serde_json::to_value(&cmd).expect("serialize");
        assert!(json["command"].as_str().unwrap().contains("SWMTKN-1-mgr-xyz"));
        assert_eq!(json["version"], "25.0.0");
    }
}
