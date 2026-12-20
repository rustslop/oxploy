//! Docker helpers for the daemons of a run.
//!
//! The host's daemon runs the throwaway containers and the test network. The
//! one inside `docker:dind` is node A, the daemon the product under test uses
//! as its local server; the one inside the second Docker-in-Docker container
//! is node B. Everything goes through the Docker API: the runner never shells
//! out to a `docker` CLI.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use bollard::Docker;
use bollard::container::LogOutput;
use bollard::exec::{CreateExecOptions, StartExecResults};
use bollard::models::{
    BuildInfo, ContainerCreateBody, ContainerSummaryStateEnum, EndpointSettings, HostConfig, Limit,
    NetworkCreateRequest, NetworkSettings, NetworkingConfig, PortBinding, ServiceSpec,
    ServiceSpecMode, ServiceSpecModeReplicated, SwarmInitRequest, SwarmJoinRequest, Task, TaskSpec,
    TaskSpecContainerSpec, TaskSpecContainerSpecConfigs, TaskSpecContainerSpecFile,
    TaskSpecContainerSpecFile1, TaskSpecContainerSpecSecrets, TaskSpecPlacement, TaskState,
};
use bollard::query_parameters::{
    AttachContainerOptionsBuilder, BuildImageOptionsBuilder, CreateContainerOptionsBuilder,
    CreateImageOptionsBuilder, InspectContainerOptions, InspectNetworkOptions,
    ListContainersOptionsBuilder, ListImagesOptionsBuilder, ListNetworksOptionsBuilder,
    ListServicesOptionsBuilder, ListTasksOptionsBuilder, ListVolumesOptionsBuilder,
    LogsOptionsBuilder, RemoveContainerOptionsBuilder, WaitContainerOptionsBuilder,
};
use futures_util::StreamExt;

use crate::E2eError;

/// The label on every container of a run. Its value is the run id, so teardown
/// finds containers even when their start failed.
pub const RUN_LABEL: &str = "oxploy-e2e.run";

/// The daemon the Docker CLI uses when `DOCKER_HOST` is not set.
pub const DEFAULT_DOCKER_HOST: &str = "unix:///var/run/docker.sock";

/// How long a connection to a daemon may stay idle before it fails.
const DAEMON_TIMEOUT_SECS: u64 = 120;

/// How many lines of a build's output its failure repeats.
const BUILD_LINES: usize = 6;

/// The port a Swarm manager listens on, and the one it tells the others.
const SWARM_PORT: u16 = 2377;

/// The filter that selects exactly the containers of one run.
#[must_use]
pub fn label_filter(run_id: &str) -> HashMap<String, Vec<String>> {
    HashMap::from([("label".to_owned(), vec![format!("{RUN_LABEL}={run_id}")])])
}

/// Connect to the daemon at `host` (`DOCKER_HOST` syntax) and make sure it answers.
///
/// # Errors
///
/// When there is no daemon at `host`.
pub async fn connect(host: &str) -> Result<Docker, E2eError> {
    let docker = Docker::connect_with_host(host).map_err(|error| unanswered(host, &error))?;
    docker.ping().await.map_err(|error| unanswered(host, &error))?;
    Ok(docker)
}

/// Why there is no daemon at `host`, in one wording whichever step found out.
fn unanswered(host: &str, error: &bollard::errors::Error) -> E2eError {
    E2eError::Other(format!(
        "docker daemon at {host} did not answer: {error}. Set DOCKER_HOST if the daemon is elsewhere"
    ))
}

/// Connect to the daemon inside `docker:dind`, which listens without TLS on `addr`.
///
/// # Errors
///
/// When the address is not a daemon address.
pub fn connect_inner(addr: SocketAddr) -> Result<Docker, E2eError> {
    Ok(Docker::connect_with_http(
        &format!("tcp://{addr}"),
        DAEMON_TIMEOUT_SECS,
        bollard::API_DEFAULT_VERSION,
    )?)
}

fn is_not_found(error: &bollard::errors::Error) -> bool {
    matches!(error, bollard::errors::Error::DockerResponseServerError { status_code: 404, .. })
}

/// Whether a daemon refused to speak of services because it is in no Swarm.
/// It has none then, which is an answer and not an error: node B has no
/// Swarm until something starts one there.
fn is_no_swarm(error: &bollard::errors::Error) -> bool {
    matches!(
        error,
        bollard::errors::Error::DockerResponseServerError { status_code: 503, message }
            if message.contains("not a swarm manager")
    )
}

/// The services of a daemon, and none for one that is in no Swarm.
async fn services(docker: &Docker) -> Result<Vec<bollard::models::Service>, E2eError> {
    match docker.list_services(Some(ListServicesOptionsBuilder::default().build())).await {
        Ok(services) => Ok(services),
        Err(error) if is_no_swarm(&error) => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

/// A Docker enum in the words the daemon and the CLI use: `running`, `active`.
fn lowercase<T: std::fmt::Debug>(value: Option<T>) -> String {
    value.map_or_else(String::new, |value| format!("{value:?}").to_lowercase())
}

/// What one throwaway container of a run looks like.
#[derive(Debug, Clone, Default)]
pub struct Spec<'a> {
    /// The run the container belongs to.
    pub run_id: String,
    /// Its role, and the end of its name: `dind`, `postgres`, `s3`.
    pub role: &'a str,
    /// Its image.
    pub image: &'a str,
    /// Its environment, as `NAME=value`.
    pub env: Vec<String>,
    /// Its command; the image's own when empty.
    pub cmd: Vec<String>,
    /// Whether it runs privileged, as `docker:dind` must.
    pub privileged: bool,
    /// Its bind mounts, as `host:container`.
    pub binds: Vec<String>,
    /// The container ports to publish, each on a free loopback port.
    pub ports: Vec<u16>,
    /// The one network it is attached to, when it publishes no port: its
    /// ports are reached on that network alone. `None` is the daemon's
    /// default network.
    pub network: Option<&'a str>,
    /// A fixed IPv4 address on that network, when the address itself
    /// must be known before the container starts (an issuer URL
    /// baked into its environment, say).
    pub static_ip: Option<&'a str>,
    /// Publish each of `ports` on the same host port number instead
    /// of a free one: for a container inside the throwaway host that
    /// the runner must reach through the host's own published port
    /// for that number.
    pub fixed_ports: bool,
}

/// A started throwaway container.
#[derive(Debug, Clone)]
pub struct Throwaway {
    /// Its name: `oxploy-e2e-<run id>-<role>`.
    pub name: String,
    /// Where the runner reaches each published port.
    pub ports: HashMap<u16, SocketAddr>,
    /// Its address on [`Spec::network`], for a container that has one.
    pub address: Option<IpAddr>,
}

/// The address a container has on `network`, from what the daemon reports
/// once it has started.
#[must_use]
pub fn network_address(settings: &NetworkSettings, network: &str) -> Option<IpAddr> {
    settings.networks.as_ref()?.get(network)?.ip_address.as_deref()?.parse().ok()
}

/// What the daemon reports about a container's network: where its ports are
/// published and which networks it is on.
///
/// # Errors
///
/// When there is no such container, or the daemon cannot be asked.
pub async fn network_settings(
    docker: &Docker,
    container: &str,
) -> Result<NetworkSettings, E2eError> {
    let inspect = docker.inspect_container(container, None::<InspectContainerOptions>).await?;
    inspect.network_settings.ok_or_else(|| {
        E2eError::Other(format!("container {container} reports no network settings"))
    })
}

/// Where a container can be reached from, from what the daemon reports: the
/// ports it publishes on the host, and the networks it is on.
#[must_use]
pub fn reachable_at(
    settings: &NetworkSettings,
) -> (/* published */ Vec<String>, /* networks */ Vec<String>) {
    let mut published: Vec<String> = settings.ports.as_ref().map_or_else(Vec::new, |ports| {
        ports
            .iter()
            .filter(|(_, bindings)| bindings.as_ref().is_some_and(|bindings| !bindings.is_empty()))
            .map(|(port, _)| port.clone())
            .collect()
    });
    let mut networks: Vec<String> = settings
        .networks
        .as_ref()
        .map_or_else(Vec::new, |networks| networks.keys().cloned().collect());
    published.sort_unstable();
    networks.sort_unstable();
    (published, networks)
}

/// The last `lines` lines a container wrote, stdout and stderr together.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn logs(docker: &Docker, container: &str, lines: usize) -> Result<String, E2eError> {
    let options =
        LogsOptionsBuilder::default().tail(&lines.to_string()).stdout(true).stderr(true).build();
    let mut stream = docker.logs(container, Some(options));
    let mut text = String::new();
    while let Some(chunk) = stream.next().await {
        text.push_str(&chunk?.to_string());
    }
    Ok(text)
}

/// Pull `image` unless the daemon already has it, as `docker run` does.
///
/// # Errors
///
/// When the image cannot be pulled.
pub async fn ensure_image(docker: &Docker, image: &str) -> Result<(), E2eError> {
    if docker.inspect_image(image).await.is_ok() {
        return Ok(());
    }
    let options = CreateImageOptionsBuilder::default().from_image(image).build();
    let mut events = docker.create_image(Some(options), None, None);
    while let Some(event) = events.next().await {
        event?;
    }
    Ok(())
}

/// Where the runner reaches a published container port: on loopback, at the
/// port the daemon picked.
#[must_use]
pub fn published_port(settings: &NetworkSettings, container_port: u16) -> Option<SocketAddr> {
    let bindings = settings.ports.as_ref()?.get(&format!("{container_port}/tcp"))?;
    let binding = bindings.as_ref()?.first()?;
    let host = binding.host_ip.as_deref().unwrap_or_default();
    let ip = if host.is_empty() || host == "0.0.0.0" || host == "::" { "127.0.0.1" } else { host };
    Some(SocketAddr::new(ip.parse().ok()?, binding.host_port.as_deref()?.parse().ok()?))
}

/// Create and start one throwaway container, labelled with its run.
///
/// # Errors
///
/// When the image cannot be pulled, or the daemon cannot create or start the
/// container, or it does not report its ports.
pub async fn start(docker: &Docker, spec: &Spec<'_>) -> Result<Throwaway, E2eError> {
    start_inner(docker, spec, None).await
}

/// Like [`start`], with the container's entrypoint replaced: for running
/// the image's own binary directly (its entrypoint boots the panel, which
/// is not what an updater container is for, P18.S07).
pub async fn start_with_entrypoint(
    docker: &Docker,
    spec: &Spec<'_>,
    entrypoint: &[&str],
) -> Result<Throwaway, E2eError> {
    start_inner(docker, spec, Some(entrypoint.iter().map(|part| (*part).to_owned()).collect()))
        .await
}

async fn start_inner(
    docker: &Docker,
    spec: &Spec<'_>,
    entrypoint: Option<Vec<String>>,
) -> Result<Throwaway, E2eError> {
    ensure_image(docker, spec.image).await?;
    let name = format!("oxploy-e2e-{}-{}", spec.run_id, spec.role);
    // An empty host port lets the daemon pick a free one, so two runs never fight over a port.
    let bindings: HashMap<String, Option<Vec<PortBinding>>> = spec
        .ports
        .iter()
        .map(|port| {
            (
                format!("{port}/tcp"),
                Some(vec![PortBinding {
                    host_ip: Some("127.0.0.1".to_owned()),
                    host_port: Some(if spec.fixed_ports {
                        port.to_string()
                    } else {
                        String::new()
                    }),
                }]),
            )
        })
        .collect();
    let networking_config = spec.network.map(|network| NetworkingConfig {
        endpoints_config: Some(HashMap::from([(
            network.to_owned(),
            EndpointSettings {
                ipam_config: spec.static_ip.map(|ip| bollard::models::EndpointIpamConfig {
                    ipv4_address: Some(ip.to_owned()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )])),
    });
    let config = ContainerCreateBody {
        entrypoint,
        image: Some(spec.image.to_owned()),
        env: (!spec.env.is_empty()).then(|| spec.env.clone()),
        cmd: (!spec.cmd.is_empty()).then(|| spec.cmd.clone()),
        labels: Some(HashMap::from([(RUN_LABEL.to_owned(), spec.run_id.clone())])),
        host_config: Some(HostConfig {
            privileged: spec.privileged.then_some(true),
            binds: (!spec.binds.is_empty()).then(|| spec.binds.clone()),
            port_bindings: (!bindings.is_empty()).then_some(bindings),
            ..HostConfig::default()
        }),
        networking_config,
        ..ContainerCreateBody::default()
    };
    let options = CreateContainerOptionsBuilder::default().name(&name).build();
    let created = docker.create_container(Some(options), config).await?;
    docker
        .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
        .await?;
    let reported = network_settings(docker, &created.id).await?;
    let settings = &reported;
    let ports = spec
        .ports
        .iter()
        .filter_map(|port| Some((*port, published_port(settings, *port)?)))
        .collect();
    let address = spec.network.and_then(|network| network_address(settings, network));
    Ok(Throwaway { name, ports, address })
}

/// Create and start a tiny TCP forwarder on the inner Docker network with a
/// network alias (`oxploy-panel` for the browser stack), forwarding port
/// 3000 to the panel process running on the host.
///
/// # Errors
///
/// When the image cannot be pulled, or the daemon cannot create or start the
/// container.
pub async fn start_forwarder_on_network(
    docker: &Docker,
    run_id: &str,
    role: &str,
    image: &str,
    network: &str,
    alias: &str,
    target: SocketAddr,
) -> Result<Throwaway, E2eError> {
    let mut last_error = None;
    for attempt in 0..5 {
        match ensure_image(docker, image).await {
            Ok(()) => break,
            Err(error) => {
                last_error = Some(error);
                if attempt < 4 {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
            }
        }
    }
    if let Some(error) = last_error
        && docker.inspect_image(image).await.is_err()
    {
        return Err(error);
    }
    let name = format!("oxploy-e2e-{run_id}-{role}");
    let config = ContainerCreateBody {
        entrypoint: Some(vec!["socat".to_owned()]),
        image: Some(image.to_owned()),
        cmd: Some(vec![
            "TCP-LISTEN:3000,reuseaddr,fork".to_owned(),
            format!("TCP:{}:{}", target.ip(), target.port()),
        ]),
        labels: Some(HashMap::from([(RUN_LABEL.to_owned(), run_id.to_owned())])),
        host_config: Some(HostConfig::default()),
        networking_config: Some(NetworkingConfig {
            endpoints_config: Some(HashMap::from([(
                network.to_owned(),
                EndpointSettings {
                    aliases: Some(vec![alias.to_owned()]),
                    ..EndpointSettings::default()
                },
            )])),
        }),
        ..ContainerCreateBody::default()
    };
    let options = CreateContainerOptionsBuilder::default().name(&name).build();
    let created = docker.create_container(Some(options), config).await?;
    docker
        .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
        .await?;
    Ok(Throwaway { name, ports: HashMap::new(), address: None })
}

/// Create and start one throwaway container publishing one fixed host port.
///
/// For a container the server under test must reach from the host it runs on
/// (a registry it logs into): the port is chosen by the caller, so the
/// runner host can address it at the same number.
///
/// # Errors
///
/// When the image cannot be pulled, the port is taken, or the daemon cannot
/// create or start the container.
pub async fn start_fixed_port(
    docker: &Docker,
    run_id: &str,
    role: &str,
    image: &str,
    host_port: u16,
    container_port: u16,
) -> Result<Throwaway, E2eError> {
    ensure_image(docker, image).await?;
    let name = format!("oxploy-e2e-{run_id}-{role}");
    let bindings: HashMap<String, Option<Vec<PortBinding>>> = HashMap::from([(
        format!("{container_port}/tcp"),
        Some(vec![PortBinding {
            host_ip: Some("127.0.0.1".to_owned()),
            host_port: Some(host_port.to_string()),
        }]),
    )]);
    let config = ContainerCreateBody {
        image: Some(image.to_owned()),
        labels: Some(HashMap::from([(RUN_LABEL.to_owned(), run_id.to_owned())])),
        host_config: Some(HostConfig { port_bindings: Some(bindings), ..HostConfig::default() }),
        ..ContainerCreateBody::default()
    };
    let options = CreateContainerOptionsBuilder::default().name(&name).build();
    let created = docker.create_container(Some(options), config).await?;
    docker
        .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
        .await?;
    Ok(Throwaway { name, ports: HashMap::new(), address: None })
}

/// Node B's image on a daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshdImage {
    /// Its name.
    pub name: String,
    /// Whether the daemon had to build it. It does once: the build needs the
    /// Alpine package mirror, as pulling the base image needs Docker Hub.
    pub built: bool,
}

/// The image node B runs ([`crate::nodes::sshd_image`]), built on the daemon
/// when it lacks it.
///
/// It is the Docker-in-Docker image with OpenSSH's server added, one
/// `apk add`. The daemon needs the Alpine package mirror for that build, as
/// it needs Docker Hub to pull an image it lacks; starting node B needs
/// nothing from outside.
///
/// # Errors
///
/// When the image cannot be built, saying what the build said last.
pub async fn ensure_sshd_image(docker: &Docker, dind: &str) -> Result<SshdImage, E2eError> {
    let name = crate::nodes::sshd_image(dind);
    if docker.inspect_image(&name).await.is_ok() {
        return Ok(SshdImage { name, built: false });
    }
    let context = crate::nodes::build_context(dind)?;
    let options =
        BuildImageOptionsBuilder::default().dockerfile("Dockerfile").t(&name).rm(true).build();
    let body = bollard::body_full(axum::body::Bytes::from(context));
    let mut said = Vec::new();
    let mut events = docker.build_image(options, None, Some(body));
    while let Some(BuildInfo { stream, .. }) = events.next().await.transpose()? {
        said.extend(stream.map(|line| line.trim_end().to_owned()));
    }
    let last: Vec<String> = said.iter().rev().take(BUILD_LINES).rev().cloned().collect();
    match docker.inspect_image(&name).await {
        Ok(_) => Ok(SshdImage { name, built: true }),
        Err(error) => Err(E2eError::Other(format!(
            "building {name} failed: {error}; the build said: {}",
            last.join(" | ")
        ))),
    }
}

/// The output of one command run inside a container.
#[derive(Debug, Clone, Default)]
pub struct ExecResult {
    /// The command's exit code, when it finished.
    pub exit_code: Option<i64>,
    /// What it wrote to stdout.
    pub stdout: String,
    /// What it wrote to stderr.
    pub stderr: String,
}

impl ExecResult {
    /// Whether the command finished with exit code 0.
    #[must_use]
    pub fn succeeded(&self) -> bool {
        self.exit_code == Some(0)
    }

    /// Both streams, in no particular order, as `2>&1` gives.
    #[must_use]
    pub fn output(&self) -> String {
        let mut output = self.stdout.clone();
        output.push_str(&self.stderr);
        output
    }

    /// Whether either stream contains `needle`, as `... 2>&1 | grep -q`.
    #[must_use]
    pub fn output_contains(&self, needle: &str) -> bool {
        self.output().contains(needle)
    }
}

/// `docker exec [-e NAME=value ...] CONTAINER CMD...`: run a command inside a
/// running container and wait for it.
///
/// # Errors
///
/// When the container does not exist, is not running, or the daemon fails.
pub async fn exec(
    docker: &Docker,
    container: &str,
    env: &[String],
    cmd: &[&str],
) -> Result<ExecResult, E2eError> {
    let exec = docker
        .create_exec(
            container,
            CreateExecOptions {
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                env: Some(env.to_vec()),
                cmd: Some(cmd.iter().map(|arg| (*arg).to_owned()).collect()),
                ..CreateExecOptions::default()
            },
        )
        .await?;
    let mut stream = match docker.start_exec(&exec.id, None).await? {
        StartExecResults::Attached { output, .. } => output,
        StartExecResults::Detached => {
            return Err(E2eError::Other(format!(
                "the command in {container} did not attach its output"
            )));
        }
    };
    let mut result = ExecResult::default();
    while let Some(chunk) = stream.next().await {
        match chunk? {
            LogOutput::StdOut { message } => {
                result.stdout.push_str(&String::from_utf8_lossy(&message));
            }
            LogOutput::StdErr { message } => {
                result.stderr.push_str(&String::from_utf8_lossy(&message));
            }
            LogOutput::StdIn { .. } | LogOutput::Console { .. } => {}
        }
    }
    result.exit_code = docker.inspect_exec(&exec.id).await?.exit_code;
    Ok(result)
}

/// `docker run --rm --network NETWORK IMAGE CMD...`: what the container wrote
/// to stdout and stderr, with the image pulled when the daemon lacks it.
///
/// # Errors
///
/// When the image cannot be pulled, or the daemon cannot run the container.
pub async fn run_once(
    docker: &Docker,
    network: &str,
    image: &str,
    cmd: &[&str],
    env: &[String],
) -> Result<String, E2eError> {
    ensure_image(docker, image).await?;
    let config = ContainerCreateBody {
        image: Some(image.to_owned()),
        env: (!env.is_empty()).then(|| env.to_vec()),
        cmd: Some(cmd.iter().map(|arg| (*arg).to_owned()).collect()),
        networking_config: Some(NetworkingConfig {
            endpoints_config: Some(HashMap::from([(
                network.to_owned(),
                EndpointSettings::default(),
            )])),
        }),
        ..ContainerCreateBody::default()
    };
    let created = docker.create_container(None, config).await?;
    let attached = docker
        .attach_container(
            &created.id,
            Some(
                AttachContainerOptionsBuilder::default()
                    .stdout(true)
                    .stderr(true)
                    .stream(true)
                    .logs(true)
                    .build(),
            ),
        )
        .await;
    let run: Result<String, E2eError> = async {
        let mut stream = attached?.output;
        docker
            .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
            .await?;
        let mut output = String::new();
        while let Some(chunk) = stream.next().await {
            output.push_str(&chunk?.to_string());
        }
        Ok(output)
    }
    .await;
    // `--rm`: the container goes whether or not the command worked.
    let _ = docker
        .remove_container(
            &created.id,
            Some(RemoveContainerOptionsBuilder::default().force(true).build()),
        )
        .await;
    run
}

/// Run a privileged one-off container and report whether it exited 0.
///
/// For registrations that must reach the kernel a daemon shares with
/// its containers (binfmt registration is kernel-global).
///
/// # Errors
///
/// When the image cannot be pulled, or the container cannot run.
pub async fn run_privileged_once(
    docker: &Docker,
    image: &str,
    cmd: &[&str],
) -> Result<(bool, String), E2eError> {
    ensure_image(docker, image).await?;
    let config = ContainerCreateBody {
        image: Some(image.to_owned()),
        cmd: Some(cmd.iter().map(|arg| (*arg).to_owned()).collect()),
        host_config: Some(HostConfig { privileged: Some(true), ..HostConfig::default() }),
        ..ContainerCreateBody::default()
    };
    let created = docker.create_container(None, config).await?;
    let attached = docker
        .attach_container(
            &created.id,
            Some(
                AttachContainerOptionsBuilder::default()
                    .stdout(true)
                    .stderr(true)
                    .stream(true)
                    .logs(true)
                    .build(),
            ),
        )
        .await;
    let run: Result<(i64, String), E2eError> = async {
        let mut stream = attached?.output;
        docker
            .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
            .await?;
        let mut output = String::new();
        while let Some(chunk) = stream.next().await {
            output.push_str(&chunk?.to_string());
        }
        let options = WaitContainerOptionsBuilder::default().condition("not-running").build();
        let mut wait_stream = docker.wait_container(&created.id, Some(options));
        let exit_code = match wait_stream.next().await {
            Some(Ok(resp)) => resp.status_code,
            _ => -1,
        };
        Ok((exit_code, output))
    }
    .await;
    let _ = docker
        .remove_container(
            &created.id,
            Some(RemoveContainerOptionsBuilder::default().force(true).build()),
        )
        .await;
    run.map(|(code, output)| (code == 0, output))
}
/// One task of a service, as `docker service ps` lists it.
#[derive(Debug, Clone)]
pub struct TaskLine {
    /// Its name, `<service>.<slot>.<id>`.
    pub name: String,
    /// The state Swarm wants it in.
    pub desired: String,
    /// The state it is in.
    pub state: String,
    /// Why it is not there yet, when it is not.
    pub error: String,
    /// The CPU and memory limits on this task's own spec.
    pub limits: Option<Limit>,
}

/// What the checks read from one service.
#[derive(Debug, Clone, Default)]
pub struct ServiceDetails {
    /// How many of its tasks are running.
    pub running: usize,
    /// How many of its tasks Swarm still wants.
    pub active: usize,
    /// The CPU and memory limits on its task template.
    pub limits: Option<Limit>,
    /// The environment of its containers.
    pub env: Vec<String>,
    /// The image its containers run.
    pub image: Option<String>,
    /// Its tasks.
    pub tasks: Vec<TaskLine>,
}

impl ServiceDetails {
    /// The `REPLICAS` column of `docker service ls`: running over active.
    #[must_use]
    pub fn replicas(&self) -> String {
        format!("{}/{}", self.running, self.active)
    }

    /// Whether a CPU or a memory limit is set on the task template.
    #[must_use]
    pub fn has_limits(&self) -> bool {
        self.limits
            .as_ref()
            .is_some_and(|limit| limit.nano_cpus.is_some() || limit.memory_bytes.is_some())
    }

    /// Whether every running task carries exactly these CPU and memory
    /// limits; otherwise, which task does not, and what it carries instead.
    pub fn running_tasks_have_limits(&self, expected: &Limit) -> Result<(), String> {
        let running: Vec<&TaskLine> =
            self.tasks.iter().filter(|task| task.state == "running").collect();
        if running.is_empty() {
            return Err(format!("no task is running ({} replicas)", self.replicas()));
        }
        for task in running {
            match &task.limits {
                None => return Err(format!("task {} has no limits", task.name)),
                Some(limit)
                    if limit.nano_cpus != expected.nano_cpus
                        || limit.memory_bytes != expected.memory_bytes =>
                {
                    return Err(format!(
                        "task {} has {} NanoCPUs and {} bytes of memory",
                        task.name,
                        limit.nano_cpus.map_or_else(|| "no".to_owned(), |value| value.to_string()),
                        limit
                            .memory_bytes
                            .map_or_else(|| "no".to_owned(), |value| value.to_string())
                    ));
                }
                Some(_) => {}
            }
        }
        Ok(())
    }
}

/// Everything on a daemon that has a name, for a check that something left
/// nothing behind. A daemon in no Swarm holds no services.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    /// The Swarm services.
    pub services: Vec<String>,
    /// The containers, stopped ones included; the daemon's leading slash is off.
    pub containers: Vec<String>,
    /// The named volumes.
    pub volumes: Vec<String>,
    /// The networks.
    pub networks: Vec<String>,
}

impl Inventory {
    /// Every service, container, volume and network whose name contains
    /// `needle`, each with its kind: `service oxploy-whoami`.
    #[must_use]
    pub fn named(&self, needle: &str) -> Vec<String> {
        [
            ("service", &self.services),
            ("container", &self.containers),
            ("volume", &self.volumes),
            ("network", &self.networks),
        ]
        .into_iter()
        .flat_map(|(kind, names)| {
            names
                .iter()
                .filter(|name| name.contains(needle))
                .map(move |name| format!("{kind} {name}"))
        })
        .collect()
    }
}

/// List every service, container, volume and network on a daemon.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn inventory(docker: &Docker) -> Result<Inventory, E2eError> {
    let services = services(docker).await?;
    let containers = docker
        .list_containers(Some(ListContainersOptionsBuilder::default().all(true).build()))
        .await?;
    let volumes = docker.list_volumes(Some(ListVolumesOptionsBuilder::default().build())).await?;
    let networks =
        docker.list_networks(Some(ListNetworksOptionsBuilder::default().build())).await?;
    Ok(Inventory {
        services: services
            .into_iter()
            .filter_map(|service| service.spec.and_then(|spec| spec.name))
            .collect(),
        containers: containers
            .into_iter()
            .map(|container| {
                container
                    .names
                    .and_then(|names| names.first().cloned())
                    .or(container.id)
                    .unwrap_or_default()
                    .trim_start_matches('/')
                    .to_owned()
            })
            .collect(),
        volumes: volumes
            .volumes
            .unwrap_or_default()
            .into_iter()
            .map(|volume| volume.name)
            .collect(),
        networks: networks.into_iter().filter_map(|network| network.name).collect(),
    })
}

/// Every tag on the daemon's images.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn image_tags(docker: &Docker) -> Result<Vec<String>, E2eError> {
    let images =
        docker.list_images(Some(ListImagesOptionsBuilder::default().all(true).build())).await?;
    Ok(images.into_iter().flat_map(|image| image.repo_tags).collect())
}

async fn tasks(docker: &Docker, service: &str) -> Result<Vec<bollard::models::Task>, E2eError> {
    let options = ListTasksOptionsBuilder::default()
        .filters(&HashMap::from([("service".to_owned(), vec![service.to_owned()])]))
        .build();
    Ok(docker.list_tasks(Some(options)).await?)
}

/// Everything the checks read from one service; `None` when there is no such service.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn service(docker: &Docker, name: &str) -> Result<Option<ServiceDetails>, E2eError> {
    let service = match docker.inspect_service(name, None).await {
        Ok(service) => service,
        // No such service, or no services at all: a daemon in no Swarm has none.
        Err(error) if is_not_found(&error) || is_no_swarm(&error) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut details = ServiceDetails {
        running: 0,
        active: 0,
        limits: None,
        env: Vec::new(),
        image: None,
        tasks: Vec::new(),
    };
    if let Some(template) = service.spec.as_ref().and_then(|spec| spec.task_template.as_ref()) {
        details.limits = template.resources.as_ref().and_then(|resources| resources.limits.clone());
        let container = template.container_spec.as_ref();
        details.env = container.and_then(|spec| spec.env.clone()).unwrap_or_default();
        details.image = container.and_then(|spec| spec.image.clone());
    }
    for task in tasks(docker, name).await? {
        let state = task.status.as_ref().and_then(|status| status.state);
        let desired = task.desired_state;
        if state == Some(TaskState::RUNNING) {
            details.running += 1;
        }
        if desired.is_some_and(|desired| desired != TaskState::SHUTDOWN) {
            details.active += 1;
        }
        details.tasks.push(task_line(name, &task));
    }
    Ok(Some(details))
}

/// One task as `docker service ps` shows it. A daemon that lists its tasks
/// without a name (the test bed's Docker 29.10.0 did) gets the name Swarm
/// would give: `<service>.<slot>.<id>`.
fn task_line(service: &str, task: &Task) -> TaskLine {
    let state = task.status.as_ref().and_then(|status| status.state);
    let name = task.name.clone().unwrap_or_else(|| match (task.slot, task.id.as_deref()) {
        (Some(slot), Some(id)) => {
            let short: String = id.chars().take(8).collect();
            format!("{service}.{slot}.{short}")
        }
        _ => String::new(),
    });
    TaskLine {
        name,
        desired: lowercase(task.desired_state),
        state: lowercase(state),
        error: task.status.as_ref().and_then(|status| status.err.clone()).unwrap_or_default(),
        limits: task
            .spec
            .as_ref()
            .and_then(|spec| spec.resources.as_ref())
            .and_then(|resources| resources.limits.clone()),
    }
}

/// The names of every service, as `docker service ls --format '{{.Name}}'`.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn service_names(docker: &Docker) -> Result<Vec<String>, E2eError> {
    Ok(services(docker)
        .await?
        .into_iter()
        .filter_map(|service| service.spec.and_then(|spec| spec.name))
        .collect())
}

/// `docker service ps` for every service: one line per task.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn service_ps(docker: &Docker) -> Result<Vec<String>, E2eError> {
    let mut lines = Vec::new();
    for name in service_names(docker).await? {
        let Some(details) = service(docker, &name).await? else {
            continue;
        };
        lines.push(format!("service {name} ({})", details.replicas()));
        for task in details.tasks {
            lines.push(format!(
                "  desired={} state={} {} {}",
                task.desired, task.state, task.name, task.error
            ));
        }
    }
    Ok(lines)
}

/// `{{.Swarm.LocalNodeState}}` from `docker info`: `active`, `inactive`, ...
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn swarm_state(docker: &Docker) -> Result<String, E2eError> {
    let info = docker.info().await?;
    Ok(lowercase(info.swarm.and_then(|swarm| swarm.local_node_state)))
}

/// How many networks carry exactly this name.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn network_count(docker: &Docker, name: &str) -> Result<usize, E2eError> {
    let options = ListNetworksOptionsBuilder::default()
        .filters(&HashMap::from([("name".to_owned(), vec![name.to_owned()])]))
        .build();
    // The daemon's `name` filter matches part of a name, so compare the whole name here.
    Ok(docker
        .list_networks(Some(options))
        .await?
        .iter()
        .filter(|network| network.name.as_deref() == Some(name))
        .count())
}

/// The id of the first running container whose name contains `name`, as `docker ps -q -f name=... | head -1`.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn container_id(docker: &Docker, name: &str) -> Result<Option<String>, E2eError> {
    let options = ListContainersOptionsBuilder::default()
        .filters(&HashMap::from([("name".to_owned(), vec![name.to_owned()])]))
        .build();
    let listed = docker.list_containers(Some(options)).await?;
    // An exact name wins over a container whose name merely contains it (`tls-libsql` over
    // its TLS listener `tls-libsql-tls`), as `docker ps` callers mean the name they asked for.
    let exact = format!("/{name}");
    let picked = listed.iter().find(|container| {
        container
            .names
            .as_ref()
            .is_some_and(|names| names.iter().any(|candidate| candidate == &exact))
    });
    Ok(picked.or_else(|| listed.first()).and_then(|container| container.id.clone()))
}

/// What became of the containers whose name contains the name that was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerExit {
    /// One is there and has not stopped: running, created or restarting.
    Running,
    /// One stopped: its exit code and the last line it wrote.
    Stopped(i64, String),
    /// There is none, running or not.
    Missing,
}

/// `docker ps -a --filter name=...` for one name, and for a container that stopped its exit code and
/// its last log line.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn container_exit(docker: &Docker, name: &str) -> Result<ContainerExit, E2eError> {
    let options = ListContainersOptionsBuilder::default()
        .all(true)
        .filters(&HashMap::from([("name".to_owned(), vec![name.to_owned()])]))
        .build();
    let listed = docker.list_containers(Some(options)).await?;
    let exact = format!("/{name}");
    let position = listed
        .iter()
        .position(|container| {
            container
                .names
                .as_ref()
                .is_some_and(|names| names.iter().any(|candidate| candidate == &exact))
        })
        .or_else(|| listed.iter().position(|container| container.id.is_some()));
    let Some(container) =
        position.and_then(|index| listed.into_iter().nth(index)).filter(|c| c.id.is_some())
    else {
        return Ok(ContainerExit::Missing);
    };
    if !matches!(
        container.state,
        None | Some(
            ContainerSummaryStateEnum::EXITED
                | ContainerSummaryStateEnum::DEAD
                | ContainerSummaryStateEnum::REMOVING
        )
    ) {
        return Ok(ContainerExit::Running);
    }
    let id = container.id.unwrap_or_default();
    let details = docker.inspect_container(&id, None).await?;
    let code = details.state.and_then(|state| state.exit_code).unwrap_or_default();
    let last = logs(docker, &id, 1).await.unwrap_or_default();
    Ok(ContainerExit::Stopped(code, last.trim().to_owned()))
}

/// What a check reads off one container: its state, resource limits and
/// labels, from an inspect.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerDetails {
    /// Container id.
    pub id: String,
    /// Container name, without the leading slash.
    pub name: String,
    /// Inspect state status, lowercased: running, paused, exited, ...
    pub status: String,
    /// Whether it is running.
    pub running: bool,
    /// Whether it is paused.
    pub paused: bool,
    /// Exit code, when it stopped.
    pub exit_code: i64,
    /// How often Docker restarted it.
    pub restart_count: i64,
    /// CPU quota in NanoCPUs; 0 is unset.
    pub nano_cpus: i64,
    /// Hard memory limit in bytes; 0 is unset.
    pub memory: i64,
    /// Soft memory reservation in bytes; 0 is unset.
    pub memory_reservation: i64,
    /// Memory+swap limit in bytes.
    pub memory_swap: i64,
    /// CPU shares.
    pub cpu_shares: i64,
    /// Cpuset (CPU list the container is confined to).
    pub cpuset_cpus: String,
    /// OCI runtime set on the container.
    pub runtime: String,
    /// Whether it runs privileged.
    pub privileged: bool,
    /// Image it runs.
    pub image: String,
    /// Its labels.
    pub labels: std::collections::HashMap<String, String>,
    /// Names of the networks it is attached to.
    pub networks: Vec<String>,
    /// Network aliases it answers to, by network name.
    pub aliases: std::collections::HashMap<String, Vec<String>>,
    /// Its environment.
    pub env: Vec<String>,
}

/// The Docker health of the container named `name`, as the daemon reports it (`healthy`,
/// `unhealthy`, `starting`), or `None` where there is no such container or it carries no
/// health check.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn container_health(docker: &Docker, name: &str) -> Result<Option<String>, E2eError> {
    let Some(id) = container_id(docker, name).await? else {
        return Ok(None);
    };
    let inspect = docker.inspect_container(&id, None::<InspectContainerOptions>).await?;
    Ok(inspect
        .state
        .and_then(|state| state.health)
        .and_then(|health| health.status)
        .map(|status| format!("{status:?}").to_lowercase()))
}

/// The first running container whose name contains the name asked for,
/// inspected; `None` when there is none.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn container_details(
    docker: &Docker,
    name: &str,
) -> Result<Option<ContainerDetails>, E2eError> {
    inspect_application_container(docker, name, false).await
}

/// Like container_details but stopped containers included.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn container_details_all(
    docker: &Docker,
    name: &str,
) -> Result<Option<ContainerDetails>, E2eError> {
    inspect_application_container(docker, name, true).await
}

async fn inspect_application_container(
    docker: &Docker,
    name: &str,
    all: bool,
) -> Result<Option<ContainerDetails>, E2eError> {
    let mut builder = ListContainersOptionsBuilder::default()
        .filters(&HashMap::from([("name".to_owned(), vec![name.to_owned()])]));
    if all {
        builder = builder.all(true);
    }
    let options = builder.build();
    let listed = docker.list_containers(Some(options)).await?;
    let exact = format!("/{name}");
    let position = listed
        .iter()
        .position(|container| {
            container
                .names
                .as_ref()
                .is_some_and(|names| names.iter().any(|candidate| candidate == &exact))
        })
        .or_else(|| listed.iter().position(|container| container.id.is_some()));
    let Some(container) = position.and_then(|index| listed.into_iter().nth(index)) else {
        return Ok(None);
    };
    let id = container.id.unwrap_or_default();
    let details = docker.inspect_container(&id, None).await?;
    let host = details.host_config.unwrap_or_default();
    let state = details.state.unwrap_or_default();
    let config = details.config.unwrap_or_default();
    let mut networks = Vec::new();
    let mut aliases = std::collections::HashMap::new();
    if let Some(settings) = details.network_settings
        && let Some(map) = settings.networks
    {
        for (network, endpoint) in map {
            networks.push(network.clone());
            if let Some(list) = endpoint.aliases {
                aliases.insert(network, list);
            }
        }
    }
    networks.sort();
    Ok(Some(ContainerDetails {
        id,
        name: details.name.unwrap_or_default().trim_start_matches('/').to_owned(),
        status: state.status.map_or_else(String::new, |s| format!("{s:?}").to_lowercase()),
        running: state.running.unwrap_or(false),
        paused: state.paused.unwrap_or(false),
        exit_code: state.exit_code.unwrap_or_default(),
        restart_count: details.restart_count.unwrap_or_default(),
        nano_cpus: host.nano_cpus.unwrap_or_default(),
        memory: host.memory.unwrap_or_default(),
        memory_reservation: host.memory_reservation.unwrap_or_default(),
        memory_swap: host.memory_swap.unwrap_or_default(),
        cpu_shares: host.cpu_shares.unwrap_or_default(),
        cpuset_cpus: host.cpuset_cpus.unwrap_or_default(),
        runtime: host.runtime.unwrap_or_default(),
        privileged: host.privileged.unwrap_or(false),
        image: config.image.unwrap_or_default(),
        labels: config.labels.unwrap_or_default(),
        networks,
        aliases,
        env: config.env.unwrap_or_default(),
    }))
}

/// Kill a container by id or name, so the status poller has something to
/// notice.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn kill_container(docker: &Docker, container: &str) -> Result<(), E2eError> {
    docker
        .kill_container(container, None::<bollard::query_parameters::KillContainerOptions>)
        .await?;
    Ok(())
}

/// Pause or unpause a container by id or name.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn set_container_paused(
    docker: &Docker,
    container: &str,
    paused: bool,
) -> Result<(), E2eError> {
    if paused {
        docker.pause_container(container).await?;
    } else {
        docker.unpause_container(container).await?;
    }
    Ok(())
}

/// The names of the containers of a run that are still on the daemon. The
/// daemon lists names with a leading slash; it is taken off here.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn leftovers(docker: &Docker, run_id: &str) -> Result<Vec<String>, E2eError> {
    let options =
        ListContainersOptionsBuilder::default().all(true).filters(&label_filter(run_id)).build();
    Ok(docker
        .list_containers(Some(options))
        .await?
        .into_iter()
        .map(|container| {
            container
                .names
                .and_then(|names| names.first().cloned())
                .or(container.id)
                .unwrap_or_default()
                .trim_start_matches('/')
                .to_owned()
        })
        .collect())
}

/// The names of the networks of a run that are still on the daemon.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn leftover_networks(docker: &Docker, run_id: &str) -> Result<Vec<String>, E2eError> {
    let options = ListNetworksOptionsBuilder::default().filters(&label_filter(run_id)).build();
    Ok(docker
        .list_networks(Some(options))
        .await?
        .into_iter()
        .filter_map(|network| network.name)
        .collect())
}

/// The test network's pinned subnet.
///
/// The host daemon's own default bridge commonly owns 172.18.0.0/16 — the
/// address it would otherwise hand this network — and a container on that
/// bridge then routes this subnet's addresses into the wrong bridge (node
/// A's daemon could not reach a registry on the test network at all).
/// 172.30.0.0/16 is outside every default allocation, so both daemons reach
/// the network by IP directly.
pub const TEST_NETWORK_SUBNET: &str = "172.30.0.0/16";

/// Create the test network of a run, labelled like its containers.
///
/// # Errors
///
/// When the daemon cannot create the network.
pub async fn create_network(docker: &Docker, name: &str, run_id: &str) -> Result<(), E2eError> {
    let pinned = NetworkCreateRequest {
        name: name.to_owned(),
        driver: Some("bridge".to_owned()),
        labels: Some(HashMap::from([(RUN_LABEL.to_owned(), run_id.to_owned())])),
        ipam: Some(bollard::models::Ipam {
            config: Some(vec![bollard::models::IpamConfig {
                subnet: Some(TEST_NETWORK_SUBNET.to_owned()),
                gateway: Some("172.30.0.1".to_owned()),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..NetworkCreateRequest::default()
    };
    if docker.create_network(pinned).await.is_ok() {
        return Ok(());
    }
    // The pinned subnet is taken (a crashed run's network the teardown has
    // not reached): fall back to a daemon-allocated subnet rather than fail
    // every two-node scenario over one leftover.
    docker
        .create_network(NetworkCreateRequest {
            name: name.to_owned(),
            driver: Some("bridge".to_owned()),
            labels: Some(HashMap::from([(RUN_LABEL.to_owned(), run_id.to_owned())])),
            ..NetworkCreateRequest::default()
        })
        .await?;
    Ok(())
}

/// Remove everything of a run from the daemon: its containers, with their
/// volumes, then its networks.
///
/// A network is in use while a container of the run is on it, so it goes
/// last. Returns the names removed, of containers and of networks, and the
/// removals that failed; it goes on after a failure so one stuck container
/// cannot hide the others.
pub async fn remove_run(docker: &Docker, run_id: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut removed = Vec::new();
    let mut networks = Vec::new();
    let mut failures = Vec::new();
    let listed = match leftovers(docker, run_id).await {
        Ok(names) => names,
        Err(error) => {
            return (
                removed,
                networks,
                vec![format!("could not list the containers of run {run_id}: {error}")],
            );
        }
    };
    for name in listed {
        let result = docker
            .remove_container(
                &name,
                Some(RemoveContainerOptionsBuilder::default().force(true).v(true).build()),
            )
            .await;
        match result {
            Ok(()) => removed.push(name),
            Err(error) => failures.push(format!("could not remove {name}: {error}")),
        }
    }
    let left = match leftover_networks(docker, run_id).await {
        Ok(left) => left,
        Err(error) => {
            failures.push(format!("could not list the networks of run {run_id}: {error}"));
            return (removed, networks, failures);
        }
    };
    for name in left {
        match docker.remove_network(&name).await {
            Ok(()) => networks.push(name),
            Err(error) => failures.push(format!("could not remove network {name}: {error}")),
        }
    }
    (removed, networks, failures)
}

/// Start Swarm on a daemon that has none, as `docker swarm init` does, telling
/// the node's own address on `advertise`. A daemon that is in a Swarm already
/// is left as it is.
///
/// # Errors
///
/// When the daemon cannot be asked, or will not start Swarm.
pub async fn init_swarm(docker: &Docker, advertise: IpAddr) -> Result<(), E2eError> {
    if swarm_state(docker).await? == "active" {
        return Ok(());
    }
    docker
        .init_swarm(SwarmInitRequest {
            listen_addr: Some(format!("0.0.0.0:{SWARM_PORT}")),
            advertise_addr: Some(format!("{advertise}:{SWARM_PORT}")),
            ..SwarmInitRequest::default()
        })
        .await?;
    Ok(())
}

/// `docker service create --name NAME IMAGE`: one task, which the daemon
/// pulls the image for.
///
/// # Errors
///
/// When the daemon cannot create the service.
pub async fn create_service(docker: &Docker, name: &str, image: &str) -> Result<(), E2eError> {
    docker
        .create_service(
            ServiceSpec {
                name: Some(name.to_owned()),
                task_template: Some(TaskSpec {
                    container_spec: Some(TaskSpecContainerSpec {
                        image: Some(image.to_owned()),
                        ..TaskSpecContainerSpec::default()
                    }),
                    ..TaskSpec::default()
                }),
                mode: Some(ServiceSpecMode {
                    replicated: Some(ServiceSpecModeReplicated { replicas: Some(1) }),
                    ..ServiceSpecMode::default()
                }),
                ..ServiceSpec::default()
            },
            None,
        )
        .await?;
    Ok(())
}

/// What a harness-made stack service takes: a secret and a config by
/// (id, name), the stack namespace label, a placement constraint such as
/// `node.id == <id>`, and the container's arguments.
#[derive(Debug, Clone, Default)]
pub struct StackServiceSpec<'a> {
    /// The secret the container takes, by id and name, where it takes one.
    pub secret: Option<(&'a str, &'a str)>,
    /// The config the container takes, by id and name, where it takes one.
    pub config: Option<(&'a str, &'a str)>,
    /// The stack namespace value, where the service belongs to a stack.
    pub stack: Option<&'a str>,
    /// A placement constraint pinning the task to one node, where given.
    pub constraint: Option<String>,
    /// The container's arguments (the image's entrypoint takes them).
    pub args: &'a [&'a str],
}

/// `docker service create` of a one-task service (P11.S13): what
/// `docker stack deploy` would leave, asked of the daemon directly.
///
/// # Errors
///
/// When the daemon cannot create the service.
pub async fn create_stack_service(
    docker: &Docker,
    name: &str,
    image: &str,
    spec: &StackServiceSpec<'_>,
) -> Result<(), E2eError> {
    let StackServiceSpec { secret, config, stack, constraint, args } = spec;
    let secrets = secret.map(|(id, name)| {
        vec![TaskSpecContainerSpecSecrets {
            file: Some(TaskSpecContainerSpecFile {
                name: Some(name.to_owned()),
                uid: Some("0".to_owned()),
                gid: Some("0".to_owned()),
                mode: Some(0o444),
            }),
            secret_id: Some(id.to_owned()),
            secret_name: Some(name.to_owned()),
        }]
    });
    let configs = config.map(|(id, name)| {
        vec![TaskSpecContainerSpecConfigs {
            file: Some(TaskSpecContainerSpecFile1 {
                name: Some(name.to_owned()),
                uid: Some("0".to_owned()),
                gid: Some("0".to_owned()),
                mode: Some(0o444),
            }),
            runtime: None,
            config_id: Some(id.to_owned()),
            config_name: Some(name.to_owned()),
        }]
    });
    let labels = stack
        .map(|stack| HashMap::from([("com.docker.stack.namespace".to_owned(), stack.to_owned())]));
    docker
        .create_service(
            ServiceSpec {
                name: Some(name.to_owned()),
                labels,
                task_template: Some(TaskSpec {
                    container_spec: Some(TaskSpecContainerSpec {
                        image: Some(image.to_owned()),
                        args: Some(args.iter().map(|arg| (*arg).to_owned()).collect()),
                        secrets,
                        configs,
                        ..TaskSpecContainerSpec::default()
                    }),
                    placement: constraint.as_ref().map(|one| TaskSpecPlacement {
                        constraints: Some(vec![one.clone()]),
                        ..TaskSpecPlacement::default()
                    }),
                    ..TaskSpec::default()
                }),
                mode: Some(ServiceSpecMode {
                    replicated: Some(ServiceSpecModeReplicated { replicas: Some(1) }),
                    ..ServiceSpecMode::default()
                }),
                ..ServiceSpec::default()
            },
            None,
        )
        .await?;
    Ok(())
}

/// This node's id in its Swarm, as `docker node inspect self` answers.
///
/// # Errors
///
/// When the daemon cannot be asked, or is in no Swarm.
pub async fn swarm_node_id(docker: &Docker) -> Result<String, E2eError> {
    docker
        .info()
        .await?
        .swarm
        .and_then(|swarm| swarm.node_id)
        .ok_or_else(|| E2eError::Other("the node has no id".to_owned()))
}

/// How many nodes a Swarm holds, as `docker node ls` counts them.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn swarm_node_count(docker: &Docker) -> Result<usize, E2eError> {
    Ok(docker.list_nodes(None::<bollard::query_parameters::ListNodesOptions>).await?.len())
}

/// The Swarm join token of a manager daemon: the worker's unless `manager`.
///
/// # Errors
///
/// When the daemon cannot be asked, or answers no token.
pub async fn swarm_join_token(docker: &Docker, manager: bool) -> Result<String, E2eError> {
    let swarm = docker.inspect_swarm().await?;
    let tokens = swarm
        .join_tokens
        .ok_or_else(|| E2eError::Other("the Swarm answers no join tokens".to_owned()))?;
    let token = if manager { tokens.manager } else { tokens.worker };
    token.ok_or_else(|| E2eError::Other("the Swarm answers no such join token".to_owned()))
}

/// Join `docker` to the Swarm whose manager answers at `manager`
/// (`<address>:2377`), as `docker swarm join` does.
///
/// # Errors
///
/// When the daemon cannot be asked, or refuses the join.
pub async fn join_swarm(docker: &Docker, manager: &str, token: &str) -> Result<(), E2eError> {
    docker
        .join_swarm(SwarmJoinRequest {
            listen_addr: Some(format!("0.0.0.0:{SWARM_PORT}")),
            remote_addrs: Some(vec![manager.to_owned()]),
            join_token: Some(token.to_owned()),
            advertise_addr: None,
            data_path_addr: None,
        })
        .await?;
    Ok(())
}

/// Whether a daemon holds `image`, as `docker image inspect` answers.
///
/// # Errors
///
/// When the daemon cannot be asked for any other reason.
pub async fn image_present(docker: &Docker, image: &str) -> Result<bool, E2eError> {
    match docker.inspect_image(image).await {
        Ok(_) => Ok(true),
        Err(error) if is_not_found(&error) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Tag `source` as `dest` (a `<registry>/<repo>:<tag>` reference) and push it
/// with `username`/`password`, as `docker tag` and `docker push` do. The
/// push stream's errors are the failure, said in the words Docker used.
///
/// # Errors
///
/// When the daemon cannot tag, or the push answers an error.
pub async fn tag_and_push(
    docker: &Docker,
    source: &str,
    dest: &str,
    registry: &str,
    username: &str,
    password: &str,
) -> Result<(), E2eError> {
    let (repo, tag) = match dest.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => (repo.to_owned(), Some(tag.to_owned())),
        _ => (dest.to_owned(), None),
    };
    docker
        .tag_image(
            source,
            Some(bollard::query_parameters::TagImageOptions {
                repo: Some(repo.clone()),
                tag: tag.clone(),
            }),
        )
        .await?;
    let auth = Some(bollard::auth::DockerCredentials {
        serveraddress: Some(registry.to_owned()),
        username: Some(username.to_owned()),
        password: Some(password.to_owned()),
        ..Default::default()
    });
    let options = bollard::query_parameters::PushImageOptions { tag: tag.clone(), platform: None };
    let mut stream = docker.push_image(&repo, Some(options), auth);
    while let Some(event) = stream.next().await {
        let info = event?;
        if let Some(detail) = info.error_detail {
            return Err(E2eError::Other(format!(
                "pushing {dest} failed: {}",
                detail.message.unwrap_or_else(|| "Docker gave no message".to_owned())
            )));
        }
    }
    Ok(())
}

/// Pull `image` with `username`/`password` against `registry`, as
/// `docker pull` with a login does.
///
/// # Errors
///
/// When the pull cannot be finished, or Docker answers an error.
pub async fn pull_with_auth(
    docker: &Docker,
    image: &str,
    registry: &str,
    username: &str,
    password: &str,
) -> Result<(), E2eError> {
    let auth = Some(bollard::auth::DockerCredentials {
        serveraddress: Some(registry.to_owned()),
        username: Some(username.to_owned()),
        password: Some(password.to_owned()),
        ..Default::default()
    });
    let options = CreateImageOptionsBuilder::default().from_image(image).build();
    let mut stream = docker.create_image(Some(options), None, auth);
    while let Some(event) = stream.next().await {
        let info = event?;
        if let Some(detail) = info.error_detail {
            return Err(E2eError::Other(format!(
                "pulling {image} failed: {}",
                detail.message.unwrap_or_else(|| "Docker gave no message".to_owned())
            )));
        }
    }
    Ok(())
}

/// Make a named volume on a daemon, as `docker volume create` does.
///
/// # Errors
///
/// When the daemon cannot make it.
pub async fn create_volume(docker: &Docker, name: &str) -> Result<(), E2eError> {
    docker
        .create_volume(bollard::models::VolumeCreateRequest {
            name: Some(name.to_owned()),
            ..Default::default()
        })
        .await?;
    Ok(())
}

/// Remove a named volume from a daemon, forcefully.
///
/// # Errors
///
/// When the daemon cannot remove it.
pub async fn remove_volume(docker: &Docker, name: &str) -> Result<(), E2eError> {
    docker
        .remove_volume(
            name,
            Some(
                bollard::query_parameters::RemoveVolumeOptionsBuilder::default()
                    .force(true)
                    .build(),
            ),
        )
        .await?;
    Ok(())
}

/// The daemon's own version, as `docker version --format '{{.Server.Version}}'` prints it.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn daemon_version(docker: &Docker) -> Result<String, E2eError> {
    Ok(docker.version().await?.version.unwrap_or_default())
}

/// Start a throwaway registry (`registry:2`) on `docker`, published on all
/// interfaces.
///
/// The gateway address of the host daemon's default bridge network: what a
/// container inside a sibling container's daemon (the DinD host) reaches a
/// service on the runner host at (`RegistryRef::gateway`, the OIDC issuer).
///
/// # Errors
///
/// When the daemon reports no bridge network, or one that names no gateway.
pub async fn bridge_gateway(docker: &Docker) -> Result<String, E2eError> {
    let networks =
        docker.list_networks(Some(ListNetworksOptionsBuilder::default().build())).await?;
    let bridge = networks.iter().find(|network| network.name.as_deref() == Some("bridge"));
    let gateway = bridge
        .and_then(|network| network.id.as_deref())
        .ok_or_else(|| E2eError::Other("the host daemon reports no bridge network".to_owned()))?;
    let inspected = docker.inspect_network(gateway, None::<InspectNetworkOptions>).await?;
    inspected
        .ipam
        .and_then(|ipam| ipam.config)
        .and_then(|configs| configs.into_iter().find_map(|config| config.gateway))
        .ok_or_else(|| E2eError::Other("the bridge network names no gateway".to_owned()))
}

/// Says its published port and the default bridge's gateway address: the
/// loopback port for a process on this host, the gateway for a daemon in
/// a sibling container (the DinD host pushing to it).
///
/// # Errors
///
/// When the image cannot be pulled, the container cannot start, or the
/// bridge gateway cannot be read.
pub async fn start_registry(docker: &Docker, run_id: &str) -> Result<(u16, String), E2eError> {
    ensure_image(docker, "registry:2").await?;
    let name = format!("oxploy-e2e-{run_id}-registry");
    let bindings: HashMap<String, Option<Vec<PortBinding>>> = HashMap::from([(
        "5000/tcp".to_owned(),
        Some(vec![PortBinding {
            host_ip: Some("0.0.0.0".to_owned()),
            host_port: Some(String::new()),
        }]),
    )]);
    let config = ContainerCreateBody {
        image: Some("registry:2".to_owned()),
        labels: Some(HashMap::from([(RUN_LABEL.to_owned(), run_id.to_owned())])),
        host_config: Some(HostConfig { port_bindings: Some(bindings), ..HostConfig::default() }),
        ..ContainerCreateBody::default()
    };
    let options = CreateContainerOptionsBuilder::default().name(&name).build();
    let created = docker.create_container(Some(options), config).await?;
    docker
        .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
        .await?;
    let settings = network_settings(docker, &created.id).await?;
    let port = published_port(&settings, 5000).map_or(0, |addr| addr.port());
    let gateway_ip = bridge_gateway(docker).await?;
    Ok((port, gateway_ip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_on_a_network_is_reached_at_the_address_it_got_there() {
        let settings = NetworkSettings {
            networks: Some(HashMap::from([(
                "oxploy-e2e-run1".to_owned(),
                EndpointSettings {
                    ip_address: Some("172.18.0.2".to_owned()),
                    ..EndpointSettings::default()
                },
            )])),
            ..NetworkSettings::default()
        };
        assert_eq!(
            network_address(&settings, "oxploy-e2e-run1"),
            Some("172.18.0.2".parse::<IpAddr>().unwrap())
        );
        // Another network, no address, or none yet: nothing to reach.
        assert_eq!(network_address(&settings, "bridge"), None);
        assert_eq!(network_address(&NetworkSettings::default(), "oxploy-e2e-run1"), None);
        let starting = NetworkSettings {
            networks: Some(HashMap::from([(
                "oxploy-e2e-run1".to_owned(),
                EndpointSettings::default(),
            )])),
            ..NetworkSettings::default()
        };
        assert_eq!(network_address(&starting, "oxploy-e2e-run1"), None);
    }

    #[test]
    fn a_container_that_publishes_nothing_is_reached_on_its_network_only() {
        let binding = Some(vec![PortBinding {
            host_ip: Some("127.0.0.1".to_owned()),
            host_port: Some("41001".to_owned()),
        }]);
        // Node B: the image exposes two ports, and neither is published; it is on the test network alone.
        let node_b = NetworkSettings {
            ports: Some(HashMap::from([
                ("2375/tcp".to_owned(), None),
                ("2376/tcp".to_owned(), None),
            ])),
            networks: Some(HashMap::from([(
                "oxploy-e2e-run1".to_owned(),
                EndpointSettings::default(),
            )])),
            ..NetworkSettings::default()
        };
        let (published, networks) = reachable_at(&node_b);
        assert_eq!(published, Vec::<String>::new());
        assert_eq!(networks, ["oxploy-e2e-run1"]);
        // Node A: two ports on the host's loopback, on the daemon's default network.
        let node_a = NetworkSettings {
            ports: Some(HashMap::from([
                ("80/tcp".to_owned(), binding.clone()),
                ("2375/tcp".to_owned(), binding),
                ("2376/tcp".to_owned(), None),
            ])),
            networks: Some(HashMap::from([
                ("bridge".to_owned(), EndpointSettings::default()),
                ("oxploy-e2e-run1".to_owned(), EndpointSettings::default()),
            ])),
            ..NetworkSettings::default()
        };
        let (published, networks) = reachable_at(&node_a);
        assert_eq!(published, ["2375/tcp", "80/tcp"]);
        assert_eq!(networks, ["bridge", "oxploy-e2e-run1"]);
        assert_eq!(
            reachable_at(&NetworkSettings::default()),
            (Vec::<String>::new(), Vec::<String>::new())
        );
    }

    /// Node B has no Swarm until something starts one there. Asking what it
    /// holds must then answer "no services", as `docker ps` would, and not
    /// refuse the whole question.
    #[test]
    fn a_daemon_without_swarm_holds_no_services_rather_than_refusing() {
        let refusal =
            |status_code: u16, message: &str| bollard::errors::Error::DockerResponseServerError {
                status_code,
                message: message.to_owned(),
            };
        let not_a_manager = "This node is not a swarm manager. Use \"docker swarm init\" or \"docker swarm join\" to connect this node to swarm and try again.";
        assert!(is_no_swarm(&refusal(503, not_a_manager)));
        // The same status for another reason is not that, and neither is another status with these words: both are reported.
        assert!(!is_no_swarm(&refusal(503, "node is unhealthy")));
        assert!(!is_no_swarm(&refusal(404, not_a_manager)));
    }

    #[test]
    fn the_label_filter_selects_exactly_one_run() {
        assert_eq!(
            label_filter("run1"),
            HashMap::from([("label".to_owned(), vec!["oxploy-e2e.run=run1".to_owned()])])
        );
    }

    #[test]
    fn a_failing_exec_reports_its_exit_code_and_output() {
        let result =
            ExecResult { exit_code: Some(3), stdout: "out".to_owned(), stderr: "err".to_owned() };
        assert!(!result.succeeded());
        assert!(!result.output_contains(" 200 "));
        let ok = ExecResult {
            exit_code: Some(0),
            stdout: "  HTTP/1.1 200 OK\n".to_owned(),
            stderr: String::new(),
        };
        assert!(ok.succeeded());
        assert!(ok.output_contains(" 200 "));
        assert!(!ExecResult::default().succeeded());
    }

    #[test]
    fn a_service_is_summed_up_like_docker_service_ls() {
        let mut details = ServiceDetails {
            running: 1,
            active: 0,
            limits: Some(Limit {
                nano_cpus: Some(500_000_000),
                memory_bytes: Some(256 * 1024 * 1024),
                pids: None,
            }),
            env: vec!["PATH=/usr/bin".to_owned()],
            image: Some("traefik/whoami:v1.10".to_owned()),
            tasks: Vec::new(),
        };
        assert_eq!(details.replicas(), "1/0");
        assert!(details.has_limits());
        details.limits = Some(Limit::default());
        assert!(!details.has_limits());
        details.limits = None;
        assert!(!details.has_limits());
        details.running = 0;
        details.active = 1;
        assert_eq!(details.replicas(), "0/1");
    }

    #[test]
    fn a_task_without_a_name_is_still_told_apart() {
        let mut task = Task {
            name: Some("oxploy-whoami.1.abc".to_owned()),
            slot: Some(1),
            desired_state: Some(TaskState::RUNNING),
            ..Task::default()
        };
        assert_eq!(task_line("oxploy-whoami", &task).name, "oxploy-whoami.1.abc");
        assert_eq!(task_line("oxploy-whoami", &task).desired, "running");
        assert_eq!(task_line("oxploy-whoami", &task).limits, None, "no spec, no limits");
        // The Docker 29.10.0 daemon of the test bed listed its tasks without a name.
        task.name = None;
        task.id = Some("0123456789abcdef".to_owned());
        let line = task_line("oxploy-whoami", &task);
        assert_eq!(line.name, "oxploy-whoami.1.01234567");
        assert_eq!(line.state, "");
    }

    #[test]
    fn a_service_without_tasks_reads_as_zero_replicas() {
        let details = ServiceDetails::default();
        assert_eq!(details.replicas(), "0/0");
        assert!(!details.has_limits());
        assert_eq!(details.image, None);
    }

    /// One task as the daemon lists it, turned into the line the checks read.
    fn task_named(name: &str, state: TaskState, limits: Option<Limit>) -> TaskLine {
        task_line(
            "oxploy-app",
            &Task {
                name: Some(name.to_owned()),
                desired_state: Some(TaskState::RUNNING),
                status: Some(bollard::models::TaskStatus {
                    state: Some(state),
                    ..Default::default()
                }),
                spec: Some(bollard::models::TaskSpec {
                    resources: Some(bollard::models::TaskSpecResources {
                        limits,
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Task::default()
            },
        )
    }

    #[test]
    fn the_limits_are_read_off_the_running_tasks_themselves() {
        let expected =
            Limit { nano_cpus: Some(500_000_000), memory_bytes: Some(268_435_456), pids: None };
        let mut details = ServiceDetails {
            tasks: vec![
                task_named("oxploy-app.1.old", TaskState::SHUTDOWN, None),
                task_named("oxploy-app.1.new", TaskState::RUNNING, Some(expected.clone())),
            ],
            ..ServiceDetails::default()
        };
        // The task that is on its way out does not count: what runs is what the limits must be on.
        assert_eq!(details.running_tasks_have_limits(&expected), Ok(()));

        details.tasks =
            vec![task_named("oxploy-app.1.new", TaskState::STARTING, Some(expected.clone()))];
        assert_eq!(
            details.running_tasks_have_limits(&expected),
            Err("no task is running (0/0 replicas)".to_owned())
        );

        details.tasks = vec![task_named("oxploy-app.1.new", TaskState::RUNNING, None)];
        assert_eq!(
            details.running_tasks_have_limits(&expected),
            Err("task oxploy-app.1.new has no limits".to_owned())
        );

        // Limits on the template alone are not limits on the task.
        details.limits = Some(expected.clone());
        details.tasks = vec![task_named(
            "oxploy-app.1.new",
            TaskState::RUNNING,
            Some(Limit { nano_cpus: None, memory_bytes: Some(1024), pids: None }),
        )];
        assert_eq!(
            details.running_tasks_have_limits(&expected),
            Err("task oxploy-app.1.new has no NanoCPUs and 1024 bytes of memory".to_owned())
        );
    }

    #[test]
    fn an_inventory_names_what_carries_the_needle_with_its_kind() {
        let inventory = Inventory {
            services: vec!["oxploy-whoami".to_owned(), "oxploy-network".to_owned()],
            containers: vec!["oxploy-whoami.1.abc".to_owned(), "oxploy-e2e-run1-dind".to_owned()],
            volumes: vec!["whoami-data".to_owned()],
            networks: vec!["oxploy-network".to_owned(), "ingress".to_owned()],
        };
        assert_eq!(
            inventory.named("whoami"),
            ["service oxploy-whoami", "container oxploy-whoami.1.abc", "volume whoami-data",]
        );
        assert_eq!(inventory.named("nothing"), Vec::<String>::new());
        assert_eq!(Inventory::default().named(""), Vec::<String>::new());
    }

    #[test]
    fn docker_enums_are_named_as_the_cli_names_them() {
        assert_eq!(lowercase(Some(TaskState::RUNNING)), "running");
        assert_eq!(lowercase(None::<TaskState>), "");
    }

    #[test]
    fn a_published_port_is_reached_on_loopback_at_the_port_the_daemon_picked() {
        let settings = NetworkSettings {
            ports: Some(HashMap::from([(
                "2375/tcp".to_owned(),
                Some(vec![PortBinding {
                    host_ip: Some("127.0.0.1".to_owned()),
                    host_port: Some("41001".to_owned()),
                }]),
            )])),
            ..NetworkSettings::default()
        };
        assert_eq!(
            published_port(&settings, 2375),
            Some("127.0.0.1:41001".parse::<SocketAddr>().unwrap())
        );
        // The daemon reports `0.0.0.0` for a port bound on every interface; the runner still uses loopback.
        let any = NetworkSettings {
            ports: Some(HashMap::from([(
                "80/tcp".to_owned(),
                Some(vec![PortBinding {
                    host_ip: Some("0.0.0.0".to_owned()),
                    host_port: Some("41002".to_owned()),
                }]),
            )])),
            ..NetworkSettings::default()
        };
        assert_eq!(
            published_port(&any, 80),
            Some("127.0.0.1:41002".parse::<SocketAddr>().unwrap())
        );
        assert_eq!(published_port(&settings, 80), None);
        assert_eq!(published_port(&NetworkSettings::default(), 2375), None);
    }
}
