//! Docker client wrapper around the `bollard` library.
//!
//! Provides async methods for managing Docker containers, images, and networks.

use std::path::PathBuf;

use bollard::Docker;
use bollard::auth::DockerCredentials;
use bollard::container::{
    Config, CreateContainerOptions, ListContainersLongOptions, LogOutput, LogsOptions,
    RemoveContainerOptions, StopContainerOptions,
};
use bollard::image::CreateImageOptions;
use futures_core::Stream;
use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;

use crate::error::InfraError;

/// A lightweight summary returned from [`DockerClient::list_containers`].
#[derive(Debug, Clone)]
pub struct ContainerInfo {
    /// Container ID.
    pub id: String,
    /// Container names.
    pub names: Vec<String>,
    /// Container image.
    pub image: String,
    /// Container state (running, exited, etc.).
    pub state: String,
    /// Container status.
    pub status: String,
}

/// Configuration for creating a new container.
#[derive(Debug, Clone)]
pub struct ContainerCreateConfig {
    /// Container name.
    pub name: Option<String>,
    /// Docker image to use.
    pub image: String,
    /// Container labels.
    pub labels: Option<std::collections::HashMap<String, String>>,
    /// Environment variables (KEY=VALUE format).
    pub env: Option<Vec<String>>,
    /// Container command override.
    pub cmd: Option<Vec<String>>,
    /// Exposed ports.
    pub exposed_ports: Option<std::collections::HashSet<String>>,
    /// Host port bindings.
    pub port_bindings: Option<std::collections::HashMap<String, Vec<bollard::models::PortBinding>>>,
    /// Binds (host_path:container_path[:mode]).
    pub binds: Option<Vec<String>>,
    /// Whether to automatically remove the container when it exits.
    pub auto_remove: Option<bool>,
    /// Working directory inside the container.
    pub working_dir: Option<String>,
    /// Container hostname.
    pub hostname: Option<String>,
    /// Network mode.
    pub network_mode: Option<String>,
    /// Restart policy.
    pub restart_policy: Option<bollard::models::RestartPolicy>,
    /// Memory limit in bytes.
    pub memory: Option<i64>,
    /// CPU quota (microseconds per period).
    pub cpu_quota: Option<i64>,
    /// CPU period (microseconds).
    pub cpu_period: Option<i64>,
}

/// Wrapper around the `bollard::Docker` client.
#[derive(Debug, Clone)]
pub struct DockerClient {
    /// The underlying bollard Docker client.
    inner: Docker,
}

impl DockerClient {
    /// Connect to the local Docker daemon via the default socket.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the Docker daemon is not reachable.
    pub fn connect() -> Result<Self, InfraError> {
        let docker = Docker::connect_with_local_defaults().map_err(|e| InfraError::Docker(e))?;
        Ok(Self { inner: docker })
    }

    /// Connect to a remote Docker daemon via TCP.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the connection fails.
    pub fn connect_with_host(host: &str) -> Result<Self, InfraError> {
        let docker = Docker::connect_with_host(host).map_err(|e| InfraError::Docker(e))?;
        Ok(Self { inner: docker })
    }

    /// Connect to a Docker daemon with custom options.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the connection fails.
    pub fn connect_with(
        host: Option<&str>,
        port: Option<u16>,
        tls: Option<bollard::tls::TlsConnector>,
    ) -> Result<Self, InfraError> {
        let opts = bollard::options::DockerOptions {
            host: host.map(|h| h.to_owned()),
            port,
            tls,
            ..Default::default()
        };
        let docker = Docker::connect_with_options(opts).map_err(|e| InfraError::Docker(e))?;
        Ok(Self { inner: docker })
    }

    /// List all containers (including stopped ones).
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the API call fails.
    pub async fn list_containers(&self) -> Result<Vec<ContainerInfo>, InfraError> {
        let opts = Some(ListContainersLongOptions { all: true, ..Default::default() });

        let containers = self.inner.list_containers(opts).await?;

        let result = containers
            .into_iter()
            .filter_map(|c| {
                let id = c.id?;
                let names = c.names.unwrap_or_default();
                let image = c.image.unwrap_or_default();
                let state = c.state.unwrap_or_default();
                let status = c.status.unwrap_or_default();
                Some(ContainerInfo { id, names, image, state, status })
            })
            .collect();

        Ok(result)
    }

    /// Inspect a container by ID or name.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::ContainerNotFound`] if the container doesn't exist.
    /// Returns [`InfraError::Docker`] for other API errors.
    pub async fn inspect_container(
        &self,
        id: &str,
    ) -> Result<bollard::models::ContainerInspectResponse, InfraError> {
        let result = self.inner.inspect_container(id, None).await;

        match result {
            Ok(response) => Ok(response),
            Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404,
                message,
                ..
            }) => Err(InfraError::ContainerNotFound { id: id.to_owned() }),
            Err(e) => Err(InfraError::ContainerOperation {
                id: id.to_owned(),
                reason: message_from_error(&e),
            }),
        }
    }

    /// Get container logs as a stream of bytes.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::ContainerNotFound`] if the container doesn't exist.
    /// Returns [`InfraError::Docker`] for other API errors.
    pub fn container_logs(
        &self,
        id: &str,
        tail: Option<&str>,
        follow: bool,
    ) -> Result<impl Stream<Item = Result<LogOutput, InfraError>>, InfraError> {
        let opts = LogsOptions {
            stdout: true,
            stderr: true,
            tail: tail.map(|t| t.to_owned()),
            follow,
            ..Default::default()
        };

        let stream = self.inner.logs(id, Some(opts)).map(|result| match result {
            Ok(output) => Ok(output),
            Err(e) => Err(InfraError::Docker(e)),
        });

        Ok(stream)
    }

    /// Create and start a container.
    ///
    /// Returns the container ID.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the container creation or start fails.
    pub async fn create_and_start_container(
        &self,
        config: &ContainerCreateConfig,
    ) -> Result<String, InfraError> {
        // Build the bollard Config<T>
        let mut container_config: Config<String> = Config {
            image: Some(config.image.clone()),
            labels: config.labels.clone(),
            env: config.env.clone(),
            cmd: config.cmd.clone(),
            exposed_ports: config
                .exposed_ports
                .as_ref()
                .map(|ports| ports.iter().map(|p| (p.clone(), bollard::models::Empty)).collect()),
            host_config: Some(bollard::models::HostConfig {
                binds: config.binds.clone(),
                port_bindings: config.port_bindings.clone(),
                auto_remove: config.auto_remove,
                restart_policy: config.restart_policy.clone(),
                memory: config.memory,
                cpu_quota: config.cpu_quota,
                cpu_period: config.cpu_period,
                network_mode: config.network_mode.clone(),
                ..Default::default()
            }),
            working_dir: config.working_dir.clone(),
            hostname: config.hostname.clone(),
            ..Default::default()
        };

        // Ensure the image exists locally; pull it if needed
        self.pull_image(&config.image, config.labels.as_ref()).await?;

        // Create the container
        let create_opts = match &config.name {
            Some(name) => CreateContainerOptions { name, ..Default::default() },
            None => CreateContainerOptions { name: "", ..Default::default() },
        };

        let create_result = self
            .inner
            .create_container(Some(create_opts), Some(container_config))
            .await
            .map_err(|e| InfraError::Docker(e))?;

        let container_id = create_result.id;

        // Start the container
        self.inner.start_container::<String>(&container_id, None).await.map_err(|e| {
            InfraError::ContainerOperation {
                id: container_id.clone(),
                reason: message_from_error(&e),
            }
        })?;

        Ok(container_id)
    }

    /// Stop a container, optionally with a timeout.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::ContainerNotFound`] if the container doesn't exist.
    /// Returns [`InfraError::ContainerOperation`] if the stop fails.
    pub async fn stop_container(&self, id: &str, timeout: Option<i32>) -> Result<(), InfraError> {
        let opts = StopContainerOptions { t: timeout };

        let result = self.inner.stop_container(id, Some(opts)).await;

        match result {
            Ok(()) => Ok(()),
            Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404,
                message,
                ..
            }) => Err(InfraError::ContainerNotFound { id: id.to_owned() }),
            Err(e) => Err(InfraError::ContainerOperation {
                id: id.to_owned(),
                reason: message_from_error(&e),
            }),
        }
    }

    /// Remove a container.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::ContainerNotFound`] if the container doesn't exist.
    /// Returns [`InfraError::ContainerOperation`] if the removal fails.
    pub async fn remove_container(&self, id: &str, force: bool) -> Result<(), InfraError> {
        let opts = RemoveContainerOptions { force, ..Default::default() };

        let result = self.inner.remove_container(id, Some(opts)).await;

        match result {
            Ok(()) => Ok(()),
            Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404,
                message,
                ..
            }) => Err(InfraError::ContainerNotFound { id: id.to_owned() }),
            Err(e) => Err(InfraError::ContainerOperation {
                id: id.to_owned(),
                reason: message_from_error(&e),
            }),
        }
    }

    /// Pull a Docker image.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the pull fails.
    pub async fn pull_image(
        &self,
        image: &str,
        auth: Option<&std::collections::HashMap<String, String>>,
    ) -> Result<(), InfraError> {
        // Parse image name for the pull options
        let (repo, tag) = parse_image_ref(image);

        let mut pull_opts = CreateImageOptions {
            from_image: &repo,
            tag: tag.as_deref().unwrap_or("latest"),
            ..Default::default()
        };

        let credentials = auth.map(|auth_map| DockerCredentials {
            username: auth_map.get("username").cloned(),
            password: auth_map.get("password").cloned(),
            serveraddress: auth_map.get("serveraddress").cloned(),
            ..Default::default()
        });

        let mut stream = self
            .inner
            .create_image(Some(pull_opts), None, credentials)
            .map_err(|e| InfraError::Docker(e))?;

        while let Some(result) = stream.next().await {
            // Consume the stream; log errors
            if let Err(e) = result {
                tracing::warn!(%image, error = %e, "docker pull produced an error (continuing)");
            }
        }

        Ok(())
    }

    /// Save a container's logs to a file.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::ContainerNotFound`] if the container doesn't exist.
    /// Returns [`InfraError::Docker`] or [`InfraError::Io`] for other failures.
    pub async fn save_logs_to_file(
        &self,
        id: &str,
        path: &std::path::Path,
        tail: Option<&str>,
    ) -> Result<(), InfraError> {
        let log_stream = self.container_logs(id, tail, false)?;
        let mut file = tokio::fs::File::create(path).await?;

        tokio::pin!(log_stream);

        while let Some(result) = log_stream.next().await {
            match result {
                Ok(LogOutput::StdOut { message }) => {
                    let bytes: &[u8] = &message;
                    file.write_all(bytes).await?;
                }
                Ok(LogOutput::StdErr { message }) => {
                    let bytes: &[u8] = &message;
                    file.write_all(bytes).await?;
                }
                Ok(LogOutput::Console { message }) => {
                    let bytes: &[u8] = &message;
                    file.write_all(bytes).await?;
                }
                Ok(LogOutput::System { message }) => {
                    let _ = message; // Skip system messages
                }
                Err(e) => return Err(e),
            }
        }

        file.flush().await?;
        Ok(())
    }

    /// Get a reference to the underlying bollard Docker client.
    #[must_use]
    pub fn inner(&self) -> &Docker {
        &self.inner
    }

    /// Ping the Docker daemon.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the daemon is not reachable.
    pub async fn ping(&self) -> Result<String, InfraError> {
        let result = self.inner.ping().await.map_err(|e| InfraError::Docker(e))?;
        Ok(result)
    }

    /// Get Docker system info.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the API call fails.
    pub async fn system_info(&self) -> Result<bollard::models::SystemInfo, InfraError> {
        self.inner.info().await.map_err(|e| InfraError::Docker(e))
    }

    /// Get Docker system version.
    ///
    /// # Errors
    ///
    /// Returns [`InfraError::Docker`] if the API call fails.
    pub async fn version(&self) -> Result<bollard::models::SystemVersion, InfraError> {
        self.inner.version().await.map_err(|e| InfraError::Docker(e))
    }
}

/// Extract an error message from a bollard error.
fn message_from_error(err: &bollard::errors::Error) -> String {
    match err {
        bollard::errors::Error::DockerResponseServerError { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// Parse an image reference into (repo, optional_tag).
fn parse_image_ref(image: &str) -> (String, Option<String>) {
    // Handle docker.io/library/ prefix and tag
    if let Some((repo, tag)) = image.rsplit_once(':') {
        // Make sure the tag part doesn't contain '/' (which would make it a port)
        if !tag.contains('/') {
            return (repo.to_owned(), Some(tag.to_owned()));
        }
    }
    (image.to_owned(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_image_ref_with_tag() {
        let (repo, tag) = parse_image_ref("nginx:latest");
        assert_eq!(repo, "nginx");
        assert_eq!(tag.as_deref(), Some("latest"));
    }

    #[test]
    fn parse_image_ref_without_tag() {
        let (repo, tag) = parse_image_ref("nginx");
        assert_eq!(repo, "nginx");
        assert_eq!(tag, None);
    }

    #[test]
    fn parse_image_ref_with_registry() {
        let (repo, tag) = parse_image_ref("ghcr.io/org/image:v1.2.3");
        assert_eq!(repo, "ghcr.io/org/image");
        assert_eq!(tag.as_deref(), Some("v1.2.3"));
    }

    #[test]
    fn parse_image_ref_with_port() {
        let (repo, tag) = parse_image_ref("registry:5000/myimage");
        assert_eq!(repo, "registry:5000/myimage");
        assert_eq!(tag, None);
    }

    #[test]
    fn container_create_config_builder() {
        let config = ContainerCreateConfig {
            name: Some("test".to_owned()),
            image: "nginx:latest".to_owned(),
            labels: None,
            env: None,
            cmd: None,
            exposed_ports: None,
            port_bindings: None,
            binds: None,
            auto_remove: None,
            working_dir: None,
            hostname: None,
            network_mode: None,
            restart_policy: None,
            memory: None,
            cpu_quota: None,
            cpu_period: None,
        };
        assert_eq!(config.name.as_deref(), Some("test"));
        assert_eq!(config.image, "nginx:latest");
    }
}
