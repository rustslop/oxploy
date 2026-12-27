//! Managed database container deployment worker (P02.S03).
//!
//! Runs the container of every engine [`Engine`] names, from the durable `job` queue, so image
//! pulls and container creation survive client disconnects and server restarts. The engine says
//! which image variables, which command and which health check the container gets (P07.S02),
//! and the job gives it the command, the extra arguments, the config file, the init scripts and
//! the mounts the database stored (P07.S04, P07.S08). A MySQL database whose image would not keep
//! the passwords of its row at its first start is given them once the image has made its users
//! (DBS-042). A database with TLS on gets the certificate the CA of its server issues for it
//! (P07.S03).

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bollard::models::{HealthConfig, HealthStatusEnum};
use futures::FutureExt as _;
use oxploy_infra::databases::{
    Engine, EngineSecrets, SqldSecrets, check_init_scripts, extra_env_pairs, find_database,
    parse_init_scripts, probe_password_line, set_database_status, sql_account, sql_literal,
};
use oxploy_infra::db::entities::enums::{ApplicationStatus, MountType, ServiceType, SqldNode};
use oxploy_infra::db::services::infra::find_mounts_by_service;
use oxploy_infra::docker::{
    ContainerHardening, ContainerResourceLimits, ContainerRunConfig, DockerClient,
};
use oxploy_infra::process::ProcessExecutor as _;
use oxploy_infra::server::{FileApi as _, ServerContext};
use sea_orm::DatabaseConnection;
use tokio::time::sleep;
use tracing::{debug, info, instrument};

use crate::job::DatabaseDeployJob;
use crate::{JobError, JobResult, pg_data, secrets};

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
    let log_path = Some(job.log_path.clone()).filter(|path| !path.is_empty());
    let deployed = deploy_database(
        db,
        job.database_type,
        &job.database_id,
        job.server_id.as_deref(),
        &job.data_dir,
        job.upgrade_to.as_deref(),
    );
    Box::pin(DEPLOY_LOG.scope(log_path, deployed)).await
}

tokio::task_local! {
    static DEPLOY_LOG: Option<String>;
}

async fn say(line: impl AsRef<str>) {
    let path = DEPLOY_LOG.try_with(Clone::clone).ok().flatten();
    crate::deploy::append_log(&path, line.as_ref()).await;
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
    data_dir: &str,
    upgrade_to: Option<&str>,
) -> JobResult<()> {
    let item = find_database(db, engine, id).await?.ok_or_else(|| JobError::NotFound {
        resource_type: engine.slug().to_owned(),
        id: id.to_owned(),
    })?;

    // Refused before its status leaves `idle`: nothing was tried.
    crate::deploy::refuse_local_deploy(
        db,
        job_server_id,
        &format!("database {} ({})", item.name, engine.slug()),
    )
    .await?;

    set_database_status(db, engine, id, ApplicationStatus::Running).await?;

    say(format!("Deploying the {} database {}", engine.label(), item.name)).await;
    let run = async {
        match upgrade_to {
            // Boxed: the upgrade path is a second deploy's worth of async state beside the
            // ordinary one, and callers' futures (a transfer's) hold this one.
            Some(target) => {
                Box::pin(run_upgrade(db, engine, &item, job_server_id, data_dir, target)).await
            }
            None => Box::pin(start_container(db, engine, &item, job_server_id, data_dir)).await,
        }
    };
    let result = AssertUnwindSafe(run).catch_unwind().await.unwrap_or_else(|payload| {
        Err(JobError::DeployFailed(format!(
            "the deploy crashed: {}",
            crate::supervision::panic_text(payload.as_ref())
        )))
    });
    match &result {
        Ok(()) => say("Deployment finished").await,
        Err(error) => say(format!("Deployment failed: {error}")).await,
    }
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

/// The extra environment of the row, opened before it reaches the container
/// (P15.S03): every value the API sealed is decrypted here, and a legacy
/// plaintext line passes through as it is. A sealed value that cannot be
/// opened stops the deploy rather than handing the container a ciphertext
/// as its password.
///
/// # Errors
///
/// [`JobError::DeployFailed`] when a sealed value cannot be decrypted.
fn append_extra_env(env: &mut HashMap<String, String>, extra_env: Option<&str>) -> JobResult<()> {
    if let Some(extra) = extra_env {
        for (name, value) in extra_env_pairs(extra) {
            env.insert(
                name.clone(),
                decrypt_secret(&value).map_err(|e| {
                    JobError::DeployFailed(format!(
                        "the extra environment value of {name} cannot be decrypted: {e}. \
                     Nothing was deployed"
                    ))
                })?,
            );
        }
    }
    Ok(())
}

fn decrypt_secret(value: &str) -> JobResult<String> {
    secrets::decrypt_stored(value).map_err(|e| JobError::DeployFailed(e.to_string()))
}

pub(crate) fn build_db_resources(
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
    let stored = match command.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => oxploy_domain::command::parse_command(raw)
            .map_err(|e| JobError::DeployFailed(format!("invalid database command: {e}")))?,
        None => Vec::new(),
    };
    let extra = match args {
        Some(raw) => oxploy_domain::command::parse_args_json(raw)
            .map_err(|e| JobError::DeployFailed(format!("invalid database args: {e}")))?,
        None => Vec::new(),
    };
    Ok((stored, extra))
}

/// What the container runs: the command it is given in full, or the one of its image followed by
/// the arguments that come after it.
enum Command {
    /// The whole command.
    Fixed(Vec<String>),
    /// The command the image declares, then these arguments.
    ImageThen(Vec<String>),
}

/// The command the image declares, which its entrypoint runs by default.
async fn image_command(docker: &DockerClient, image: &str) -> JobResult<Vec<String>> {
    let inspect = docker.inspect_image(image).await.map_err(|e| {
        JobError::DeployFailed(format!("could not read the command of {image}: {e}"))
    })?;
    Ok(inspect.config.and_then(|config| config.cmd).unwrap_or_default())
}

/// The command of a container of `engine` from what its database stored: `stored` when it
/// stored one, else the one of the image; then what comes after.
///
/// A database of the Redis family that stored a command still gets the server's password: it is
/// read from the command line alone, so a command that left it out would start a server anyone
/// could write to.
fn container_command(
    engine: Engine,
    stored: Vec<String>,
    password: &str,
    after: Vec<String>,
) -> Command {
    if !stored.is_empty() {
        let own = if engine.requires_pass_on_command_line() {
            // Everything after the program: the password, and KeyDB's append-only files.
            engine.server_command(password, Vec::new())[1..].to_vec()
        } else {
            Vec::new()
        };
        return Command::Fixed([stored, own, after].concat());
    }
    if engine.requires_pass_on_command_line() {
        return Command::Fixed(engine.server_command(password, after));
    }
    if after.is_empty() {
        return Command::Fixed(Vec::new());
    }
    Command::ImageThen(after)
}

/// Where the files a deploy mounts for `app_name` are written on the server, under the data
/// directory. The name is the database's own, so it may hold nothing that makes a path.
pub(crate) fn database_dir(data_dir: &str, app_name: &str) -> JobResult<PathBuf> {
    let mut components = Path::new(app_name).components();
    let plain = matches!(
        (components.next(), components.next()),
        (Some(std::path::Component::Normal(_)), None)
    );
    if !plain {
        return Err(JobError::DeployFailed(format!(
            "app_name {app_name:?} is not a plain name, so there is no directory to write its              files to"
        )));
    }
    oxploy_domain::path::OxployPath::new(data_dir)
        .and_then(|base| base.resolve(&format!("databases/{app_name}")))
        .map_err(|e| JobError::DeployFailed(format!("invalid data directory {data_dir:?}: {e}")))
}

/// How much of what the engine's check printed is repeated when the config is refused.
const CONFIG_CHECK_CHARS: usize = 600;

/// Write the config file and the init scripts of `item` onto the server, and return the binds
/// that mount them where the engine reads them.
///
/// The config file is mounted read-only at the engine's path. The init scripts are written into
/// one directory, emptied first so that a script the database dropped does not linger, which is
/// Make `file` owned by the user the engine's image runs its server as: on the server
/// where the panel can (a root panel, a remote server over SSH), and by way of a root
/// helper container where it cannot. Cassandra's entrypoint rewrites its config file
/// in place as that user on every start, so a file owned by the panel's user refuses
/// the rewrite and the container restarts forever (DBS-028).
async fn make_writable_by_server_user(
    server_ctx: &ServerContext,
    engine: Engine,
    image: &str,
    file: &Path,
) -> JobResult<()> {
    let uid = crate::db_tls::server_uid(server_ctx, engine, image, 999).await;
    let failed = |detail: String| {
        JobError::DeployFailed(format!(
            "could not make {} writable by its server's user ({uid}): {detail}",
            file.display()
        ))
    };
    let quoted = format!("'{}'", file.display().to_string().replace('\'', "'\\''"));
    let out = server_ctx
        .executor()
        .exec(&format!("chown {uid}:{uid} {quoted}"))
        .await
        .map_err(|e| failed(e.to_string()))?;
    if out.exit_code == 0 {
        return Ok(());
    }
    let Some(dir) = file.parent() else {
        return Err(failed("the file has no parent directory".to_owned()));
    };
    let argv = vec!["chown".to_owned(), format!("{uid}:{uid}"), file.display().to_string()];
    match server_ctx
        .docker()
        .run_container_to_exit(
            oxploy_infra::docker::volume_files::HELPER_IMAGE,
            None,
            &argv,
            vec![format!("{}:{}", dir.display(), dir.display())],
        )
        .await
    {
        Ok(result) if result.exit_code == 0 => Ok(()),
        Ok(result) => {
            Err(failed(format!("helper exited {}: {}", result.exit_code, result.stderr.trim())))
        }
        Err(error) => Err(failed(error.to_string())),
    }
}

/// mounted read-only at the engine's init directory. Then come the mounts the database stored.
async fn write_database_files(
    db: &DatabaseConnection,
    server_ctx: &ServerContext,
    data_dir: &str,
    engine: Engine,
    item: &oxploy_infra::databases::DatabaseRecord,
) -> JobResult<Vec<String>> {
    let dir = database_dir(data_dir, &item.app_name)?;
    let mut binds = Vec::new();

    let config = item.config.as_deref().map(str::trim).filter(|c| !c.is_empty());
    if let (Some(config), Some(where_to)) = (config, engine.config()) {
        let file = dir.join("config").join(where_to.path.rsplit('/').next().unwrap_or("config"));
        let failed = |e: oxploy_infra::error::InfraError| {
            JobError::DeployFailed(format!(
                "could not write the config file of {}: {e}",
                item.app_name
            ))
        };
        server_ctx
            .write_file_atomic(&file, engine.config_file(config).as_bytes())
            .await
            .map_err(failed)?;
        // The image reads the file as a user of its own, so everyone has to be able to read it.
        server_ctx.set_file_mode(&file, 0o644).await.map_err(failed)?;
        // Cassandra's entrypoint rewrites fields of its config file in place on every start,
        // which a read-only mount refuses: its file is the one bind that stays writable.
        if engine == Engine::Cassandra {
            make_writable_by_server_user(server_ctx, engine, &item.docker_image, &file).await?;
            binds.push(format!("{}:{}", file.display(), where_to.path));
        } else {
            binds.push(format!("{}:{}:ro", file.display(), where_to.path));
            // The MySQL and MariaDB images disagree on the directory their configuration
            // includes: the Oracle Linux build reads `conf.d`, the Debian build
            // `mysql.conf.d`, and a file in the other is never read at all (its bad values
            // neither refuse the config check nor stop the server). The file is mounted at
            // both, so whichever the image reads is the one that is there.
            if matches!(engine, Engine::Mysql | Engine::Mariadb) {
                binds.push(format!("{}:/etc/mysql/mysql.conf.d/oxploy.cnf:ro", file.display()));
            }
        }
    } else if engine == Engine::Cassandra
        && let Some(where_to) = engine.config()
    {
        // No stored config: mount the image's own file with password authentication on,
        // writable for the same reason as above (DBS-028).
        let generated = cassandra_auth_config(server_ctx.docker(), &item.docker_image).await?;
        let file = dir.join("config").join(where_to.path.rsplit('/').next().unwrap_or("config"));
        let failed = |e: oxploy_infra::error::InfraError| {
            JobError::DeployFailed(format!(
                "could not write the config file of {}: {e}",
                item.app_name
            ))
        };
        server_ctx.write_file_atomic(&file, generated.as_bytes()).await.map_err(failed)?;
        server_ctx.set_file_mode(&file, 0o644).await.map_err(failed)?;
        make_writable_by_server_user(server_ctx, engine, &item.docker_image, &file).await?;
        binds.push(format!("{}:{}", file.display(), where_to.path));
    }

    // A row is read again with the check a request gets, as its files end in a path.
    let scripts =
        parse_init_scripts(item.init_scripts.as_ref().unwrap_or(&serde_json::Value::Null))
            .and_then(|scripts| check_init_scripts(engine, &scripts).map(|()| scripts))
            .map_err(JobError::DeployFailed)?;
    if let Some(init) = engine.init_directory()
        && !scripts.is_empty()
    {
        let failed = |e: oxploy_infra::error::InfraError| {
            JobError::DeployFailed(format!(
                "could not write the init scripts of {}: {e}",
                item.app_name
            ))
        };
        let scripts_dir = dir.join("init");
        server_ctx.remove_dir_all_if_exists(&scripts_dir).await.map_err(failed)?;
        for script in &scripts {
            let file = scripts_dir.join(&script.filename);
            server_ctx.write_file_atomic(&file, script.content.as_bytes()).await.map_err(failed)?;
            server_ctx.set_file_mode(&file, 0o644).await.map_err(failed)?;
        }
        binds.push(format!("{}:{}:ro", scripts_dir.display(), init.path));
    }

    // Boxed, as the call above is: this deploy is also one step of a move between servers, whose
    // future has a size to keep.
    binds.extend(Box::pin(database_mounts(db, server_ctx, &dir, engine, &item.id)).await?);

    Ok(binds)
}

/// The column of the `mount` table that names a database of `engine`: one of its own for the six
/// engines with a table of their own, and `engine_database` for the eight that share one (P07.S08,
/// P07.S11). Every engine has one.
const fn mount_service_type(engine: Engine) -> ServiceType {
    match engine {
        Engine::Postgres => ServiceType::Postgres,
        Engine::Mysql => ServiceType::Mysql,
        Engine::Mariadb => ServiceType::Mariadb,
        Engine::Mongo => ServiceType::Mongo,
        Engine::Redis => ServiceType::Redis,
        Engine::Libsql => ServiceType::Libsql,
        Engine::Keydb
        | Engine::Dragonfly
        | Engine::Clickhouse
        | Engine::Sqlite
        | Engine::Valkey
        | Engine::Postgis
        | Engine::Timescaledb
        | Engine::Rustfs
        | Engine::Cassandra
        | Engine::Scylladb => ServiceType::EngineDatabase,
    }
}

/// The mounts the database stored, as the binds its container gets (P07.S08).
///
/// A bind mount and a named volume are mounted as they are named. A file mount has its content
/// written under `mounts/` of the database's directory, where a path with `..` in it is refused,
/// and that file is mounted at the mount's path. A mount with no source is skipped, as an
/// application's is.
async fn database_mounts(
    db: &DatabaseConnection,
    server_ctx: &ServerContext,
    dir: &Path,
    engine: Engine,
    id: &str,
) -> JobResult<Vec<String>> {
    let mounts = find_mounts_by_service(db, mount_service_type(engine), id)
        .await
        .map_err(JobError::Database)?;
    let mut binds = Vec::new();
    for mount in mounts {
        let (MountType::File, Some(file_path)) = (mount.mount_type, mount.file_path.as_deref())
        else {
            let source = match mount.mount_type {
                MountType::Bind => mount.host_path,
                MountType::Volume => mount.volume_name,
                MountType::File => None,
            };
            let Some(source) = source.filter(|source| !source.trim().is_empty()) else {
                debug!(mount_id = %mount.mount_id, "a mount of the database has no source; skipped");
                continue;
            };
            binds.push(format!("{source}:{}", mount.mount_path));
            continue;
        };
        // A leading slash is dropped, as for an application's file mount: the file is the
        // database's own, under its directory.
        let relative = file_path.trim_start_matches('/');
        let plain = !relative.is_empty()
            && Path::new(relative)
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_)));
        if !plain {
            return Err(JobError::DeployFailed(format!(
                "the file mount {} of a database names a path that is not under its \
                 directory: {file_path:?}",
                mount.mount_id
            )));
        }
        let file = dir.join("mounts").join(relative);
        let failed = |e: oxploy_infra::error::InfraError| {
            JobError::DeployFailed(format!(
                "could not write the file mount {}: {e}",
                mount.mount_id
            ))
        };
        server_ctx
            .write_file_atomic(&file, mount.content.as_deref().unwrap_or_default().as_bytes())
            .await
            .map_err(failed)?;
        // The image reads the file as a user of its own, so everyone has to be able to read it.
        server_ctx.set_file_mode(&file, 0o644).await.map_err(failed)?;
        binds.push(format!("{}:{}", file.display(), mount.mount_path));
    }
    Ok(binds)
}

/// The image's own `cassandra.yaml` with password authentication on (DBS-028).
///
/// The image starts its superuser with the password `cassandra` only under
/// `PasswordAuthenticator`, and no variable of its entrypoint turns that authenticator on:
/// the entrypoint only rewrites named fields of the file in place, so a copy of the file
/// with the two lines changed keeps them across its rewrites. It is read from the image the
/// database runs, so it tracks the image's own defaults.
///
/// # Errors
///
/// With [`JobError::DeployFailed`] where the image's file cannot be read.
async fn cassandra_auth_config(docker: &DockerClient, image: &str) -> JobResult<String> {
    let result = docker
        .run_container_to_exit(
            image,
            None,
            &["cat".to_owned(), "/etc/cassandra/cassandra.yaml".to_owned()],
            Vec::new(),
        )
        .await
        .map_err(|e| {
            JobError::DeployFailed(format!(
                "the config file of {image} could not be read to turn password authentication \
                 on: {e}"
            ))
        })?;
    if result.exit_code != 0 || result.stdout.is_empty() {
        return Err(JobError::DeployFailed(format!(
            "the config file of {image} could not be read to turn password authentication on \
             (exit code {}): {}",
            result.exit_code,
            result.stderr.trim()
        )));
    }
    let mut lines: Vec<String> = result
        .stdout
        .lines()
        .map(|line| {
            if line.starts_with("authenticator:") {
                "authenticator: PasswordAuthenticator".to_owned()
            } else if line.starts_with("authorizer:") {
                "authorizer: CassandraAuthorizer".to_owned()
            } else {
                line.to_owned()
            }
        })
        .collect();
    // A read that lost the tail of the file (a capture limit, a shorter custom image)
    // must not lose the server's endpoint snitch with it: without the directive the
    // node refuses to start at all.
    if !lines.iter().any(|line| line.starts_with("endpoint_snitch:")) {
        lines.push("endpoint_snitch: SimpleSnitch".to_owned());
    }
    let mut config = lines.join("\n");
    config.push('\n');
    Ok(config)
}
/// Run the check the engine offers for its config file, in a one-off container of the image
/// with the file mounted where the server reads it. It runs before the container of the
/// database is touched, so that a config the engine refuses costs nothing that runs.
async fn check_config(
    docker: &DockerClient,
    engine: Engine,
    image: &str,
    app_name: &str,
    config_binds: &[String],
) -> JobResult<()> {
    let (Some(config), false) = (engine.config(), config_binds.is_empty()) else {
        return Ok(());
    };
    let binds: Vec<String> = config_binds.to_vec();
    let Some(check) = config.check else {
        return Ok(());
    };
    let argv: Vec<String> = check.iter().map(|part| part.replace("$config", config.path)).collect();
    let result = docker
        .run_container_to_exit(image, Some(config.check_user), &argv, binds)
        .await
        .map_err(|e| {
        JobError::DeployFailed(format!("the config check of {app_name} could not run: {e}"))
    })?;
    if result.exit_code != 0 {
        let said: String = format!("{}{}", result.stderr.trim(), result.stdout.trim())
            .chars()
            .rev()
            .take(CONFIG_CHECK_CHARS)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Err(JobError::DeployFailed(format!(
            "{} refused the custom config of {app_name} (exit code {}): {said}",
            engine.label(),
            result.exit_code
        )));
    }
    Ok(())
}

struct ContainerSpec<'a> {
    app_name: &'a str,
    docker_image: &'a str,
    hardening: ContainerHardening,
    env: HashMap<String, String>,
    labels: HashMap<String, String>,
    binds: Vec<String>,
    port_bindings: Vec<(u16, u16, &'static str)>,
    command: Command,
    resources: ContainerResourceLimits,
    target_network: &'a crate::deploy::ResolvedTargetNetwork,
    health_check: HealthConfig,
    /// The passwords a MySQL database's image would not keep at its first start, with what the
    /// container was given for them (DBS-042); `None` for every other database.
    first_start: Option<FirstStart>,
    /// The listener that speaks TLS for a port of the database (P07.S22); `None` where the
    /// database does not speak TLS through one.
    listener: Option<ListenerSpec<'a>>,
}

/// What the TLS listener of a database is given (P07.S22).
struct ListenerSpec<'a> {
    engine: Engine,
    /// The directory of the certificate files on the server.
    files: &'a Path,
    /// The network the database's container is on, which the listener hands requests over.
    network: &'a str,
    /// The port Docker publishes on the listener's port, where the database publishes one.
    host_port: Option<u16>,
}

/// The passwords of a MySQL database that its image would not keep at its first start (DBS-042).
///
/// The container was given a stand-in in its environment for each of them, so its first start
/// made its users with that. A stand-in is `None` where the image keeps the password of the row.
#[derive(Debug)]
struct FirstStart {
    /// The engine whose first-start passwords are set: MySQL's stand-ins, or the CQL
    /// superuser of Cassandra and ScyllaDB (DBS-028).
    engine: Engine,
    /// The application user of the row, which the image makes from any host when it makes one.
    user: Option<String>,
    /// The application user's password of the row.
    password: String,
    /// The root password of the row, empty when the row has none.
    root_password: String,
    /// The stand-in the container was given in `MYSQL_PASSWORD`.
    application_stand_in: Option<String>,
    /// The stand-in the container was given in `MYSQL_ROOT_PASSWORD`.
    root_stand_in: Option<String>,
}

/// How long a database container gets to pass its health check after Docker started it.
///
/// On the Docker test bed (a software-emulated VM) MariaDB opened its port 72 s after its
/// container started on a quiet host, and 281 s under load.
pub const START_TIMEOUT: Duration = Duration::from_secs(600);

/// How often a deploy reads its container's health while it waits.
const HEALTH_POLL: Duration = Duration::from_secs(2);

const HEALTH_NOTE: Duration = Duration::from_secs(30);

const PIDS_LIMIT: i64 = 8192;

const DEFAULT_IMAGE_CAPABILITIES: [&str; 7] =
    ["CHOWN", "DAC_OVERRIDE", "FOWNER", "FSETID", "KILL", "SETGID", "SETUID"];

fn image_repository(image: &str) -> &str {
    let image = image.split_once('@').map_or(image, |(name, _)| name);
    let image = match image.rsplit_once(':') {
        Some((name, tag)) if !tag.contains('/') => name,
        _ => image,
    };
    let image = image.strip_prefix("docker.io/").unwrap_or(image);
    image.strip_prefix("library/").unwrap_or(image)
}

fn database_hardening(engine: Engine, image: &str) -> ContainerHardening {
    let default_image = image_repository(image) == image_repository(engine.default_image());
    ContainerHardening {
        no_new_privileges: true,
        pids_limit: Some(PIDS_LIMIT),
        only_capabilities: default_image
            .then(|| DEFAULT_IMAGE_CAPABILITIES.iter().map(|&cap| cap.to_owned()).collect()),
    }
}

/// How many log lines a failed start repeats, and how long each of them is.
pub(crate) const FAILED_START_LOG_LINES: u64 = 15;
const FAILED_START_LOG_CHARS: usize = 160;

/// The last lines of what a container wrote to its log, trimmed and cut to what a failure
/// repeats.
pub(crate) fn last_log_lines(log: &str) -> Vec<String> {
    log.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| line.chars().take(FAILED_START_LOG_CHARS).collect::<String>())
        .collect()
}

/// The ports `sqld` listens on for the inter-node gRPC and the admin API; its HTTP port is the
/// engine's own.
const LIBSQL_GRPC_PORT: u16 = 5001;
const LIBSQL_ADMIN_PORT: u16 = 5000;

/// Nanoseconds in a second, as the Docker API takes health-check durations.
const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// The engine's own configuration arguments, passed only when its config file
/// is mounted.
fn config_args(engine: Engine, mounted: bool) -> Vec<String> {
    if !mounted {
        return Vec::new();
    }
    engine.config().map_or_else(Vec::new, |config| {
        config.args.iter().map(|part| part.replace("$config", config.path)).collect()
    })
}

/// The health check of an engine's container, as Docker takes it. It speaks TLS where the server
/// does (P07.S21).
fn health_check(engine: Engine, image: &str, tls: bool) -> HealthConfig {
    // Bollard's durations are nanoseconds, as the Docker API takes them: a
    // value below one millisecond is refused with "Interval in Healthcheck
    // cannot be less than 1ms". The five seconds and five minutes here are
    // therefore written in nanoseconds.
    HealthConfig {
        test: Some(engine.health_check_for(image, tls).test),
        interval: Some(5 * NANOS_PER_SECOND),
        // Thirty seconds, not five: on a slow host a probe's own client (mongosh above all)
        // takes longer than five seconds just to start, and Docker kills it at the timeout
        // every time, so the container could never read healthy.
        timeout: Some(30 * NANOS_PER_SECOND),
        retries: Some(3),
        start_period: Some(5 * 60 * NANOS_PER_SECOND),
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
pub(crate) async fn wait_healthy(docker: &DockerClient, app_name: &str) -> JobResult<()> {
    let started = tokio::time::Instant::now();
    let deadline = started + START_TIMEOUT;
    let mut next_note = started + HEALTH_NOTE;
    let mut last_probe = String::from("no probe has run yet");
    loop {
        if tokio::time::Instant::now() >= next_note {
            say(format!("Still waiting after {} s", started.elapsed().as_secs())).await;
            next_note += HEALTH_NOTE;
        }
        let inspect = docker.inspect_container(app_name).await?;
        let state = inspect.state.ok_or_else(|| {
            JobError::DeployFailed(format!("container {app_name} reports no state"))
        })?;
        if !state.running.unwrap_or(false) {
            let log = docker
                .container_log_tail(app_name, FAILED_START_LOG_LINES)
                .await
                .unwrap_or_default();
            let last: Vec<String> = last_log_lines(&log);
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
const SERVICE_ID: &str = "com.oxploy.serviceId";

async fn require_replaceable(
    db: &DatabaseConnection,
    docker: &DockerClient,
    app_name: &str,
    own_id: Option<&String>,
) -> JobResult<()> {
    let labels =
        docker.inspect_container(app_name).await?.config.and_then(|c| c.labels).unwrap_or_default();
    let holder = labels.get(SERVICE_ID);
    if holder.is_some() && holder == own_id {
        return Ok(());
    }
    let mut in_use = holder.is_none();
    if let Some(id) = holder {
        for engine in Engine::ALL {
            in_use |= oxploy_infra::databases::find_database(db, engine, id).await?.is_some();
        }
    }
    if in_use {
        return Err(JobError::DeployFailed(format!(
            "the container {app_name} on this server is not of this database: give the database \
             another app name, or remove that container"
        )));
    }
    Ok(())
}

async fn pull_start_and_wait_healthy(
    db: &DatabaseConnection,
    docker: &DockerClient,
    spec: ContainerSpec<'_>,
) -> JobResult<()> {
    ensure_db_network(docker, spec.target_network).await;
    say(format!("Pulling the image {}", spec.docker_image)).await;
    docker.pull_image_blocking(spec.docker_image).await?;
    say("Creating and starting the container").await;
    let listener = spec.listener;
    // The image is there now, so its command can be read.
    let cmd = match spec.command {
        Command::Fixed(cmd) => cmd,
        Command::ImageThen(after) => {
            [image_command(docker, spec.docker_image).await?, after].concat()
        }
    };
    let network_name = spec.target_network.name.as_str();
    let app_name = spec.app_name;
    let first_start = spec.first_start.as_ref();
    let cfg = ContainerRunConfig {
        name: spec.app_name,
        image: spec.docker_image,
        env: spec.env.clone(),
        labels: spec.labels.clone(),
        binds: spec.binds.clone(),
        port_bindings: spec.port_bindings.clone(),
        network: Some(network_name),
        restart_policy: None,
        entrypoint: Vec::new(),
        cmd: cmd.clone(),
        resources: spec.resources.clone(),
        health_check: Some(spec.health_check.clone()),
    };
    match docker.create_and_start_hardened(cfg, spec.hardening.clone()).await {
        Ok(_) => Ok(()),
        Err(oxploy_infra::error::InfraError::Docker(
            bollard::errors::Error::DockerResponseServerError { status_code: 409, .. },
        )) => {
            require_replaceable(db, docker, spec.app_name, spec.labels.get(SERVICE_ID)).await?;
            let _ = docker.remove_container(spec.app_name, true).await;
            let again = ContainerRunConfig {
                name: spec.app_name,
                image: spec.docker_image,
                env: spec.env,
                labels: spec.labels,
                binds: spec.binds,
                port_bindings: spec.port_bindings,
                network: Some(network_name),
                restart_policy: None,
                entrypoint: Vec::new(),
                cmd,
                resources: spec.resources,
                health_check: Some(spec.health_check),
            };
            docker.create_and_start_hardened(again, spec.hardening).await?;
            Ok(())
        }
        Err(e) => Err(JobError::Infra(e)),
    }?;
    // The image has made the users by now, if its first start got that far.
    if let Some(first) = first_start {
        set_first_start_passwords(docker, app_name, first).await?;
    }
    // The listener speaks TLS for a port of the database (P07.S22). It starts here, so that one
    // which refused its files has long stopped by the time the database is healthy. Both calls
    // are boxed, as the deploy is one step of a move between servers, whose future has a size to
    // keep.
    if let Some(listener) = &listener {
        Box::pin(crate::db_tls::start_listener(
            docker,
            listener.engine,
            app_name,
            listener.network,
            listener.files,
            listener.host_port,
        ))
        .await?;
    }
    say("Waiting for the database to pass its health check").await;
    wait_healthy(docker, app_name).await?;
    say("The database is healthy").await;
    let listener_name = oxploy_infra::databases::tls_listener_name(app_name);
    let mut names = vec![app_name];
    if listener.is_some() {
        Box::pin(crate::db_tls::check_listener(docker, &listener_name)).await?;
        names.push(&listener_name);
    }
    for name in names {
        if !crate::db_restart::keep_running(docker, name).await {
            say(format!(
                "Warning: {name} could not be set to restart after a reboot; it is tried again \
                 when the server starts"
            ))
            .await;
        }
    }
    Ok(())
}

/// Give the first superuser of a Cassandra or ScyllaDB database the row's password, once its
/// image has made that superuser as `cassandra` with the password `cassandra` (DBS-028).
///
/// Neither image reads a password from its environment. The deploy therefore starts the
/// container as the image makes it, authenticates over CQL with the row's password (a later
/// start, which keeps whatever the server took) or the image's first one, and runs the
/// `ALTER USER` the image's own superuser can run. The row's password is then written where
/// the health probe reads it, ahead of the first password in the container's environment,
/// as for MySQL (P07.S14). ScyllaDB listens on its container address alone, so its client is
/// asked there; Cassandra's native port answers on loopback too.
///
/// A container that stopped returns `Ok`, and the wait for its health that follows says how
/// its first start failed.
///
/// # Errors
///
/// With [`JobError::DeployFailed`] when neither password authenticates before the container
/// has run for [`START_TIMEOUT`], when the server refuses the statement, or when the probe
/// password file was not written.
async fn set_cql_passwords(
    docker: &DockerClient,
    app_name: &str,
    first: &FirstStart,
) -> JobResult<()> {
    let host =
        if first.engine == Engine::Scylladb { " \"$(hostname -i | cut -d' ' -f1)\"" } else { "" };
    let login_line = format!(
        "exec cqlsh -u cassandra -p \"$CQL_PW\"{host} -e 'DESCRIBE KEYSPACES' >/dev/null 2>&1"
    );
    let candidates = [first.password.as_str(), "cassandra"];
    let deadline = tokio::time::Instant::now() + START_TIMEOUT;
    let mut answered: Option<String> = None;
    while answered.is_none() {
        let inspect = docker.inspect_container(app_name).await?;
        let running = inspect.state.is_some_and(|state| state.running.unwrap_or(false));
        if !running {
            return Ok(());
        }
        for candidate in candidates {
            let line = login_line.clone();
            match docker.exec_output(app_name, &["sh", "-c", &line], &[("CQL_PW", candidate)]).await
            {
                Ok(output) if output.exit_code == 0 => {
                    answered = Some(candidate.to_owned());
                    break;
                }
                _ => {}
            }
        }
        if answered.is_none() {
            if tokio::time::Instant::now() >= deadline {
                return Err(JobError::DeployFailed(format!(
                    "{app_name}: the first superuser answered with neither the password of its \
                     row nor the image's first password {} s after its container started",
                    START_TIMEOUT.as_secs()
                )));
            }
            sleep(HEALTH_POLL).await;
        }
    }
    let current = answered.unwrap_or_default();
    let alter = format!(
        "ALTER USER cassandra WITH PASSWORD {};",
        oxploy_infra::databases::cql_literal(&first.password)
    );
    let line = format!("exec cqlsh -u cassandra -p \"$CQL_PW\"{host}");
    let result = docker
        .exec_with_stdin(app_name, &["sh", "-c", &line], &[("CQL_PW", &current)], alter.as_bytes())
        .await?;
    if result.exit_code != 0 {
        return Err(JobError::DeployFailed(format!(
            "{app_name}: the server refused to give its first superuser the password of its \
             row (exit code {})",
            result.exit_code
        )));
    }
    info!(container = app_name, "the first superuser was given the password of its row");
    let line = probe_password_line();
    let written = match docker
        .exec_output(app_name, &["sh", "-c", &line], &[("OXPLOY_PASSWORD", &first.password)])
        .await
    {
        Ok(output) => output.exit_code == 0,
        Err(_) => false,
    };
    if !written {
        return Err(JobError::DeployFailed(format!(
            "{app_name}: its first superuser was given the password of its row, but the probe \
             password file was not written, so its health check would go on reading the \
             image's first password"
        )));
    }
    Ok(())
}
/// Give the users of a MySQL database the passwords of its row, once its image has made them
/// (DBS-042).
///
/// The image was given a stand-in for each password it would not have kept, and made its users
/// with that. The server it starts for its setup listens on the socket alone, while it is still
/// making the users and running the init scripts as root with the stand-in, so root is awaited
/// over TCP, with the password of the row first, which a later start leaves it having, and then
/// with the stand-in, which the first start gave it. The statements carry the literal that
/// `change-password` sends. The application user's password of the row is then written where the
/// health probe reads it, ahead of the stand-in in the environment.
///
/// A container that stopped returns `Ok`, and the wait for its health that follows says how its
/// first start failed.
///
/// # Errors
///
/// With [`JobError::DeployFailed`] when root answered with neither password before the container
/// had run for [`START_TIMEOUT`], when the server refused the statements, or when the probe
/// password file was not written, which would leave the probe reading the stand-in.
async fn set_first_start_passwords(
    docker: &DockerClient,
    app_name: &str,
    first: &FirstStart,
) -> JobResult<()> {
    use std::fmt::Write as _;
    if first.engine.sets_first_superuser_password() {
        return set_cql_passwords(docker, app_name, first).await;
    }

    let connect = [
        "mysql",
        "-h",
        "127.0.0.1",
        "-u",
        "root",
        "--database=mysql",
        "-N",
        "-B",
        "-e",
        "select 1",
    ];
    let candidates: Vec<&str> = std::iter::once(first.root_password.as_str())
        .chain(first.root_stand_in.as_deref())
        .collect();
    let deadline = tokio::time::Instant::now() + START_TIMEOUT;
    let mut last_attempt = String::from("no attempt has run yet");
    let root_password = loop {
        let inspect = docker.inspect_container(app_name).await?;
        let state = inspect.state.ok_or_else(|| {
            JobError::DeployFailed(format!("container {app_name} reports no state"))
        })?;
        if !state.running.unwrap_or(false) {
            return Ok(());
        }
        let mut answered = None;
        for candidate in &candidates {
            match docker.exec_output(app_name, &connect, &[("MYSQL_PWD", candidate)]).await {
                Ok(output) if output.exit_code == 0 => {
                    answered = Some(*candidate);
                    break;
                }
                // Refused, or the server is not listening on the network yet. What the client
                // printed is kept: the statement is `select 1`, which carries no password.
                Ok(output) => {
                    last_attempt =
                        format!("exit code {}: {}", output.exit_code, output.stderr.trim());
                }
                Err(error) => {
                    debug!(container = app_name, error = %error, "waiting for the database to answer as root");
                    last_attempt = format!("no answer from Docker: {error}");
                }
            }
        }
        if let Some(root_password) = answered {
            break root_password;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(JobError::DeployFailed(format!(
                "{app_name}: root answered with neither the password of its row nor its stand-in \
                 {} s after its container started; the last attempt said: {}",
                START_TIMEOUT.as_secs(),
                last_attempt.trim()
            )));
        }
        sleep(HEALTH_POLL).await;
    };

    // Writing to a `String` cannot fail, so nothing is done about its result.
    let mut statements = String::new();
    if first.root_stand_in.is_some() {
        // Both of root's accounts, as the image makes them; the second only when it is there.
        let _ = writeln!(
            statements,
            "ALTER USER 'root'@'localhost' IDENTIFIED BY {};",
            sql_literal(&first.root_password)
        );
        let _ = writeln!(
            statements,
            "ALTER USER IF EXISTS 'root'@'%' IDENTIFIED BY {};",
            sql_literal(&first.root_password)
        );
    }
    if let Some(user) = &first.user
        && first.application_stand_in.is_some()
    {
        let _ = writeln!(
            statements,
            "ALTER USER IF EXISTS {} IDENTIFIED BY {};",
            sql_account(user),
            sql_literal(&first.password)
        );
    }
    statements.push_str("FLUSH PRIVILEGES;\n");
    // The client reads the statements from its standard input and the password from its
    // environment, so neither is on a command line.
    let result = docker
        .exec_with_stdin(
            app_name,
            &["mysql", "-h", "127.0.0.1", "-u", "root", "--database=mysql"],
            &[("MYSQL_PWD", root_password)],
            statements.as_bytes(),
        )
        .await?;
    if result.exit_code != 0 {
        // What the client printed is not repeated: it can hold the statements.
        return Err(JobError::DeployFailed(format!(
            "{app_name}: the server refused to give its users the passwords of its row (exit \
             code {})",
            result.exit_code
        )));
    }
    info!(container = app_name, "the users of the database were given the passwords of its row");

    if first.application_stand_in.is_some() {
        let line = probe_password_line();
        let written = match docker
            .exec_output(app_name, &["sh", "-c", &line], &[("OXPLOY_PASSWORD", &first.password)])
            .await
        {
            Ok(output) => output.exit_code == 0,
            // What the exec printed is not logged: it can hold the password.
            Err(error) => {
                debug!(container = app_name, error = %error, "the probe password file could not be written in the container");
                false
            }
        };
        if !written {
            return Err(JobError::DeployFailed(format!(
                "{app_name}: its users were given the passwords of its row, but the probe \
                 password file was not written, so its health check would go on reading the \
                 stand-in"
            )));
        }
    }
    Ok(())
}

/// The PostgreSQL major an image tag names: the first numeric segment of the tag, or the
/// number of a `pgN` segment (`latest-pg16`).
fn pg_image_major(image: &str) -> Option<u32> {
    let tag = image.rsplit(':').next()?;
    for part in tag.split(['-', '_', '.']) {
        if !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()) {
            return part.parse().ok();
        }
        if let Some(rest) = part.strip_prefix("pg")
            && !rest.is_empty()
            && rest.bytes().all(|byte| byte.is_ascii_digit())
        {
            return rest.parse().ok();
        }
    }
    None
}

/// What the data volume of `item` holds, and how `image` is given it. A `PGDATA` the row
/// sets itself is left to say where the cluster is, with the volume where it has always been.
async fn pg_storage(
    docker: &DockerClient,
    engine: Engine,
    item: &oxploy_infra::databases::DatabaseRecord,
    image: &str,
) -> JobResult<(pg_data::Holds, pg_data::Layout)> {
    let volume = format!("{}-data", item.app_name);
    let (holds, layout) = pg_data::inspect(docker, image, &volume, engine.volume_path()).await?;
    let own = item
        .env
        .as_deref()
        .is_some_and(|env| extra_env_pairs(env).any(|(name, _)| name == "PGDATA"));
    let layout = if own { pg_data::Layout::mounted_at(engine.volume_path()) } else { layout };
    Ok((holds, layout))
}

/// Run `script` with `sh -c` in a one-off container of `image` with `binds` mounted, where
/// it ends where the script ends.
async fn run_sh(
    docker: &DockerClient,
    image: &str,
    binds: Vec<String>,
    script: &str,
) -> JobResult<()> {
    let result = docker
        .run_container_to_exit(
            image,
            None,
            &["sh".to_owned(), "-c".to_owned(), script.to_owned()],
            binds,
        )
        .await
        .map_err(|e| {
            JobError::DeployFailed(format!("the upgrade step {script:?} could not run: {e}"))
        })?;
    if result.exit_code != 0 {
        return Err(JobError::DeployFailed(format!(
            "the upgrade step {script:?} failed (exit code {}): {}",
            result.exit_code,
            result.stderr.trim()
        )));
    }
    Ok(())
}

/// Upgrade the data directory of `item` to PostgreSQL `target_major` (DBS-031).
///
/// The target image is pulled first, so a major that does not exist fails before anything is
/// touched. Then the database, as it runs, dumps itself; the container stops and its data
/// directory is tarred beside the dump. Only then is the directory wiped: the target major
/// starts fresh on it (its entrypoint makes the database and user from the row's
/// environment, as any first start does) and the dump is restored into it. A failure after
/// the wipe puts the tar back and starts the old major again, so the database is left as it
/// was, on the old major, with the job failed and the reason naming why.
async fn run_upgrade(
    db: &DatabaseConnection,
    engine: Engine,
    item: &oxploy_infra::databases::DatabaseRecord,
    job_server_id: Option<&str>,
    data_dir: &str,
    target_major: &str,
) -> JobResult<()> {
    if engine != Engine::Postgres {
        return Err(JobError::DeployFailed(format!(
            "a major version upgrade is decided from `PG_VERSION`: only a PostgreSQL database \
             has one, not a {} database",
            engine.label()
        )));
    }
    let target: u32 = target_major.trim().parse().map_err(|_| {
        JobError::DeployFailed(format!("{target_major:?} is not a PostgreSQL major version number"))
    })?;
    let server_ctx =
        ServerContext::resolve(db, job_server_id.or(item.server_id.as_deref())).await?;
    let docker = server_ctx.docker();
    let target_image = format!("postgres:{target}-alpine");
    docker.pull_image_blocking(&target_image).await?;
    docker.pull_image_blocking(&item.docker_image).await?;
    let (holds, layout) = pg_storage(docker, engine, item, &item.docker_image).await?;
    let current = holds.major().ok_or_else(|| {
        JobError::DeployFailed(format!(
            "{} has no data directory to upgrade: it has never been deployed",
            item.app_name
        ))
    })?;
    let data_mount = layout.mount;
    if current == target {
        return Err(JobError::DeployFailed(format!(
            "{} is already on PostgreSQL {target}",
            item.app_name
        )));
    }
    let dir = database_dir(data_dir, &item.app_name)?.join("upgrade");
    server_ctx.create_dir_all(&dir).await.map_err(|e| {
        JobError::DeployFailed(format!(
            "could not make the upgrade backup directory of {}: {e}",
            item.app_name
        ))
    })?;
    let backup_bind = format!("{}:/oxploy-backup", dir.display());
    let volume = format!("{}-data:{data_mount}", item.app_name);
    let old_image = if pg_image_major(&item.docker_image) == Some(current) {
        item.docker_image.clone()
    } else {
        format!("postgres:{current}-alpine")
    };
    let mut old_item = item.clone();
    old_item.docker_image.clone_from(&old_image);
    // The old server, running, dumps itself. A later start of it is the restore path, so it
    // is started the ordinary way where it is not already up.
    let running = match docker.inspect_container(&item.app_name).await {
        Ok(inspect) => inspect.state.is_some_and(|state| state.running.unwrap_or(false)),
        Err(_) => false,
    };
    if !running {
        Box::pin(start_container(db, engine, &old_item, job_server_id, data_dir)).await?;
    }
    let dump_line = format!(
        "PGPASSWORD=\"$POSTGRES_PASSWORD\" pg_dump -U \"${{POSTGRES_USER:-postgres}}\" \
         -d \"${{POSTGRES_DB:-postgres}}\" -Fc > {data_mount}/oxploy-upgrade.dump"
    );
    let dumped =
        docker.exec_output(&item.app_name, &["sh", "-c", &dump_line], &[]).await.map_err(|e| {
            JobError::DeployFailed(format!("pg_dump could not run in {}: {e}", item.app_name))
        })?;
    if dumped.exit_code != 0 {
        return Err(JobError::DeployFailed(format!(
            "pg_dump of {} failed (exit code {}): {}",
            item.app_name,
            dumped.exit_code,
            dumped.stderr.trim()
        )));
    }
    run_sh(
        docker,
        &old_image,
        vec![volume.clone(), backup_bind.clone()],
        &format!("cp {data_mount}/oxploy-upgrade.dump /oxploy-backup/upgrade.dump"),
    )
    .await?;
    let _ = docker.stop_container(&item.app_name, Some(30)).await;
    let _ = docker.remove_container(&item.app_name, true).await;
    run_sh(
        docker,
        &old_image,
        vec![volume.clone(), backup_bind.clone()],
        &format!("tar -czf /oxploy-backup/data.tar.gz -C {data_mount} ."),
    )
    .await?;
    let password = decrypt_secret(&item.database_password)?;
    let user = item.database_user.clone().unwrap_or_else(|| "postgres".to_owned());
    let database = item.database_name.clone().unwrap_or_else(|| user.clone());
    let mut wiped = false;
    let upgraded: JobResult<()> = (async {
        run_sh(
            docker,
            &old_image,
            vec![volume.clone()],
            &format!("find {data_mount} -mindepth 1 -delete"),
        )
        .await?;
        wiped = true;
        let mut new_item = item.clone();
        new_item.docker_image.clone_from(&target_image);
        Box::pin(start_container(db, engine, &new_item, job_server_id, data_dir)).await?;
        let dump = server_ctx.files().read(&dir.join("upgrade.dump")).await.map_err(|e| {
            JobError::DeployFailed(format!("the upgrade dump could not be read back: {e}"))
        })?;
        let restored = docker
            .exec_with_stdin(
                &item.app_name,
                &[
                    "pg_restore",
                    "-U",
                    &user,
                    "-d",
                    &database,
                    "--clean",
                    "--if-exists",
                    "--no-owner",
                ],
                &[("PGPASSWORD", &password)],
                &dump,
            )
            .await
            .map_err(|e| {
                JobError::DeployFailed(format!(
                    "pg_restore could not run in {}: {e}",
                    item.app_name
                ))
            })?;
        if restored.exit_code != 0 {
            return Err(JobError::DeployFailed(format!(
                "pg_restore into {} failed (exit code {}): {}",
                item.app_name,
                restored.exit_code,
                restored.stderr.trim()
            )));
        }
        Ok(())
    })
    .await;
    match upgraded {
        Ok(()) => {
            oxploy_infra::databases::set_database_image(db, engine, &item.id, &target_image)
                .await?;
            info!(container = %item.app_name, "upgraded to PostgreSQL {target}");
            Ok(())
        }
        Err(original) => {
            if !wiped {
                // Nothing was touched: put the old server back where it was stopped for the tar.
                let _ =
                    Box::pin(start_container(db, engine, &old_item, job_server_id, data_dir)).await;
                return Err(original);
            }
            let _ = docker.stop_container(&item.app_name, Some(30)).await;
            let _ = docker.remove_container(&item.app_name, true).await;
            let restore = async {
                run_sh(
                    docker,
                    &old_image,
                    vec![volume.clone()],
                    &format!("find {data_mount} -mindepth 1 -delete"),
                )
                .await?;
                run_sh(
                    docker,
                    &old_image,
                    vec![volume.clone(), backup_bind.clone()],
                    &format!("tar -xzf /oxploy-backup/data.tar.gz -C {data_mount}"),
                )
                .await?;
                Box::pin(start_container(db, engine, &old_item, job_server_id, data_dir)).await
            }
            .await;
            match restore {
                Ok(()) => Err(JobError::DeployFailed(format!(
                    "the upgrade of {} to PostgreSQL {target} failed ({original}) and its backup \
                     was restored: it is back on PostgreSQL {current}",
                    item.app_name
                ))),
                Err(restore_error) => Err(JobError::DeployFailed(format!(
                    "the upgrade of {} to PostgreSQL {target} failed ({original}) and restoring \
                     its backup also failed ({restore_error}): the backup is under {} on the server",
                    item.app_name,
                    dir.display()
                ))),
            }
        }
    }
}
/// Build what the container of `item` runs with, start it, and wait until it is healthy.
#[allow(clippy::too_many_lines)]
async fn start_container(
    db: &DatabaseConnection,
    engine: Engine,
    item: &oxploy_infra::databases::DatabaseRecord,
    job_server_id: Option<&str>,
    data_dir: &str,
) -> JobResult<()> {
    let id = item.id.as_str();
    let target_server_id = job_server_id.or(item.server_id.as_deref());
    let server_ctx = ServerContext::resolve(db, target_server_id).await?;
    // A data directory of another major than the image's is not a first start that merely
    // failed: name it, so the upgrade route (DBS-031) is the way back, not a retry.
    let data_layout = if engine.is_postgres() {
        server_ctx.docker().pull_image_blocking(&item.docker_image).await?;
        let (holds, layout) =
            pg_storage(server_ctx.docker(), engine, item, &item.docker_image).await?;
        if let Some(data_major) = holds.major()
            && let Some(image_major) = pg_image_major(&item.docker_image)
            && data_major != image_major
        {
            return Err(JobError::DeployFailed(format!(
                "the data directory of {} is PostgreSQL {data_major} but its image {} is major \
                 {image_major}: upgrade it with POST /postgres/{{id}}/major-upgrade or restore \
                 the matching image",
                item.app_name, item.docker_image
            )));
        }
        layout
    } else {
        pg_data::Layout::mounted_at(engine.volume_path())
    };
    // A database that spoke TLS through a listener and no longer does loses it (P07.S22).
    if !item.enable_ssl {
        Box::pin(crate::db_tls::remove_listener(server_ctx.docker(), engine, &item.app_name)).await;
    }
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
    // A password the image would not keep reaches it as a stand-in, and the row's reaches the
    // server once the image has made the users (DBS-042).
    let stand_in = |value: &str| {
        (!engine.first_start_keeps(value)).then(|| engine.first_start_stand_in(value))
    };
    let application_stand_in = stand_in(&password);
    let root_stand_in = root_password.as_deref().and_then(stand_in);
    if let Some(stand_in) = &application_stand_in {
        env.insert("MYSQL_PASSWORD".into(), stand_in.clone());
    }
    if let Some(stand_in) = &root_stand_in {
        env.insert("MYSQL_ROOT_PASSWORD".into(), stand_in.clone());
    }
    // The API refuses a new extra environment that names one of those variables (DBS-045).
    append_extra_env(&mut env, item.env.as_deref())?;
    if let Some(pgdata) = data_layout.pgdata {
        env.insert("PGDATA".into(), pgdata);
    }

    let mut labels = HashMap::new();
    labels.insert("com.oxploy.type".into(), engine.slug().to_owned());
    labels.insert(SERVICE_ID.into(), id.to_owned());

    let mut port_bindings: Vec<(u16, u16, &'static str)> = Vec::new();
    if let (Some(host), Some(mut internal)) =
        (published_port(item.external_port), engine.internal_port())
    {
        // Where TLS is on and the server speaks it on a port of its own, the published port is
        // that one: a client from outside is given TLS, and the server's own port stays for the
        // shared network (P07.S03). Where a listener of Oxploy's own speaks it, that publishes
        // the port and the container publishes none, as nothing of it listens there (P07.S22).
        if item.enable_ssl
            && let Some(tls) = engine.tls()
            && let (Some(port), None) = (tls.port, tls.extra.listener)
        {
            internal = port;
        }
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
    let mut binds = vec![format!("{}-data:{}", item.app_name, data_layout.mount)];

    // The config file and the init scripts are written onto the server, and mounted.
    // Boxed: the deploy is also one step of a move between servers, whose future has a size
    // to keep.
    let files = Box::pin(write_database_files(db, &server_ctx, data_dir, engine, item)).await?;
    let config_binds: Vec<String> = files
        .iter()
        .filter(|bind| {
            engine.config().is_some_and(|config| {
                bind.ends_with(&format!(":{}:ro", config.path))
                    || bind.ends_with(":/etc/mysql/mysql.conf.d/oxploy.cnf:ro")
            })
        })
        .cloned()
        .collect();
    Box::pin(check_config(
        server_ctx.docker(),
        engine,
        &item.docker_image,
        &item.app_name,
        &config_binds,
    ))
    .await?;
    binds.extend(files);

    // The certificate the CA of the server issues for the database, written under its directory
    // and mounted where its server reads it (P07.S03). Boxed, as the files above are.
    let tls = if item.enable_ssl {
        // Dragonfly refuses to start with TLS and nothing to tell a client from another: its
        // password is that, as its CA is left out (P07.S21).
        if engine == Engine::Dragonfly && password.is_empty() {
            return Err(JobError::DeployFailed(format!(
                "{app_name} is a Dragonfly database with TLS on and no password: Dragonfly refuses \
                 to start with TLS unless a password is set or every client is asked for a \
                 certificate, and its CA is left out so that a client needs none",
                app_name = item.app_name
            )));
        }
        let tls = Box::pin(crate::db_tls::issue_and_write(db, &server_ctx, data_dir, engine, item))
            .await?;
        binds.extend(tls.binds.iter().cloned());
        Some(tls)
    } else {
        None
    };

    // The command the database stored, and the arguments that come after it: what makes the
    // server read its config file, what makes it speak TLS, then the extra arguments the
    // database stored, which come last so that they win.
    let stored_args = item.args.as_ref().filter(|_| engine.has_args());
    let (stored_command, extra_args) =
        match parse_db_command_and_args(item.command.as_deref(), stored_args) {
            Ok(parsed) => parsed,
            Err(e) => return Err(e),
        };
    // Only a row that holds a config file gets it mounted. Without one the
    // image must read its own configuration: an argument naming a file that is
    // not there stops the first start (Postgres says "could not access the
    // server configuration file").
    let mut after = config_args(engine, !config_binds.is_empty());
    after.extend(engine.default_args().iter().map(|part| part.to_string()));
    if let Some(tls) = &tls {
        after.extend(tls.args.iter().cloned());
    }
    after.extend(extra_args);
    let command = container_command(engine, stored_command, &password, after);

    let first_start = if engine.sets_first_superuser_password() {
        Some(FirstStart {
            engine,
            user: None,
            password: password.clone(),
            root_password: "cassandra".to_owned(),
            application_stand_in: None,
            root_stand_in: None,
        })
    } else {
        (application_stand_in.is_some() || root_stand_in.is_some()).then(|| FirstStart {
            engine,
            user: item.database_user.clone(),
            password: password.clone(),
            root_password: root_password.clone().unwrap_or_default(),
            application_stand_in,
            root_stand_in,
        })
    };

    let target_network = crate::deploy::resolve_target_network_for_server(
        db,
        item.network_id.as_deref(),
        server_ctx.server_id(),
    )
    .await?;

    // The listener speaks TLS for a port the server takes no certificate for (P07.S22): it gets
    // the certificate files, the network of the container, and the port the database publishes.
    debug!(
        engine = %engine.slug(),
        enable_ssl = item.enable_ssl,
        tls_present = tls.is_some(),
        listener_kind = engine.tls_listener().is_some(),
        "deploy listener decision"
    );
    let listener =
        tls.as_ref().filter(|_| engine.tls_listener().is_some()).map(|tls| ListenerSpec {
            engine,
            files: &tls.files,
            network: &target_network.name,
            host_port: published_port(item.external_port),
        });

    pull_start_and_wait_healthy(
        db,
        server_ctx.docker(),
        ContainerSpec {
            app_name: &item.app_name,
            docker_image: &item.docker_image,
            hardening: database_hardening(engine, &item.docker_image),
            env,
            labels,
            binds,
            port_bindings,
            command,
            resources: build_db_resources(
                item.cpu_limit.as_deref(),
                item.memory_limit.as_deref(),
                item.memory_reservation.as_deref(),
            ),
            target_network: &target_network,
            health_check: health_check(engine, &item.docker_image, item.enable_ssl),
            first_start,
            listener,
        },
    )
    .await
}

#[cfg(test)]
#[allow(clippy::print_stderr, clippy::unwrap_used, clippy::expect_used, clippy::assert_is_empty)]
mod extra_env_tests {
    use super::*;

    #[test]
    fn only_the_default_image_of_an_engine_loses_capabilities() {
        for image in ["postgres:16-alpine", "postgres:18", "docker.io/library/postgres@sha256:00"] {
            let hardening = database_hardening(Engine::Postgres, image);
            assert!(hardening.only_capabilities.is_some(), "{image}");
        }
        for image in ["ghcr.io/me/postgres:16", "registry:5000/postgres", "postgres-ha:1"] {
            let hardening = database_hardening(Engine::Postgres, image);
            assert_eq!(hardening.only_capabilities, None, "{image}");
            assert!(hardening.no_new_privileges, "{image}");
            assert_eq!(hardening.pids_limit, Some(PIDS_LIMIT), "{image}");
        }
    }

    #[test]
    fn config_arguments_are_passed_only_when_the_file_is_mounted() {
        // A database with no stored config must start on the image's own
        // configuration; passing `-c config_file=...` without the mount
        // stops Postgres before its first health check.
        assert!(config_args(Engine::Postgres, false).is_empty());
        assert_eq!(
            config_args(Engine::Postgres, true),
            ["-c".to_owned(), "config_file=/etc/postgresql/postgresql.conf".to_owned()]
        );
        // MySQL and MariaDB are named their file directly: a build that does not include
        // the drop-in directory would never read it there, bad values included.
        assert_eq!(
            config_args(Engine::Mysql, true),
            ["--defaults-extra-file=/etc/mysql/conf.d/oxploy.cnf".to_owned()]
        );
        assert_eq!(
            config_args(Engine::Mariadb, true),
            ["--defaults-extra-file=/etc/mysql/conf.d/oxploy.cnf".to_owned()]
        );
        assert!(config_args(Engine::Mysql, false).is_empty());
        assert!(config_args(Engine::Mariadb, false).is_empty());
        // An engine with no config file never gets one.
        assert!(config_args(Engine::Sqlite, true).is_empty());
    }

    #[test]
    fn pg_major_reads_the_image_tag() {
        assert_eq!(pg_image_major("postgres:15-alpine"), Some(15));
        assert_eq!(pg_image_major("postgres:16"), Some(16));
        assert_eq!(pg_image_major("postgis/postgis:16-3.4"), Some(16));
        assert_eq!(pg_image_major("timescale/timescaledb:latest-pg16"), Some(16));
        assert_eq!(pg_image_major("postgres"), None);
        assert_eq!(pg_image_major("postgres:latest"), None);
    }

    #[test]
    fn the_database_health_check_uses_the_nanoseconds_the_docker_api_takes() {
        // Docker refuses an interval below one millisecond, and Bollard
        // passes these numbers through as nanoseconds: a value in
        // microseconds fails every database deploy with "Interval in
        // Healthcheck cannot be less than 1ms".
        let engines = [
            Engine::Postgres,
            Engine::Mysql,
            Engine::Mariadb,
            Engine::Mongo,
            Engine::Redis,
            Engine::Libsql,
            Engine::Keydb,
            Engine::Dragonfly,
            Engine::Clickhouse,
            Engine::Sqlite,
            Engine::Valkey,
            Engine::Postgis,
            Engine::Timescaledb,
            Engine::Rustfs,
        ];
        for engine in engines {
            let check = health_check(engine, engine.default_image(), false);
            let interval = check.interval.unwrap_or_default();
            assert_eq!(interval, 5 * NANOS_PER_SECOND, "{engine:?}");
            assert_eq!(check.timeout, Some(30 * NANOS_PER_SECOND), "{engine:?}");
            assert_eq!(check.start_period, Some(300 * NANOS_PER_SECOND), "{engine:?}");
            assert_eq!(check.retries, Some(3), "{engine:?}");
            assert!(interval >= 1_000_000, "{engine:?} is below Docker's 1 ms floor");
            assert!(check.test.is_some(), "{engine:?} has no probe");
        }
    }

    #[test]
    fn append_extra_env_opens_sealed_and_passes_legacy_plain() {
        // Legacy plaintext passes through unchanged, with no key needed.
        let mut env = HashMap::new();
        append_extra_env(&mut env, Some("EXTRA=plain")).unwrap();
        assert_eq!(env.get("EXTRA").map(String::as_str), Some("plain"));

        // A sealed extra environment (P15.S03) opens before it reaches the
        // container. Sealing needs the data key from the process
        // environment, which a test cannot set safely, so without one this
        // run says why and proves nothing — run it with OXPLOY_DATA_KEY set.
        let Ok(hex) = std::env::var("OXPLOY_DATA_KEY") else {
            eprintln!("skipped: OXPLOY_DATA_KEY is not set");
            return;
        };
        let Ok(key) = oxploy_auth::parse_key(&hex) else {
            eprintln!("skipped: OXPLOY_DATA_KEY is not a usable key");
            return;
        };
        let sealed = format!("enc:{}", oxploy_auth::encrypt(&key, "s3cr3t-value").unwrap());
        let mut env = HashMap::new();
        append_extra_env(&mut env, Some(&format!("EXTRA={sealed}"))).unwrap();
        assert_eq!(env.get("EXTRA").map(String::as_str), Some("s3cr3t-value"));
    }
}
