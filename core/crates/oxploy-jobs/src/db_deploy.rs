//! Managed database container deployment worker (P02.S03).
//!
//! Runs the container of every engine [`Engine`] names, from the durable `job` queue, so image
//! pulls and container creation survive client disconnects and server restarts. The engine says
//! which image variables, which command and which health check the container gets (P07.S02).

use std::collections::HashMap;
use std::time::Duration;

use bollard::models::{HealthConfig, HealthStatusEnum};
use oxploy_infra::databases::{
    Engine, EngineSecrets, SqldSecrets, find_database, set_database_status,
};
use oxploy_infra::db::entities::enums::{ApplicationStatus, SqldNode};
use oxploy_infra::docker::{ContainerResourceLimits, ContainerRunConfig, DockerClient};
use oxploy_infra::server::ServerContext;
use sea_orm::DatabaseConnection;
use tokio::time::sleep;
use tracing::{debug, info, instrument};

use crate::job::DatabaseDeployJob;
use crate::{JobError, JobResult, secrets};

/// Execute a queued database container deployment.
///
/// Loads credentials from the database record at execution time (never from
/// the job payload), resolves the target [`ServerContext`], pulls the image,
/// creates or recreates the container on the owning server, and updates the
/// database entity's `application_status`.
///
/// # Errors
///
/// Returns [`JobError`] if the database record is missing, the target server
/// cannot be resolved, secret decryption fails, or Docker image pull /
/// container start fails.
#[instrument(skip_all, fields(deployment_id = %job.deployment_id, database_type = ?job.database_type, database_id = %job.database_id, server_id = ?job.server_id))]
pub async fn run_database_deploy(db: &DatabaseConnection, job: DatabaseDeployJob) -> JobResult<()> {
    info!("starting queued database deployment");
    deploy_database(db, job.database_type, &job.database_id, job.server_id.as_deref()).await
}

/// Deploy the database `id` of `engine`: its status reads `running` while its container starts,
/// then `done` once the engine answers its health check, and `error` when anything failed.
///
/// Every failure after the status first left `idle` sets it to `error`. A deploy that could not
/// decrypt the row's password used to leave it `running` for good.
async fn deploy_database(
    db: &DatabaseConnection,
    engine: Engine,
    id: &str,
    job_server_id: Option<&str>,
) -> JobResult<()> {
    let item = find_database(db, engine, id).await?.ok_or_else(|| JobError::NotFound {
        resource_type: engine.slug().to_owned(),
        id: id.to_owned(),
    })?;

    set_database_status(db, engine, id, ApplicationStatus::Running).await?;

    let result = start_container(db, engine, &item, job_server_id).await;
    let final_status =
        if result.is_ok() { ApplicationStatus::Done } else { ApplicationStatus::Error };
    let _ = set_database_status(db, engine, id, final_status).await;
    result
}

async fn ensure_db_network(
    docker: &DockerClient,
    target_network: &crate::deploy::ResolvedTargetNetwork,
) {
    let driver = match target_network.driver {
        Some(d) => d,
        None => {
            if docker.is_swarm_active().await.unwrap_or(false) {
                "overlay"
            } else {
                "bridge"
            }
        }
    };
    if let Err(e) = docker
        .ensure_network(
            &target_network.name,
            driver,
            target_network.internal,
            target_network.attachable,
        )
        .await
    {
        debug!(network = %target_network.name, driver, error = %e, "database network ensure skipped");
    }
    if target_network.is_custom {
        docker.connect_proxy_containers_to_network(&target_network.name).await;
    }
}

fn append_extra_env(env: &mut HashMap<String, String>, extra_env: Option<&str>) {
    if let Some(extra) = extra_env {
        for line in extra.lines() {
            if let Some((k, v)) = line.split_once('=') {
                env.insert(k.trim().to_owned(), v.trim().to_owned());
            }
        }
    }
}

fn decrypt_secret(value: &str) -> JobResult<String> {
    secrets::decrypt_stored(value).map_err(|e| JobError::DeployFailed(e.to_string()))
}

fn build_db_resources(
    cpu_limit: Option<&str>,
    memory_limit: Option<&str>,
    memory_reservation: Option<&str>,
) -> ContainerResourceLimits {
    ContainerResourceLimits {
        nano_cpus: cpu_limit
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| oxploy_domain::swarm::parse_cpu_nano_cpus(s).ok())
            .filter(|&n| n > 0),
        memory_bytes: memory_limit
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| oxploy_domain::swarm::parse_memory_bytes(s).ok()),
        memory_reservation_bytes: memory_reservation
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| oxploy_domain::swarm::parse_memory_bytes(s).ok()),
    }
}

fn parse_db_command_and_args(
    command: Option<&str>,
    args: Option<&serde_json::Value>,
) -> JobResult<(Vec<String>, Vec<String>)> {
    let entrypoint = match command.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => oxploy_domain::command::parse_command(raw)
            .map_err(|e| JobError::DeployFailed(format!("invalid database command: {e}")))?,
        None => Vec::new(),
    };
    let cmd = match args {
        Some(raw) => oxploy_domain::command::parse_args_json(raw)
            .map_err(|e| JobError::DeployFailed(format!("invalid database args: {e}")))?,
        None => Vec::new(),
    };
    Ok((entrypoint, cmd))
}

struct ContainerSpec<'a> {
    app_name: &'a str,
    docker_image: &'a str,
    env: HashMap<String, String>,
    labels: HashMap<String, String>,
    binds: Vec<String>,
    port_bindings: Vec<(u16, u16, &'static str)>,
    entrypoint: Vec<String>,
    cmd: Vec<String>,
    resources: ContainerResourceLimits,
    target_network: &'a crate::deploy::ResolvedTargetNetwork,
    health_check: HealthConfig,
}

/// How long a database container gets to pass its health check after Docker started it.
///
/// On the Docker test bed (a software-emulated VM) MariaDB opened its port 72 s after its
/// container started on a quiet host, and 281 s under load.
pub const START_TIMEOUT: Duration = Duration::from_secs(600);

/// How often a deploy reads its container's health while it waits.
const HEALTH_POLL: Duration = Duration::from_secs(2);

/// How many log lines a failed first start repeats, and how long each of them is.
const FAILED_START_LOG_LINES: u64 = 3;
const FAILED_START_LOG_CHARS: usize = 160;

/// The ports `sqld` listens on for the inter-node gRPC and the admin API; its HTTP port is the
/// engine's own.
const LIBSQL_GRPC_PORT: u16 = 5001;
const LIBSQL_ADMIN_PORT: u16 = 5000;

/// The health check of an engine's container, as Docker takes it.
fn health_check(engine: Engine) -> HealthConfig {
    HealthConfig {
        test: Some(engine.health_check().test.iter().map(|part| (*part).to_owned()).collect()),
        interval: Some(5_000),
        timeout: Some(5_000),
        retries: Some(3),
        start_period: Some(300_000),
        start_interval: None,
    }
}

/// Wait until the container Docker started passes its health check.
///
/// # Errors
///
/// With [`JobError::DeployFailed`] when the container stopped before it was healthy, which is a
/// first start that failed; when it was still not healthy [`START_TIMEOUT`] after it started; or
/// when it carries no health check and so can never be.
async fn wait_healthy(docker: &DockerClient, app_name: &str) -> JobResult<()> {
    let deadline = tokio::time::Instant::now() + START_TIMEOUT;
    let mut last_probe = String::from("no probe has run yet");
    loop {
        let inspect = docker.inspect_container(app_name).await?;
        let state = inspect.state.ok_or_else(|| {
            JobError::DeployFailed(format!("container {app_name} reports no state"))
        })?;
        if !state.running.unwrap_or(false) {
            let log = docker
                .container_log_tail(app_name, FAILED_START_LOG_LINES)
                .await
                .unwrap_or_default();
            let last: Vec<String> = log
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| line.chars().take(FAILED_START_LOG_CHARS).collect::<String>())
                .collect();
            return Err(JobError::DeployFailed(format!(
                "the first start of {app_name} failed: its container stopped with exit code {} \
                 before it was healthy; its last log lines: {}",
                state.exit_code.unwrap_or_default(),
                last.join(" | ")
            )));
        }
        let health = state.health;
        match health.as_ref().and_then(|health| health.status) {
            Some(HealthStatusEnum::HEALTHY) => {
                info!(container = app_name, "database container passed its health check");
                return Ok(());
            }
            Some(_) => {
                if let Some(probe) =
                    health.and_then(|health| health.log).and_then(|log| log.last().cloned())
                {
                    last_probe = probe.output.unwrap_or_else(|| {
                        format!("exit code {}", probe.exit_code.unwrap_or_default())
                    });
                }
            }
            None => {
                return Err(JobError::DeployFailed(format!(
                    "container {app_name} has no health check, so it can never report healthy"
                )));
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(JobError::DeployFailed(format!(
                "{app_name} was still not healthy {} s after it started; its last health check \
                 said: {}",
                START_TIMEOUT.as_secs(),
                last_probe.trim()
            )));
        }
        sleep(HEALTH_POLL).await;
    }
}

/// A stored external port as the port Docker publishes, when it is one.
fn published_port(port: Option<i32>) -> Option<u16> {
    port.and_then(|port| u16::try_from(port).ok())
}

/// Pull the image, start the container with its health check, and wait until it is healthy.
async fn pull_start_and_wait_healthy(
    docker: &DockerClient,
    spec: ContainerSpec<'_>,
) -> JobResult<()> {
    ensure_db_network(docker, spec.target_network).await;
    docker.pull_image_blocking(spec.docker_image).await?;
    let network_name = spec.target_network.name.as_str();
    let cfg = ContainerRunConfig {
        name: spec.app_name,
        image: spec.docker_image,
        env: spec.env.clone(),
        labels: spec.labels.clone(),
        binds: spec.binds.clone(),
        port_bindings: spec.port_bindings.clone(),
        network: Some(network_name),
        restart_policy: None,
        entrypoint: spec.entrypoint.clone(),
        cmd: spec.cmd.clone(),
        resources: spec.resources.clone(),
        health_check: Some(spec.health_check.clone()),
    };
    match docker.create_and_start_configured(cfg).await {
        Ok(_) => Ok(()),
        Err(oxploy_infra::error::InfraError::Docker(
            bollard::errors::Error::DockerResponseServerError { status_code: 409, .. },
        )) => {
            let _ = docker.remove_container(spec.app_name, true).await;
            docker
                .create_and_start_configured(ContainerRunConfig {
                    name: spec.app_name,
                    image: spec.docker_image,
                    env: spec.env,
                    labels: spec.labels,
                    binds: spec.binds,
                    port_bindings: spec.port_bindings,
                    network: Some(network_name),
                    restart_policy: None,
                    entrypoint: spec.entrypoint,
                    cmd: spec.cmd,
                    resources: spec.resources,
                    health_check: Some(spec.health_check),
                })
                .await?;
            Ok(())
        }
        Err(e) => Err(JobError::Infra(e)),
    }?;
    wait_healthy(docker, spec.app_name).await
}

/// Build what the container of `item` runs with, start it, and wait until it is healthy.
async fn start_container(
    db: &DatabaseConnection,
    engine: Engine,
    item: &oxploy_infra::databases::DatabaseRecord,
    job_server_id: Option<&str>,
) -> JobResult<()> {
    let id = item.id.as_str();
    let target_server_id = job_server_id.or(item.server_id.as_deref());
    let server_ctx = ServerContext::resolve(db, target_server_id).await?;
    let password = decrypt_secret(&item.database_password)?;
    let root_password = match item.database_root_password.as_deref() {
        Some(stored) => Some(decrypt_secret(stored)?),
        None => None,
    };
    let replica = matches!(item.sqld_node, SqldNode::Replica);
    // Only a replica reads the primary's address, and the image's entrypoint stops at once
    // without it.
    let sqld = if engine == Engine::Libsql {
        let primary_url =
            item.sqld_primary_url.as_deref().map(str::trim).filter(|url| !url.is_empty());
        if replica && primary_url.is_none() {
            return Err(JobError::DeployFailed(format!(
                "libsql {id} is a replica and has no sqld_primary_url: the gRPC address of its \
                 primary, such as http://primary:5001"
            )));
        }
        Some(SqldSecrets {
            replica,
            primary_url,
            // The image starts no admin API unless it is told where to listen. That API takes no
            // password of its own, so it is started only for a database that publishes the port.
            admin_api: item.external_admin_port.is_some(),
        })
    } else {
        None
    };

    let mut env: HashMap<String, String> = engine
        .env(&EngineSecrets {
            database_name: item.database_name.as_deref(),
            database_user: item.database_user.as_deref(),
            password: &password,
            root_password: root_password.as_deref(),
            sqld,
        })
        .into_iter()
        .collect();
    append_extra_env(&mut env, item.env.as_deref());

    let mut labels = HashMap::new();
    labels.insert("com.oxploy.type".into(), engine.slug().to_owned());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    let mut port_bindings: Vec<(u16, u16, &'static str)> = Vec::new();
    if let (Some(host), Some(internal)) =
        (published_port(item.external_port), engine.internal_port())
    {
        port_bindings.push((host, internal, "tcp"));
    }
    // A replica has no gRPC listener: what is written to it goes to its primary's.
    if engine == Engine::Libsql {
        if !replica && let Some(port) = published_port(item.external_grpc_port) {
            port_bindings.push((port, LIBSQL_GRPC_PORT, "tcp"));
        }
        if let Some(port) = published_port(item.external_admin_port) {
            port_bindings.push((port, LIBSQL_ADMIN_PORT, "tcp"));
        }
    }
    let binds = vec![format!("{}-data:{}", item.app_name, engine.volume_path())];

    let stored_args = item.args.as_ref().filter(|_| engine.has_args());
    let (entrypoint, cmd) = match parse_db_command_and_args(item.command.as_deref(), stored_args) {
        Ok(parsed) => parsed,
        Err(e) => return Err(e),
    };
    // The Redis family takes its password on the command line, unless the database set one.
    let cmd = if entrypoint.is_empty() && engine.requires_pass_on_command_line() {
        engine.server_command(&password, cmd)
    } else {
        cmd
    };

    let target_network = crate::deploy::resolve_target_network_for_server(
        db,
        item.network_id.as_deref(),
        server_ctx.server_id(),
    )
    .await?;

    pull_start_and_wait_healthy(
        server_ctx.docker(),
        ContainerSpec {
            app_name: &item.app_name,
            docker_image: &item.docker_image,
            env,
            labels,
            binds,
            port_bindings,
            entrypoint,
            cmd,
            resources: build_db_resources(
                item.cpu_limit.as_deref(),
                item.memory_limit.as_deref(),
                item.memory_reservation.as_deref(),
            ),
            target_network: &target_network,
            health_check: health_check(engine),
        },
    )
    .await
}
