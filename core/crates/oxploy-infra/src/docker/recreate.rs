//! Recreate a container as it runs now, from what the daemon says about it,
//! and swap it for the new one, going back to the old one when the new one
//! does not come up (PRX-011, PRX-013).
//!
//! The daemon cannot change a running container's image or its published
//! ports: the container has to be made again. The request built here carries
//! over what the old container was created with, so the new one differs only
//! in its image and, when they are given, its host ports. The swap keeps the
//! old container under another name until the new one has passed its checks,
//! so going back is a rename and a start, not a second recreation.

use std::collections::HashMap;
use std::future::Future;
use std::time::{Duration, Instant};

use bollard::models::{
    ContainerCreateBody, ContainerInspectResponse, EndpointSettings, NetworkingConfig, PortBinding,
};
use bollard::query_parameters::RenameContainerOptions;
use tracing::{instrument, warn};

use crate::docker::DockerClient;
use crate::error::InfraError;

/// How long the old container gets to stop before it is killed.
const STOP_TIMEOUT_SECS: i64 = 10;

/// How often the new container is looked at.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

/// How long a new container gets to come up.
#[derive(Debug, Clone, Copy)]
pub struct SwapTiming {
    /// How long it has to keep running, without a restart, before it counts
    /// as up.
    pub settle: Duration,
    /// How long it has from its start to get there.
    pub deadline: Duration,
}

/// How a swap ended.
#[derive(Debug)]
pub enum SwapOutcome {
    /// The new container passed its checks and runs under the name. The old
    /// one is gone.
    Done,
    /// The new container did not pass its checks before the deadline. It is
    /// gone, and the old container runs again under its name.
    Reverted {
        /// What was wrong with the new container.
        reason: String,
    },
}

/// The request that creates `inspect`'s container again from `image`.
///
/// When `port_bindings` is `Some`, the new container publishes those host
/// ports instead of the old one's.
///
/// # Errors
///
/// [`InfraError::OperationFailed`] when the daemon said nothing about the
/// container's config or host config.
// Every caller passes a std-hashed HashMap.
#[allow(clippy::implicit_hasher)]
pub fn recreate_body(
    inspect: &ContainerInspectResponse,
    image: &str,
    port_bindings: Option<&HashMap<String, Option<Vec<PortBinding>>>>,
) -> Result<ContainerCreateBody, InfraError> {
    let silent =
        || InfraError::OperationFailed("the daemon said nothing about the container".to_owned());
    let config = inspect.config.as_ref().ok_or_else(silent)?;
    let mut host = inspect.host_config.clone().ok_or_else(silent)?;
    if let Some(bindings) = port_bindings {
        host.port_bindings = Some(bindings.clone());
    }

    // Docker wants every port bound to the host declared as exposed.
    let mut exposed: Vec<String> = config.exposed_ports.clone().unwrap_or_default();
    for port in host.port_bindings.iter().flat_map(|bindings| bindings.keys()) {
        if !exposed.iter().any(|declared| declared == port) {
            exposed.push(port.clone());
        }
    }

    // The default bridge and the host's own network take no endpoint config.
    // A container created with an explicit endpoint has an empty
    // network_mode but sits on named networks all the same; what it was
    // attached to is in its inspect, so the recreation joins those again.
    // Leaving them out puts the new container on the default bridge,
    // where the panel's database hostname does not resolve (P18.S07).
    let named_network = host.network_mode.as_deref().is_some_and(|mode| {
        !matches!(mode, "" | "default" | "bridge" | "host" | "none")
            && !mode.starts_with("container:")
    });
    let mut endpoints = HashMap::new();
    if let Some(networks) = inspect.network_settings.as_ref().and_then(|n| n.networks.as_ref()) {
        for (name, endpoint) in networks {
            if matches!(name.as_str(), "bridge" | "host" | "none") {
                continue;
            }
            endpoints.insert(
                name.clone(),
                EndpointSettings {
                    aliases: endpoint.aliases.clone(),
                    ipam_config: endpoint.ipam_config.clone(),
                    driver_opts: endpoint.driver_opts.clone(),
                    links: endpoint.links.clone(),
                    ..Default::default()
                },
            );
        }
    }
    if endpoints.is_empty()
        && let Some(mode) = host.network_mode.as_deref()
        && named_network
    {
        endpoints.insert(mode.to_string(), EndpointSettings::default());
    }

    Ok(ContainerCreateBody {
        image: Some(image.to_owned()),
        env: config.env.clone(),
        cmd: config.cmd.clone(),
        entrypoint: config.entrypoint.clone(),
        labels: config.labels.clone(),
        exposed_ports: Some(exposed),
        user: config.user.clone(),
        working_dir: config.working_dir.clone(),
        healthcheck: config.healthcheck.clone(),
        volumes: config.volumes.clone(),
        stop_signal: config.stop_signal.clone(),
        host_config: Some(host),
        networking_config: (!endpoints.is_empty())
            .then_some(NetworkingConfig { endpoints_config: Some(endpoints) }),
        ..Default::default()
    })
}

/// Whether the container's main process is up.
#[must_use]
pub fn is_running(inspect: &ContainerInspectResponse) -> bool {
    inspect.state.as_ref().and_then(|state| state.running).unwrap_or(false)
}

/// `running`, `restarting`, `exited` and so on, as the daemon reports it.
#[must_use]
pub fn status_of(inspect: &ContainerInspectResponse) -> String {
    use bollard::models::ContainerStateStatusEnum as Status;
    inspect
        .state
        .as_ref()
        .and_then(|state| state.status)
        .map_or("unknown", |status| match status {
            Status::EMPTY => "unknown",
            Status::CREATED => "created",
            Status::RUNNING => "running",
            Status::PAUSED => "paused",
            Status::RESTARTING => "restarting",
            Status::REMOVING => "removing",
            Status::EXITED => "exited",
            Status::DEAD => "dead",
        })
        .to_owned()
}

async fn rename(docker: &DockerClient, id: &str, name: &str) -> Result<(), InfraError> {
    docker
        .bollard()
        .rename_container(id, RenameContainerOptions { name: name.to_owned() })
        .await
        .map_err(InfraError::Docker)
}

/// Replace `inspect`'s container with one made from `body`.
///
/// The old container is kept under the name `spare`, and the new one is made
/// under `name`. The new container has passed when it has run for
/// [`SwapTiming::settle`] without a restart and `extra` says so; it has
/// [`SwapTiming::deadline`] from its start to get there.
///
/// A new container that does not pass is removed, and the old one gets its
/// name back and is started again.
///
/// # Errors
///
/// The daemon refusing the swap. When that happens the old container runs
/// again under its name, or the error says that it could not be started.
#[instrument(skip(docker, inspect, body, extra), fields(name = %name, spare = %spare))]
pub async fn swap_container<F, Fut>(
    docker: &DockerClient,
    inspect: &ContainerInspectResponse,
    name: &str,
    spare: &str,
    body: ContainerCreateBody,
    timing: SwapTiming,
    extra: F,
) -> Result<SwapOutcome, InfraError>
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    let old_id = inspect.id.clone().unwrap_or_else(|| name.to_owned());
    // Renamed before it is stopped: from then on the old container is found
    // under the spare name, running or not, whoever has to bring it back.
    rename(docker, &old_id, spare).await?;
    if let Err(e) = docker.stop_container(&old_id, Some(STOP_TIMEOUT_SECS)).await {
        let _ = rename(docker, &old_id, name).await;
        return Err(e);
    }
    let new_id = match docker.create_and_start_container_body(name, body).await {
        Ok(id) => id,
        Err(e) => {
            let _ = rename(docker, &old_id, name).await;
            let _ = docker.start_container_by_name(&old_id).await;
            return Err(e);
        }
    };

    let started = Instant::now();
    let mut up_since: Option<Instant> = None;
    let outcome = loop {
        let state = docker.inspect_container(&new_id).await;
        let passing = match &state {
            Ok(current) => {
                is_running(current) && current.restart_count.unwrap_or(0) == 0 && extra().await
            }
            Err(_) => false,
        };
        up_since = if passing { Some(up_since.unwrap_or_else(Instant::now)) } else { None };
        if up_since.is_some_and(|since| since.elapsed() >= timing.settle) {
            break SwapOutcome::Done;
        }
        if started.elapsed() >= timing.deadline {
            let reason = match &state {
                Ok(current) => {
                    format!(
                        "it is {} after {} restarts: {}",
                        status_of(current),
                        current.restart_count.unwrap_or(0),
                        current
                            .state
                            .as_ref()
                            .and_then(|state| state.error.as_deref())
                            .unwrap_or("no error from the daemon")
                    )
                }
                Err(e) => format!("it could not be read: {e}"),
            };
            break SwapOutcome::Reverted { reason };
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    };

    match &outcome {
        SwapOutcome::Done => {
            if let Err(e) = docker.remove_container(&old_id, true).await {
                warn!(container = %spare, error = %e, "the container a swap replaced could not be removed");
            }
        }
        SwapOutcome::Reverted { .. } => {
            let _ = docker.remove_container(&new_id, true).await;
            let back = match rename(docker, &old_id, name).await {
                Ok(()) => docker.start_container_by_name(&old_id).await,
                Err(e) => Err(e),
            };
            if let Err(e) = back {
                return Err(InfraError::OperationFailed(format!(
                    "the new container was removed, but the previous one could not be started again under {name} (it is kept as {spare}): {e}. Start it with: docker rename {spare} {name} && docker start {name}"
                )));
            }
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect(network_mode: &str, networks: &serde_json::Value) -> ContainerInspectResponse {
        serde_json::from_value(serde_json::json!({
            "Id": "abc123",
            "Config": {
                "Env": ["DATABASE_URL=postgres://u:p@upd-pg:5432/oxploy"],
                "ExposedPorts": {"3000/tcp": {}}
            },
            "HostConfig": {"NetworkMode": network_mode, "PortBindings": {}},
            "NetworkSettings": {"Networks": networks}
        }))
        .expect("the fixture parses as a container inspect")
    }

    /// A panel created with an explicit endpoint has an empty
    /// `network_mode` but sits on a named network. The recreation must
    /// join that network again, or the new container cannot resolve its
    /// database by name and the update's migration step fails before it
    /// starts (P18.S07, run 49298507100).
    #[test]
    fn recreated_container_joins_the_networks_the_panel_was_on() {
        let panel = inspect("", &serde_json::json!({"upd-net": {"Aliases": ["panel"]}}));
        let body = recreate_body(&panel, "img", None).expect("the body builds");
        let endpoints = body
            .networking_config
            .as_ref()
            .and_then(|config| config.endpoints_config.as_ref())
            .expect("the recreation carries networking config");
        assert!(endpoints.contains_key("upd-net"), "networks carried: {endpoints:?}");
    }

    #[test]
    fn recreated_container_on_the_default_bridge_gets_no_endpoint_config() {
        let panel = inspect("default", &serde_json::json!({"bridge": {"Aliases": []}}));
        let body = recreate_body(&panel, "img", None).expect("the body builds");
        let endpoints =
            body.networking_config.as_ref().and_then(|config| config.endpoints_config.as_ref());
        assert!(endpoints.is_none_or(|e| !e.contains_key("bridge")), "networks: {endpoints:?}");
    }
}
