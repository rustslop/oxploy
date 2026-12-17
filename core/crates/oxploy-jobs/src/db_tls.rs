//! TLS for a database (DBS-020, P07.S03): its certificate and its renewal.
//!
//! A deploy asks for the certificate, which the internal CA of the server of
//! the database issues for it ([`issue_and_write`]), and mounts the
//! files where the engine's server reads them. The server keeps what it read
//! where it started, so a certificate issued again is worth nothing until it
//! is written and the container is started again: [`renew_pass`] does both,
//! every day, for each database whose certificate runs out within
//! [`RENEW_BEFORE_DAYS`] days and for each one whose files on the server are
//! not those its row holds, which is what a rotation of the CA leaves behind.
//!
//! Where the server of an engine takes no certificate for a port of its own,
//! a listener of Oxploy's own beside it speaks TLS for that port
//! ([`start_listener`], P07.S22): the same files, mounted into a second
//! container, and every request handed to the server over plaintext.

use std::path::{Path, PathBuf};

use bollard::models::{ContainerCreateBody, HostConfig, Mount, MountTypeEnum, PortBinding};
use oxploy_infra::databases::{
    DatabaseRecord, Engine, EngineTls, TLS_LISTENER_CONFIG_FILE, TlsListener,
    find_databases_with_tls, tls_certificate_names, tls_files, tls_listener_name,
};
use oxploy_infra::db::entities::enums::SqldNode;
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::docker::DockerClient;
use oxploy_infra::process::ProcessExecutor as _;
use oxploy_infra::server::ca::{self, Subject};
use oxploy_infra::server::{FileApi, ServerContext};
use sea_orm::DatabaseConnection;
use sea_orm::entity::prelude::TimeDateTimeWithTimeZone;
use tracing::{debug, info, instrument, warn};

use crate::{JobError, JobResult, db_deploy};

/// The kind a certificate of a database is issued for, as
/// `server_certificate.resource_kind` names it.
pub const RESOURCE_KIND: &str = "database";

/// How long before a certificate stops being valid the pass issues it again.
pub const RENEW_BEFORE_DAYS: i64 = 30;

/// When the pass runs: every day, a quarter past three. It is not tied to the
/// instance's zone, as nothing of it is shown as a time on a clock.
pub const RENEW_CRON: &str = "0 15 3 * * *";

const SECONDS_PER_DAY: i64 = 86_400;

/// What is said where no data key is configured.
const NO_KEY: &str = "OXPLOY_DATA_KEY is not set: the key of a certificate is not stored unencrypted, so a \
     database with TLS cannot be deployed";

/// What a deploy is given for the TLS of a database.
#[derive(Debug, Clone)]
pub(crate) struct DeployTls {
    /// The binds that mount the files, read-only, where the server reads them: the directory
    /// of the certificate files, and a file ClickHouse reads in `config.d` (P07.S21).
    pub binds: Vec<String>,
    /// What the server needs on its command line, for the engine's own paths.
    pub args: Vec<String>,
    /// The directory of the certificate files on the server, which the listener of the database
    /// mounts as the server does (P07.S22).
    pub files: PathBuf,
}

/// What one run of the pass came to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Renewed {
    /// The databases whose files were written: issued again, or not those of their row.
    pub written: usize,
    /// The containers started again among them, those that were running.
    pub restarted: usize,
    /// The databases the pass could not see to, by container name.
    pub failed: Vec<String>,
}

/// Where the database is, for the CA of its server to issue for it.
struct Located {
    server_id: String,
    /// The names its certificate answers to beside its container's name.
    names: Vec<String>,
    /// The data key.
    key: Vec<u8>,
}

impl From<ca::CaError> for JobError {
    fn from(err: ca::CaError) -> Self {
        match err {
            ca::CaError::Database(e) => Self::Database(e),
            ca::CaError::Infra(e) => Self::Infra(*e),
            ca::CaError::NoCa => Self::DeployFailed(
                "the server of the database has no CA certificate to issue its own".to_owned(),
            ),
        }
    }
}

/// `text` as one word for a shell on the server.
fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The directory of the database `app_name` under the data directory on the server, where its
/// files are written.
fn database_dir(data_dir: &str, app_name: &str) -> JobResult<PathBuf> {
    db_deploy::database_dir(data_dir, app_name)
}

/// The data key, under which the key of a certificate is stored and read.
///
/// # Errors
///
/// With [`JobError::DeployFailed`] where the key is configured and is not one, and where none
/// is.
fn data_key() -> Result<Vec<u8>, JobError> {
    let hex = std::env::var("OXPLOY_DATA_KEY").unwrap_or_default();
    if hex.is_empty() {
        return Err(JobError::DeployFailed(NO_KEY.to_owned()));
    }
    oxploy_auth::parse_key(&hex)
        .map_err(|e| JobError::DeployFailed(format!("OXPLOY_DATA_KEY is not a key: {e}")))
}

/// Where the database `item` is: its server, the names its certificate answers to, and the
/// data key.
///
/// The names are the address of its server, which a client from outside connects to through
/// the published port, and, where the engine has a listener, the name of the listener's
/// container, which a client on the shared network connects to (P07.S22). Its container's name
/// is the certificate's common name. A database on the local host takes the CA kept under
/// [`ca::LOCAL_SERVER_ID`]: the local host has no `server` row, but a clean single-server
/// install is where its databases speak TLS (P07.S03).
///
/// # Errors
///
/// With [`JobError::DeployFailed`] where no data key is configured; with
/// [`JobError::NotFound`] where its remote server is gone.
async fn locate(
    db: &DatabaseConnection,
    engine: Engine,
    item: &DatabaseRecord,
) -> JobResult<Located> {
    let key = data_key()?;
    let ca_id = ca::ca_server_id(item.server_id.as_deref());
    let mut names = if ca_id == ca::LOCAL_SERVER_ID {
        Vec::new()
    } else {
        let server = find_server_by_id(db, &ca_id).await?.ok_or_else(|| JobError::NotFound {
            resource_type: "server".to_owned(),
            id: ca_id.clone(),
        })?;
        tls_certificate_names(&item.app_name, Some(&server.ip_address))
    };
    let server_id = ca_id;
    if engine.tls_listener().is_some() {
        let listener = tls_listener_name(&item.app_name);
        if !names.contains(&listener) {
            names.push(listener);
        }
    }
    // sqld's replication client verifies the primary against the hardcoded TLS domain name
    // `sqld` (libsql-server `RpcClientConfig::configure` sets `.domain_name("sqld")`),
    // whatever host the primary URL names, so the primary's certificate must answer to it.
    if engine == Engine::Libsql && !names.iter().any(|name| name == "sqld") {
        names.push("sqld".to_owned());
    }
    // Loopback, which the container's own health probe and clients on the host use: without it
    // a verifying client that dials 127.0.0.1 or localhost fails the certificate, however sound.
    for loopback in ["localhost", "127.0.0.1"] {
        if !names.iter().any(|name| name == loopback) {
            names.push(loopback.to_owned());
        }
    }
    Ok(Located { server_id, names, key })
}

/// The TLS description of `engine`, or why a database of it is not made to speak TLS.
fn tls_of(engine: Engine) -> JobResult<EngineTls> {
    engine.tls().ok_or_else(|| {
        JobError::DeployFailed(format!(
            "{} is not made to speak TLS: it is a file and has no server",
            engine.label()
        ))
    })
}

/// The certificate, in PEM, of the CA of `server_id`.
async fn ca_certificate(db: &DatabaseConnection, server_id: &str) -> JobResult<String> {
    Ok(ca::find_ca(db, server_id).await?.ok_or(ca::CaError::NoCa)?.certificate)
}

/// Write the certificate `pair` and the certificate of the CA where the server of `engine`
/// reads them: under `dir` of the database on the server, in a directory of their own which the
/// first returned bind mounts read-only.
///
/// The key is made over to the user the image runs its server as, and nothing else may read it.
/// Where the server reads its pair under other names, a second pair is written beside them
/// (RustFS); where it reads its TLS from a file of its own, that file is written under `config`
/// and mounted by a second bind (ClickHouse) (P07.S21).
///
/// # Errors
///
/// With [`JobError`] when a file cannot be written, given its mode or made over, and where
/// `engine` is not made to speak TLS.
/// The uid the image of `engine` runs its server as, asked of the image itself (`id -u` in a
/// one-off container of it), or `fallback` where the image cannot say: an image without
/// `id`, or one that cannot be read here. The uid is the image's business (PostgreSQL's
/// Alpine build runs as 70, its Debian build as 999), and a key made over to the wrong one
/// is refused by the server before it starts.
pub(crate) async fn server_uid(
    server_ctx: &ServerContext,
    engine: Engine,
    image: &str,
    fallback: u32,
) -> u32 {
    let Some(user) = engine.server_user() else {
        return fallback;
    };
    let argv = vec!["id".to_owned(), "-u".to_owned(), user.to_owned()];
    match server_ctx.docker().run_container_to_exit(image, None, &argv, Vec::new()).await {
        Ok(result) if result.exit_code == 0 => result.stdout.trim().parse().unwrap_or(fallback),
        _ => fallback,
    }
}

pub(crate) async fn write_files(
    server_ctx: &ServerContext,
    dir: &Path,
    engine: Engine,
    image: &str,
    pair: &ca::Pair,
    ca_certificate: &str,
) -> JobResult<Vec<String>> {
    let tls = tls_of(engine)?;
    let uid = server_uid(server_ctx, engine, image, tls.files_uid).await;
    let files = dir.join("tls");
    let name = dir.file_name().and_then(|name| name.to_str()).unwrap_or("the database");
    let failed = |e: oxploy_infra::error::InfraError| {
        JobError::DeployFailed(format!("could not write the TLS files of {name}: {e}"))
    };
    server_ctx.create_dir_all(&files).await.map_err(failed)?;
    // The server reads the directory as a user of its own, so everyone has to be able to open it.
    server_ctx.set_file_mode(&files, 0o755).await.map_err(failed)?;

    let certificate = files.join(tls_files::CERTIFICATE);
    server_ctx
        .write_file_atomic(&certificate, pair.certificate.as_bytes())
        .await
        .map_err(failed)?;
    server_ctx.set_file_mode(&certificate, 0o644).await.map_err(failed)?;
    let ca = files.join(tls_files::CA);
    server_ctx.write_file_atomic(&ca, ca_certificate.as_bytes()).await.map_err(failed)?;
    server_ctx.set_file_mode(&ca, 0o644).await.map_err(failed)?;

    // MongoDB reads one file, the certificate then the key; the others read two.
    let (key_name, key) = if tls.one_pem {
        let mut joined = pair.certificate.trim_end().to_owned();
        joined.push('\n');
        joined.push_str(&pair.private_key);
        (tls_files::PAIR, joined)
    } else {
        (tls_files::KEY, pair.private_key.clone())
    };
    let other = if tls.one_pem { tls_files::KEY } else { tls_files::PAIR };
    server_ctx.remove_file_if_exists(&files.join(other)).await.map_err(failed)?;
    write_key(server_ctx, uid, name, &files.join(key_name), &key).await?;

    // The same pair under the names the server reads, as RustFS does in the directory it is
    // given; the common pair stays, as the pass reads it to tell whether the files are those of
    // the row.
    if let Some((certificate_name, second_key_name)) = tls.extra.pair_names {
        let second_certificate = files.join(certificate_name);
        server_ctx
            .write_file_atomic(&second_certificate, pair.certificate.as_bytes())
            .await
            .map_err(failed)?;
        server_ctx.set_file_mode(&second_certificate, 0o644).await.map_err(failed)?;
        write_key(server_ctx, uid, name, &files.join(second_key_name), &key).await?;
    }

    let mut binds = vec![format!("{}:{}:ro", files.display(), tls.dir)];
    // The file ClickHouse reads in `config.d`, beside the config file of the database, which is
    // `oxploy.xml`.
    if let Some(config) = tls.extra.config_file {
        let file = dir.join("config").join(config.path.rsplit('/').next().unwrap_or("tls"));
        server_ctx
            .write_file_atomic(&file, config.content.replace("$dir", tls.dir).as_bytes())
            .await
            .map_err(failed)?;
        // The image reads the file as a user of its own, so everyone has to be able to read it.
        server_ctx.set_file_mode(&file, 0o644).await.map_err(failed)?;
        binds.push(format!("{}:{}:ro", file.display(), config.path));
    }

    // What the listener of the database reads, beside the certificate files it mounts with it
    // (P07.S22).
    if let Some(listener) = tls.extra.listener {
        let file = files.join(TLS_LISTENER_CONFIG_FILE);
        server_ctx
            .write_file_atomic(&file, listener_config(engine, dir, listener)?.as_bytes())
            .await
            .map_err(failed)?;
        server_ctx.set_file_mode(&file, 0o644).await.map_err(failed)?;
    }
    Ok(binds)
}

/// What the listener of the database in `dir` is told (P07.S22).
///
/// # Errors
///
/// With [`JobError::DeployFailed`] where the directory has no name to hand requests to.
fn listener_config(engine: Engine, dir: &Path, listener: TlsListener) -> JobResult<String> {
    let Some(app_name) = dir.file_name().and_then(|name| name.to_str()) else {
        return Err(JobError::DeployFailed(
            "the directory of the database has no name, so there is no address to hand the \
             requests of its listener to"
                .to_owned(),
        ));
    };
    Ok(listener
        .config
        .replace("$port", &listener.port.to_string())
        .replace("$dir", listener.dir)
        .replace(
            "$upstream",
            &format!("{app_name}:{}", engine.internal_port().unwrap_or_default()),
        ))
}

/// Write the key of the database `name` to `file`, for the user its server runs as alone, and
/// make it over to that user.
///
/// # Errors
///
/// With [`JobError::DeployFailed`] when the key cannot be written, given its mode or made over.
async fn write_key(
    server_ctx: &ServerContext,
    uid: u32,
    name: &str,
    file: &Path,
    key: &str,
) -> JobResult<()> {
    let failed = |e: oxploy_infra::error::InfraError| {
        JobError::DeployFailed(format!("could not write the TLS files of {name}: {e}"))
    };
    server_ctx.write_file_atomic(file, key.as_bytes()).await.map_err(failed)?;
    server_ctx.set_file_mode(file, 0o600).await.map_err(failed)?;
    // A file keeps the user it has on the server when it is bound into a container.
    let out = server_ctx
        .executor()
        .exec(&format!("chown {}:{} {}", uid, uid, shell_word(&file.display().to_string())))
        .await?;
    if out.exit_code != 0 {
        // The panel process is not root (a single-server install run by hand, a development
        // host, CI): it cannot give the file to the user the engine runs as. A helper
        // container of the daemon runs as root whatever the panel's user is, with the files'
        // directory bound at its own path, and makes the file over there; a bind keeps the
        // user of the file on the server. Only where even that cannot run is the key left
        // readable by every user of the server, which some servers (PostgreSQL) refuse
        // outright, so the helper is tried before that fallback.
        let helper = match file.parent() {
            Some(dir) => {
                let argv =
                    vec!["chown".to_owned(), format!("{uid}:{uid}"), file.display().to_string()];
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
                    Ok(result) => {
                        format!("exit {}: {}", result.exit_code, result.stderr.trim())
                    }
                    Err(error) => error.to_string(),
                }
            }
            None => "no parent directory".to_owned(),
        };
        let made_over = helper.starts_with("exit 0");
        if made_over {
            info!(
                key = %file.display(),
                uid = uid,
                "the TLS key was made over to its server's user by a helper container"
            );
        }
        if !made_over {
            warn!(
                key = %file.display(),
                uid = uid,
                exit_code = out.exit_code,
                "the TLS key could not be made over to its server's user; it is left readable by \
                 every user of this server ({}): host chown: {}; helper: {}",
                name,
                out.stderr.trim(),
                helper
            );
            server_ctx.set_file_mode(file, 0o644).await.map_err(failed)?;
        }
    }
    Ok(())
}

/// Issue a certificate for the database from the CA of its server, write the files onto the
/// server, and say what the deploy mounts and passes (P07.S03).
///
/// # Errors
///
/// With [`JobError`] where the engine is not made to speak TLS, where [`locate`] fails, where a
/// name is not one a certificate can answer to, and where the files cannot be written.
pub(crate) async fn issue_and_write(
    db: &DatabaseConnection,
    server_ctx: &ServerContext,
    data_dir: &str,
    engine: Engine,
    item: &DatabaseRecord,
) -> JobResult<DeployTls> {
    let tls = tls_of(engine)?;
    let located = locate(db, engine, item).await?;
    let issued = ca::issue_for(
        db,
        &located.server_id,
        &Subject {
            kind: RESOURCE_KIND,
            id: &item.id,
            common_name: &item.app_name,
            names: &located.names,
        },
        Some(&located.key),
    )
    .await?;
    let pair = ca::pair_of(&issued, Some(&located.key))?;
    let certificate = ca_certificate(db, &located.server_id).await?;
    let dir = database_dir(data_dir, &item.app_name)?;
    let binds =
        write_files(server_ctx, &dir, engine, &item.docker_image, &pair, &certificate).await?;
    // A replica speaks TLS to its primary with what it needs as a client, and has no listener
    // of its own to give the server's arguments to.
    let replica = !tls.extra.replica_args.is_empty() && matches!(item.sqld_node, SqldNode::Replica);
    let args = if replica { tls.extra.replica_args } else { tls.args };
    Ok(DeployTls {
        binds,
        args: args.iter().map(|part| part.replace("$dir", tls.dir)).collect(),
        files: dir.join("tls"),
    })
}

/// The labels of the container of the listener of a database: the engine it speaks TLS for,
/// and the name of the database's own container. They do not name the id of the database, so
/// nothing that lists a resource's containers by that takes the listener for one of them.
fn listener_labels(engine: Engine, app_name: &str) -> std::collections::HashMap<String, String> {
    std::collections::HashMap::from([
        ("com.oxploy.type".to_owned(), format!("{}-tls", engine.slug())),
        ("com.oxploy.tlsOf".to_owned(), app_name.to_owned()),
    ])
}

/// Start the listener of the database `app_name` (P07.S22): a container of the listener's image
/// on `network`, with the certificate files in `files` mounted where it reads them, publishing
/// `host_port` on its port where the database has one. A listener an earlier deploy left is
/// replaced, as its files, its network or its port may have changed.
///
/// The listener has no health check: [`check_listener`] says whether it is still running once
/// the database is healthy, which is long after a listener that refused its files has stopped.
///
/// # Errors
///
/// With [`JobError::Infra`] where the image cannot be pulled or the container not made and
/// started.
pub(crate) async fn start_listener(
    docker: &DockerClient,
    engine: Engine,
    app_name: &str,
    network: &str,
    files: &Path,
    host_port: Option<u16>,
) -> JobResult<()> {
    let Some(listener) = engine.tls_listener() else {
        warn!(engine = %engine.slug(), "start_listener: engine has no TLS listener");
        return Ok(());
    };
    info!(engine = %engine.slug(), name = %tls_listener_name(app_name), "start_listener called");
    let name = tls_listener_name(app_name);
    docker.pull_image_blocking(listener.image).await?;
    let cmd: Vec<String> =
        listener.args.iter().map(|part| part.replace("$dir", listener.dir)).collect();
    let port = format!("{}/tcp", listener.port);
    // The image keeps its configuration and its data in two directories it declares as volumes;
    // they are a temporary file system here, so that each listener leaves no anonymous volume
    // behind. It reads the key as root, which its image runs it as, while the server reads it as
    // the user it was made over to.
    let scratch = ["/config", "/data"].map(|target| Mount {
        typ: Some(MountTypeEnum::TMPFS),
        target: Some(target.to_owned()),
        ..Default::default()
    });
    let host_config = HostConfig {
        auto_remove: Some(false),
        binds: Some(vec![format!("{}:{}:ro", files.display(), listener.dir)]),
        port_bindings: host_port.map(|host_port| {
            std::collections::HashMap::from([(
                port.clone(),
                Some(vec![PortBinding {
                    host_ip: Some("0.0.0.0".to_owned()),
                    host_port: Some(host_port.to_string()),
                }]),
            )])
        }),
        network_mode: Some(network.to_owned()),
        mounts: Some(scratch.to_vec()),
        ..Default::default()
    };
    // A listener that does not come up is retried once: a start the daemon refuses (or a
    // container that dies in its first instant) must not silently leave the database
    // without its listener while the deploy reports done.
    let mut last_error = String::new();
    for attempt in 1..=2 {
        let _ = docker.remove_container(&name, true).await;
        let created = match docker
            .create_and_start_container_body(
                &name,
                ContainerCreateBody {
                    image: Some(listener.image.to_owned()),
                    labels: Some(listener_labels(engine, app_name)),
                    exposed_ports: host_port.map(|_| vec![port.clone()]),
                    host_config: Some(host_config.clone()),
                    cmd: Some(cmd.clone()),
                    ..Default::default()
                },
            )
            .await
        {
            Ok(created) => created,
            Err(error) => {
                warn!(container = %name, attempt, error = %error, "the TLS listener could not be started");
                last_error = error.to_string();
                continue;
            }
        };
        let running = docker
            .inspect_container(&name)
            .await
            .is_ok_and(|inspect| inspect.state.is_some_and(|state| state.running.unwrap_or(false)));
        if running {
            info!(container = %name, id = %created, attempt, "the TLS listener of the database was started");
            return Ok(());
        }
        warn!(container = %name, id = %created, attempt, "the TLS listener was created but is not running");
        "created but not running".clone_into(&mut last_error);
    }
    Err(JobError::Infra(oxploy_infra::error::InfraError::OperationFailed(format!(
        "the TLS listener {name} could not be started: {last_error}"
    ))))
}

/// Whether the listener `name` is still running, or why it has stopped, with its last log lines
/// (P07.S22).
///
/// # Errors
///
/// With [`JobError::DeployFailed`] where it has stopped, and with [`JobError::Infra`] where it
/// cannot be read.
pub(crate) async fn check_listener(docker: &DockerClient, name: &str) -> JobResult<()> {
    let inspect = docker.inspect_container(name).await?;
    let state = inspect.state.ok_or_else(|| {
        JobError::DeployFailed(format!("the TLS listener {name} reports no state"))
    })?;
    if state.running.unwrap_or(false) {
        debug!(container = %name, "the TLS listener is running at the deploy check");
        return Ok(());
    }
    let log = docker
        .container_log_tail(name, db_deploy::FAILED_START_LOG_LINES)
        .await
        .unwrap_or_default();
    Err(JobError::DeployFailed(format!(
        "the TLS listener {name} stopped with exit code {} before the database was healthy; \
         its last log lines: {}",
        state.exit_code.unwrap_or_default(),
        db_deploy::last_log_lines(&log).join(" | ")
    )))
}

/// Remove the listener of the database `app_name`, where its engine has one and it is there
/// (P07.S22).
pub(crate) async fn remove_listener(docker: &DockerClient, engine: Engine, app_name: &str) {
    if engine.tls_listener().is_none() {
        return;
    }
    if let Err(error) = docker.remove_container(&tls_listener_name(app_name), true).await {
        debug!(container = %app_name, %error, "no TLS listener of the database to remove");
    }
}

/// Whether the certificate `row` has [`RENEW_BEFORE_DAYS`] days or more to go, and answers to
/// the names the database is asked for now.
fn worth_keeping(
    row: &oxploy_infra::db::entities::server_certificate::Model,
    common_name: &str,
    names: &[String],
) -> bool {
    let left =
        row.valid_until.unix_timestamp() - TimeDateTimeWithTimeZone::now_utc().unix_timestamp();
    if left < RENEW_BEFORE_DAYS * SECONDS_PER_DAY || row.common_name != common_name {
        return false;
    }
    let Ok(all) = ca::names_of(row) else { return false };
    all.first().is_some_and(|first| *first == common_name) && all.get(1..) == Some(names)
}

/// Issue the certificate of one database again if it runs out, or write the one its row holds if
/// the server has another; say whether the files were written and the container started again.
///
/// A container that is not running is left alone: it reads the files where it next starts.
///
/// # Errors
///
/// With [`JobError`] where the row cannot be read or written, the key read, or the files
/// written.
async fn renew_one(
    db: &DatabaseConnection,
    data_dir: &str,
    engine: Engine,
    item: &DatabaseRecord,
) -> Result<(bool, bool), JobError> {
    if engine.tls().is_none() {
        return Ok((false, false));
    }
    let located = locate(db, engine, item).await?;
    let subject = Subject {
        kind: RESOURCE_KIND,
        id: &item.id,
        common_name: &item.app_name,
        names: &located.names,
    };
    let row = match ca::find_issued(db, &located.server_id, RESOURCE_KIND, &item.id).await? {
        Some(row) if worth_keeping(&row, &item.app_name, &located.names) => row,
        _ => ca::issue_for(db, &located.server_id, &subject, Some(&located.key)).await?,
    };
    let pair = ca::pair_of(&row, Some(&located.key))?;
    let dir = database_dir(data_dir, &item.app_name)?;
    let server_ctx = ServerContext::resolve(db, Some(&located.server_id)).await?;
    let on_server = server_ctx
        .files()
        .read(&dir.join("tls").join(tls_files::CERTIFICATE))
        .await
        .unwrap_or_default();
    if on_server == pair.certificate.as_bytes() {
        debug!(container = %item.app_name, "the TLS files on the server are those of the row; left alone");
        return Ok((false, false));
    }
    let certificate = ca_certificate(db, &located.server_id).await?;
    write_files(&server_ctx, &dir, engine, &item.docker_image, &pair, &certificate).await?;
    info!(container = %item.app_name, "the TLS files of the database were written to the server");

    let docker = server_ctx.docker();
    let running = match docker.inspect_container(&item.app_name).await {
        Ok(inspect) => inspect.state.is_some_and(|state| state.running.unwrap_or(false)),
        Err(error) => {
            debug!(container = %item.app_name, error = %error, "no container of the database to start again");
            false
        }
    };
    if running {
        docker.restart_container(&item.app_name, Some(30)).await?;
        db_deploy::wait_healthy(docker, &item.app_name).await?;
        // The listener reads the files where it starts, as the server does (P07.S22).
        if engine.tls_listener().is_some()
            && let Err(error) =
                docker.restart_container(&tls_listener_name(&item.app_name), Some(10)).await
        {
            debug!(container = %item.app_name, %error, "no TLS listener of the database to start again");
        }
    }
    Ok((true, running))
}

/// Issue again, before it runs out, the certificate of every database that speaks TLS, and
/// write where its server reads it the one its row holds where the server has another (P07.S03).
///
/// A database the pass cannot see to is left for the next day and named in [`Renewed::failed`]:
/// the server goes on with the certificate it has.
#[instrument(skip_all)]
pub async fn renew_pass(db: &DatabaseConnection, data_dir: &str) -> Renewed {
    let mut renewed = Renewed::default();
    let databases = match find_databases_with_tls(db).await {
        Ok(databases) => databases,
        Err(error) => {
            warn!(error = %error, "the databases that speak TLS could not be read");
            return renewed;
        }
    };
    for (engine, item) in databases {
        match Box::pin(renew_one(db, data_dir, engine, &item)).await {
            Ok((written, restarted)) => {
                renewed.written += usize::from(written);
                renewed.restarted += usize::from(restarted);
            }
            Err(error) => {
                warn!(container = %item.app_name, error = %error, "the certificate of the database was not renewed");
                renewed.failed.push(item.app_name);
            }
        }
    }
    info!(
        written = renewed.written,
        restarted = renewed.restarted,
        failed = renewed.failed.len(),
        "database certificate renewal pass"
    );
    renewed
}
