//! Docker helpers for two daemons.
//!
//! The host's daemon runs the throwaway containers. The one inside
//! `docker:dind` is the daemon the product under test uses. Everything goes
//! through the Docker API: the runner never shells out to a `docker` CLI.

use std::collections::HashMap;
use std::net::SocketAddr;

use bollard::Docker;
use bollard::container::LogOutput;
use bollard::exec::{CreateExecOptions, StartExecResults};
use bollard::models::{
    ContainerCreateBody, EndpointSettings, HostConfig, Limit, NetworkSettings, NetworkingConfig,
    PortBinding, Task, TaskState,
};
use bollard::query_parameters::{
    AttachContainerOptionsBuilder, CreateContainerOptionsBuilder, CreateImageOptionsBuilder,
    ListContainersOptionsBuilder, ListNetworksOptionsBuilder, ListServicesOptionsBuilder,
    ListTasksOptionsBuilder, ListVolumesOptionsBuilder, RemoveContainerOptionsBuilder,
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
}

/// A started throwaway container.
#[derive(Debug, Clone)]
pub struct Throwaway {
    /// Its name: `oxploy-e2e-<run id>-<role>`.
    pub name: String,
    /// Where the runner reaches each published port.
    pub ports: HashMap<u16, SocketAddr>,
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
                    host_port: Some(String::new()),
                }]),
            )
        })
        .collect();
    let config = ContainerCreateBody {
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
        ..ContainerCreateBody::default()
    };
    let options = CreateContainerOptionsBuilder::default().name(&name).build();
    let created = docker.create_container(Some(options), config).await?;
    docker
        .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
        .await?;
    let inspect = docker
        .inspect_container(&created.id, None::<bollard::query_parameters::InspectContainerOptions>)
        .await?;
    let settings = inspect
        .network_settings
        .as_ref()
        .ok_or_else(|| E2eError::Other(format!("container {name} reports no network settings")))?;
    let ports = spec
        .ports
        .iter()
        .filter_map(|port| Some((*port, published_port(settings, *port)?)))
        .collect();
    Ok(Throwaway { name, ports })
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
/// nothing behind.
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
    let services =
        docker.list_services(Some(ListServicesOptionsBuilder::default().build())).await?;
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
        Err(error) if is_not_found(&error) => return Ok(None),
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
    let services =
        docker.list_services(Some(ListServicesOptionsBuilder::default().build())).await?;
    Ok(services.into_iter().filter_map(|service| service.spec.and_then(|spec| spec.name)).collect())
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
    Ok(docker
        .list_containers(Some(options))
        .await?
        .into_iter()
        .next()
        .and_then(|container| container.id))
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

/// Remove every container of a run, with its volumes. Returns the names
/// removed and the removals that failed; it goes on after a failure so one
/// stuck container cannot hide the others.
pub async fn remove_run(docker: &Docker, run_id: &str) -> (Vec<String>, Vec<String>) {
    let mut removed = Vec::new();
    let mut failures = Vec::new();
    let listed = match leftovers(docker, run_id).await {
        Ok(names) => names,
        Err(error) => {
            return (
                removed,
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
    (removed, failures)
}

#[cfg(test)]
mod tests {
    use super::*;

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
