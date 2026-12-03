//! Managed database container deployment worker (P02.S03).
//!
//! Runs PostgreSQL, MySQL, MariaDB, MongoDB, Redis, and LibSQL container
//! deployments from the durable `job` queue so image pulls and container
//! creation survive client disconnects and server restarts.

use std::collections::HashMap;

use oxploy_infra::db::entities::enums::{ApplicationStatus, SqldNode};
use oxploy_infra::db::services::infra::{
    find_libsql_by_id, find_mariadb_by_id, find_mongo_by_id, find_mysql_by_id, find_postgres_by_id,
    find_redis_by_id, update_libsql_status, update_mariadb_status, update_mongo_status,
    update_mysql_status, update_postgres_status, update_redis_status,
};
use oxploy_infra::docker::{ContainerResourceLimits, ContainerRunConfig, DockerClient};
use oxploy_infra::server::ServerContext;
use sea_orm::DatabaseConnection;
use tracing::{debug, info, instrument};

use crate::job::{DatabaseDeployJob, DatabaseDeployType};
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
    let server_id = job.server_id.as_deref();
    match job.database_type {
        DatabaseDeployType::Postgres => deploy_postgres(db, &job.database_id, server_id).await,
        DatabaseDeployType::Mysql => deploy_mysql(db, &job.database_id, server_id).await,
        DatabaseDeployType::Mariadb => deploy_mariadb(db, &job.database_id, server_id).await,
        DatabaseDeployType::Mongo => deploy_mongo(db, &job.database_id, server_id).await,
        DatabaseDeployType::Redis => deploy_redis(db, &job.database_id, server_id).await,
        DatabaseDeployType::Libsql => deploy_libsql(db, &job.database_id, server_id).await,
    }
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

fn encode_base64_standard(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        out.push(if chunk.len() > 1 { char::from(TABLE[((n >> 6) & 0x3f) as usize]) } else { '=' });
        out.push(if chunk.len() > 2 { char::from(TABLE[(n & 0x3f) as usize]) } else { '=' });
    }
    out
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
}

async fn pull_and_start_container(docker: &DockerClient, spec: ContainerSpec<'_>) -> JobResult<()> {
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
                })
                .await?;
            Ok(())
        }
        Err(e) => Err(JobError::Infra(e)),
    }
}

async fn deploy_postgres(
    db: &DatabaseConnection,
    id: &str,
    job_server_id: Option<&str>,
) -> JobResult<()> {
    let item = find_postgres_by_id(db, id).await?.ok_or_else(|| JobError::NotFound {
        resource_type: "postgres".into(),
        id: id.to_owned(),
    })?;

    update_postgres_status(db, id, ApplicationStatus::Running).await?;

    let target_server_id = job_server_id.or(item.server_id.as_deref());
    let server_ctx = match ServerContext::resolve(db, target_server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = update_postgres_status(db, id, ApplicationStatus::Error).await;
            return Err(JobError::Infra(e));
        }
    };

    let mut env = HashMap::new();
    env.insert("POSTGRES_DB".into(), item.database_name.clone());
    env.insert("POSTGRES_USER".into(), item.database_user.clone());
    env.insert("POSTGRES_PASSWORD".into(), decrypt_secret(&item.database_password)?);
    append_extra_env(&mut env, item.env.as_deref());

    let mut labels = HashMap::new();
    labels.insert("com.oxploy.type".into(), "postgres".into());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    let port_bindings: Vec<(u16, u16, &str)> = item
        .external_port
        .and_then(|p| u16::try_from(p).ok())
        .map_or_default(|p| vec![(p, 5432, "tcp")]);
    let binds = vec![format!("{}-data:/var/lib/postgresql/data", item.app_name)];
    let (entrypoint, cmd) =
        match parse_db_command_and_args(item.command.as_deref(), item.args.as_ref()) {
            Ok(parsed) => parsed,
            Err(e) => {
                let _ = update_postgres_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let target_network = match crate::deploy::resolve_target_network_for_server(
        db,
        item.network_id.as_deref(),
        server_ctx.server_id(),
    )
    .await
    {
            Ok(net) => net,
            Err(e) => {
                let _ = update_postgres_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let res = pull_and_start_container(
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
        },
    )
    .await;

    let final_status = if res.is_ok() { ApplicationStatus::Done } else { ApplicationStatus::Error };
    let _ = update_postgres_status(db, id, final_status).await;
    res
}

async fn deploy_mysql(
    db: &DatabaseConnection,
    id: &str,
    job_server_id: Option<&str>,
) -> JobResult<()> {
    let item = find_mysql_by_id(db, id)
        .await?
        .ok_or_else(|| JobError::NotFound { resource_type: "mysql".into(), id: id.to_owned() })?;

    update_mysql_status(db, id, ApplicationStatus::Running).await?;

    let target_server_id = job_server_id.or(item.server_id.as_deref());
    let server_ctx = match ServerContext::resolve(db, target_server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = update_mysql_status(db, id, ApplicationStatus::Error).await;
            return Err(JobError::Infra(e));
        }
    };

    let mut env = HashMap::new();
    env.insert("MYSQL_DATABASE".into(), item.database_name.clone());
    env.insert("MYSQL_USER".into(), item.database_user.clone());
    env.insert("MYSQL_PASSWORD".into(), decrypt_secret(&item.database_password)?);
    env.insert("MYSQL_ROOT_PASSWORD".into(), decrypt_secret(&item.database_root_password)?);
    append_extra_env(&mut env, item.env.as_deref());

    let mut labels = HashMap::new();
    labels.insert("com.oxploy.type".into(), "mysql".into());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    let port_bindings: Vec<(u16, u16, &str)> = item
        .external_port
        .and_then(|p| u16::try_from(p).ok())
        .map_or_default(|p| vec![(p, 3306, "tcp")]);
    let binds = vec![format!("{}-data:/var/lib/mysql", item.app_name)];
    let (entrypoint, cmd) =
        match parse_db_command_and_args(item.command.as_deref(), item.args.as_ref()) {
            Ok(parsed) => parsed,
            Err(e) => {
                let _ = update_mysql_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let target_network = match crate::deploy::resolve_target_network_for_server(
        db,
        item.network_id.as_deref(),
        server_ctx.server_id(),
    )
    .await
    {
            Ok(net) => net,
            Err(e) => {
                let _ = update_mysql_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let res = pull_and_start_container(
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
        },
    )
    .await;

    let final_status = if res.is_ok() { ApplicationStatus::Done } else { ApplicationStatus::Error };
    let _ = update_mysql_status(db, id, final_status).await;
    res
}

async fn deploy_mariadb(
    db: &DatabaseConnection,
    id: &str,
    job_server_id: Option<&str>,
) -> JobResult<()> {
    let item = find_mariadb_by_id(db, id)
        .await?
        .ok_or_else(|| JobError::NotFound { resource_type: "mariadb".into(), id: id.to_owned() })?;

    update_mariadb_status(db, id, ApplicationStatus::Running).await?;

    let target_server_id = job_server_id.or(item.server_id.as_deref());
    let server_ctx = match ServerContext::resolve(db, target_server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = update_mariadb_status(db, id, ApplicationStatus::Error).await;
            return Err(JobError::Infra(e));
        }
    };

    let mut env = HashMap::new();
    env.insert("MARIADB_DATABASE".into(), item.database_name.clone());
    env.insert("MARIADB_USER".into(), item.database_user.clone());
    env.insert("MARIADB_PASSWORD".into(), decrypt_secret(&item.database_password)?);
    env.insert("MARIADB_ROOT_PASSWORD".into(), decrypt_secret(&item.database_root_password)?);
    append_extra_env(&mut env, item.env.as_deref());

    let mut labels = HashMap::new();
    labels.insert("com.oxploy.type".into(), "mariadb".into());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    let port_bindings: Vec<(u16, u16, &str)> = item
        .external_port
        .and_then(|p| u16::try_from(p).ok())
        .map_or_default(|p| vec![(p, 3306, "tcp")]);
    let binds = vec![format!("{}-data:/var/lib/mysql", item.app_name)];
    let (entrypoint, cmd) =
        match parse_db_command_and_args(item.command.as_deref(), item.args.as_ref()) {
            Ok(parsed) => parsed,
            Err(e) => {
                let _ = update_mariadb_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let target_network = match crate::deploy::resolve_target_network_for_server(
        db,
        item.network_id.as_deref(),
        server_ctx.server_id(),
    )
    .await
    {
            Ok(net) => net,
            Err(e) => {
                let _ = update_mariadb_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let res = pull_and_start_container(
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
        },
    )
    .await;

    let final_status = if res.is_ok() { ApplicationStatus::Done } else { ApplicationStatus::Error };
    let _ = update_mariadb_status(db, id, final_status).await;
    res
}

async fn deploy_mongo(
    db: &DatabaseConnection,
    id: &str,
    job_server_id: Option<&str>,
) -> JobResult<()> {
    let item = find_mongo_by_id(db, id)
        .await?
        .ok_or_else(|| JobError::NotFound { resource_type: "mongo".into(), id: id.to_owned() })?;

    update_mongo_status(db, id, ApplicationStatus::Running).await?;

    let target_server_id = job_server_id.or(item.server_id.as_deref());
    let server_ctx = match ServerContext::resolve(db, target_server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = update_mongo_status(db, id, ApplicationStatus::Error).await;
            return Err(JobError::Infra(e));
        }
    };

    let mut env = HashMap::new();
    env.insert("MONGO_INITDB_ROOT_USERNAME".into(), item.database_user.clone());
    env.insert("MONGO_INITDB_ROOT_PASSWORD".into(), decrypt_secret(&item.database_password)?);
    append_extra_env(&mut env, item.env.as_deref());

    let mut labels = HashMap::new();
    labels.insert("com.oxploy.type".into(), "mongo".into());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    let port_bindings: Vec<(u16, u16, &str)> = item
        .external_port
        .and_then(|p| u16::try_from(p).ok())
        .map_or_default(|p| vec![(p, 27017, "tcp")]);
    let binds = vec![format!("{}-data:/data/db", item.app_name)];
    let (entrypoint, cmd) =
        match parse_db_command_and_args(item.command.as_deref(), item.args.as_ref()) {
            Ok(parsed) => parsed,
            Err(e) => {
                let _ = update_mongo_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let target_network = match crate::deploy::resolve_target_network_for_server(
        db,
        item.network_id.as_deref(),
        server_ctx.server_id(),
    )
    .await
    {
            Ok(net) => net,
            Err(e) => {
                let _ = update_mongo_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let res = pull_and_start_container(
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
        },
    )
    .await;

    let final_status = if res.is_ok() { ApplicationStatus::Done } else { ApplicationStatus::Error };
    let _ = update_mongo_status(db, id, final_status).await;
    res
}

async fn deploy_redis(
    db: &DatabaseConnection,
    id: &str,
    job_server_id: Option<&str>,
) -> JobResult<()> {
    let item = find_redis_by_id(db, id)
        .await?
        .ok_or_else(|| JobError::NotFound { resource_type: "redis".into(), id: id.to_owned() })?;

    update_redis_status(db, id, ApplicationStatus::Running).await?;

    let target_server_id = job_server_id.or(item.server_id.as_deref());
    let server_ctx = match ServerContext::resolve(db, target_server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = update_redis_status(db, id, ApplicationStatus::Error).await;
            return Err(JobError::Infra(e));
        }
    };

    let db_password = decrypt_secret(&item.database_password)?;
    let (entrypoint, extra_args) =
        match parse_db_command_and_args(item.command.as_deref(), item.args.as_ref()) {
            Ok(parsed) => parsed,
            Err(e) => {
                let _ = update_redis_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };
    let cmd = if entrypoint.is_empty() {
        let mut cmd = vec!["redis-server".to_owned()];
        if !db_password.is_empty() {
            cmd.push("--requirepass".to_owned());
            cmd.push(db_password.clone());
        }
        cmd.extend(extra_args);
        cmd
    } else {
        extra_args
    };

    let mut env = HashMap::new();
    env.insert("REDIS_PASSWORD".into(), db_password);
    append_extra_env(&mut env, item.env.as_deref());

    let mut labels = HashMap::new();
    labels.insert("com.oxploy.type".into(), "redis".into());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    let port_bindings: Vec<(u16, u16, &str)> = item
        .external_port
        .and_then(|p| u16::try_from(p).ok())
        .map_or_default(|p| vec![(p, 6379, "tcp")]);
    let binds = vec![format!("{}-data:/data", item.app_name)];

    let target_network = match crate::deploy::resolve_target_network_for_server(
        db,
        item.network_id.as_deref(),
        server_ctx.server_id(),
    )
    .await
    {
            Ok(net) => net,
            Err(e) => {
                let _ = update_redis_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let res = pull_and_start_container(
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
        },
    )
    .await;

    let final_status = if res.is_ok() { ApplicationStatus::Done } else { ApplicationStatus::Error };
    let _ = update_redis_status(db, id, final_status).await;
    res
}

async fn deploy_libsql(
    db: &DatabaseConnection,
    id: &str,
    job_server_id: Option<&str>,
) -> JobResult<()> {
    let item = find_libsql_by_id(db, id)
        .await?
        .ok_or_else(|| JobError::NotFound { resource_type: "libsql".into(), id: id.to_owned() })?;

    update_libsql_status(db, id, ApplicationStatus::Running).await?;

    let target_server_id = job_server_id.or(item.server_id.as_deref());
    let server_ctx = match ServerContext::resolve(db, target_server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = update_libsql_status(db, id, ApplicationStatus::Error).await;
            return Err(JobError::Infra(e));
        }
    };

    let mut env = HashMap::new();
    env.insert(
        "SQLD_NODE".into(),
        match item.sqld_node {
            SqldNode::Primary => "primary",
            SqldNode::Replica => "replica",
        }
        .into(),
    );
    if let Some(ref url) = item.sqld_primary_url {
        env.insert("SQLD_PRIMARY_URL".into(), url.clone());
    }
    let db_password = decrypt_secret(&item.database_password)?;
    let creds = format!("{}:{db_password}", item.database_user);
    let encoded = encode_base64_standard(creds.as_bytes());
    env.insert("SQLD_HTTP_AUTH".into(), format!("basic:{encoded}"));
    append_extra_env(&mut env, item.env.as_deref());

    let mut labels = HashMap::new();
    labels.insert("com.oxploy.type".into(), "libsql".into());
    labels.insert("com.oxploy.serviceId".into(), id.to_owned());

    let port_bindings: Vec<(u16, u16, &str)> = item
        .external_port
        .and_then(|p| u16::try_from(p).ok())
        .map_or_default(|p| vec![(p, 8080, "tcp")]);
    let binds = vec![format!("{}-data:/var/lib/sqld", item.app_name)];
    let (entrypoint, cmd) = match parse_db_command_and_args(item.command.as_deref(), None) {
        Ok(parsed) => parsed,
        Err(e) => {
            let _ = update_libsql_status(db, id, ApplicationStatus::Error).await;
            return Err(e);
        }
    };

    let target_network = match crate::deploy::resolve_target_network_for_server(
        db,
        item.network_id.as_deref(),
        server_ctx.server_id(),
    )
    .await
    {
            Ok(net) => net,
            Err(e) => {
                let _ = update_libsql_status(db, id, ApplicationStatus::Error).await;
                return Err(e);
            }
        };

    let res = pull_and_start_container(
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
        },
    )
    .await;

    let final_status = if res.is_ok() { ApplicationStatus::Done } else { ApplicationStatus::Error };
    let _ = update_libsql_status(db, id, final_status).await;
    res
}
