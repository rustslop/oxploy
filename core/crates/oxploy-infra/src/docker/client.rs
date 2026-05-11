//! Docker client wrapper using bollard 0.20.

use std::collections::HashMap;

use bollard::container::LogOutput;
use bollard::models::ContainerCreateBody;
use bollard::query_parameters::{
    CreateContainerOptionsBuilder, ListContainersOptionsBuilder, LogsOptionsBuilder,
    RemoveContainerOptionsBuilder, StatsOptions, StopContainerOptionsBuilder,
};
use bollard::{ClientVersion, Docker};
use futures_core::Stream;
use tracing::instrument;

use crate::error::InfraError;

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
    #[instrument(skip(self))]
    pub fn container_logs(
        &self,
        id: &str,
        tail: u64,
    ) -> impl Stream<Item = Result<LogOutput, bollard::errors::Error>> {
        let options = LogsOptionsBuilder::default()
            .stdout(true)
            .stderr(true)
            .tail(&tail.to_string())
            .follow(true)
            .build();
        self.docker.logs(id, Some(options))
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
        let env_vec: Vec<String> = env.into_iter().map(|(k, v)| format!("{k}={v}")).collect();

        let body = ContainerCreateBody {
            image: Some(image.to_string()),
            env: Some(env_vec),
            labels: Some(labels),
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
}
