//! Database service deployment via Docker Swarm.
//!
//! Maps to: dokploy/packages/common/src/database.ts

#![allow(clippy::field_reassign_with_default, clippy::cast_possible_wrap, clippy::match_same_arms)]

use tracing::{info, instrument, warn};

use super::types::{DatabaseConfig, DatabaseType};
use crate::docker::DockerClient;
use crate::error::InfraError;

/// Deploy a database as a Docker Swarm service.
///
/// Creates or updates the Swarm service with the given configuration.
/// If a service with the same name already exists, it is updated in-place
/// (rolling deploy); otherwise a new service is created.
#[instrument(skip(docker, config), fields(service_name = %config.app_name, db_type = %db_type))]
pub async fn deploy_database(
    docker: &DockerClient,
    db_type: DatabaseType,
    config: &DatabaseConfig,
) -> Result<(), InfraError> {
    let service_name = &config.app_name;

    info!(
        image = %config.docker_image,
        "deploying database service"
    );

    // Build environment variables as `KEY=VALUE` strings.
    let env: Vec<String> = config.env_vars.iter().map(|(k, v)| format!("{k}={v}")).collect();

    // Build the task template (container spec + networks).
    let mut task = bollard::service::TaskSpec::default();

    // Container spec
    let mut container = bollard::service::TaskSpecContainerSpec::default();
    container.image = Some(config.docker_image.clone());
    container.env = Some(env);

    // For Redis, append `--requirepass` when a password is configured.
    if db_type == DatabaseType::Redis
        && let Some(pass) =
            config.env_vars.iter().find_map(|(k, v)| (k == "REDIS_PASSWORD").then_some(v))
    {
        container.command = Some(vec!["redis-server".to_string(), format!("--requirepass {pass}")]);
    }

    // Volume mount for persistent data.
    let mount = bollard::service::Mount {
        target: Some(config.volume_path.clone()),
        source: Some(format!("{service_name}-data")),
        typ: Some(bollard::service::MountTypeEnum::VOLUME),
        ..Default::default()
    };
    container.mounts = Some(vec![mount]);

    task.container_spec = Some(container);

    // Attach to dokploy-network
    task.networks = Some(vec![bollard::service::NetworkAttachmentConfig {
        target: Some(oxploy_domain::compose::DOKPLOY_NETWORK.to_string()),
        ..Default::default()
    }]);

    // Port mapping (optional -- host mode if external port is set).
    let endpoint_spec = config.external_port.map(|ext_port| {
        let port_config = bollard::service::EndpointPortConfig {
            protocol: Some(bollard::service::EndpointPortConfigProtocolEnum::TCP),
            target_port: Some(i64::from(config.internal_port)),
            published_port: Some(i64::from(ext_port)),
            publish_mode: Some(bollard::service::EndpointPortConfigPublishModeEnum::HOST),
            ..Default::default()
        };
        let mut ep = bollard::service::EndpointSpec::default();
        ep.ports = Some(vec![port_config]);
        ep
    });

    // Full service spec.
    let mut service_spec = bollard::models::ServiceSpec::default();
    service_spec.name = Some(service_name.clone());
    service_spec.task_template = Some(task);
    service_spec.endpoint_spec = endpoint_spec;
    service_spec.mode = Some(bollard::service::ServiceSpecMode {
        replicated: Some(bollard::service::ServiceSpecModeReplicated {
            replicas: Some(i64::try_from(config.replicas).unwrap_or(1)),
        }),
        ..Default::default()
    });

    // Try to update the existing service; fall back to creating a new one.
    if let Ok(existing) = docker.inspect_service(service_name).await {
        let version = existing.version.and_then(|v| v.index).ok_or_else(|| {
            InfraError::OperationFailed(format!("Service '{service_name}' has no version index"))
        })?;
        info!(version, "updating existing database service");
        docker.update_service(service_name, service_spec, version).await?;
    } else {
        info!("creating new database service");
        docker.create_service(service_spec).await?;
    }

    info!("database service deployed successfully");
    Ok(())
}

/// Stop a database service by scaling it to 0 replicas.
#[instrument(skip(docker))]
pub async fn stop_database(docker: &DockerClient, service_name: &str) -> Result<(), InfraError> {
    info!("stopping database service");
    docker.scale_service(service_name, 0).await
}

/// Start a database service by scaling it to 1 replica.
#[instrument(skip(docker))]
pub async fn start_database(docker: &DockerClient, service_name: &str) -> Result<(), InfraError> {
    info!("starting database service");
    docker.scale_service(service_name, 1).await
}

/// Remove a database service and optionally its data volume.
#[instrument(skip(docker))]
pub async fn remove_database(
    docker: &DockerClient,
    service_name: &str,
    remove_volumes: bool,
) -> Result<(), InfraError> {
    info!(remove_volumes, "removing database service");
    docker.remove_service(service_name).await?;

    if remove_volumes {
        let volume_name = format!("{service_name}-data");
        let result = docker.remove_volume(&volume_name).await;
        if let Err(e) = &result {
            warn!(volume = %volume_name, error = %e, "failed to remove volume");
        } else {
            info!(volume = %volume_name, "removed database volume");
        }
    }

    Ok(())
}
