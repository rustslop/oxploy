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

use std::path::{Path, PathBuf};

use oxploy_infra::databases::{
    DatabaseRecord, Engine, EngineTls, find_databases_with_tls, tls_certificate_names, tls_files,
};
use oxploy_infra::db::services::core::find_server_by_id;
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

/// The user the key is made over to, which the official images run their
/// server as: `postgres`, `mysql`, `mongodb`, `redis` and `valkey` are 999
/// there, as is the `keydb` of the image Coolify starts. The key is `0600`,
/// which PostgreSQL and MongoDB ask of it, so the server's own user has to
/// own it: a file bound into a container keeps the user it has on the server.
const FILES_UID: u32 = 999;

const SECONDS_PER_DAY: i64 = 86_400;

/// What is said where no data key is configured.
const NO_KEY: &str = "OXPLOY_DATA_KEY is not set: the key of a certificate is not stored unencrypted, so a \
     database with TLS cannot be deployed";

/// What a deploy is given for the TLS of a database.
#[derive(Debug, Clone)]
pub(crate) struct DeployTls {
    /// The bind that mounts the files, read-only, where the server reads them.
    pub bind: String,
    /// What the server needs on its command line, for the engine's own paths.
    pub args: Vec<String>,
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

/// Where the database `item` is: its server, which has to be a remote one, the names its
/// certificate answers to, and the data key.
///
/// The names are the address of its server, which a client from outside connects to through
/// the published port. Its container's name is the certificate's common name.
///
/// # Errors
///
/// With [`JobError::DeployFailed`] where the database is on the local host, which has no CA,
/// and where no data key is configured; with [`JobError::NotFound`] where its server is gone.
async fn locate(db: &DatabaseConnection, item: &DatabaseRecord) -> JobResult<Located> {
    let Some(server_id) = item.server_id.as_deref().filter(|id| !id.is_empty()) else {
        return Err(JobError::DeployFailed(format!(
            "{} has TLS on and no remote server: the CA of a server issues its certificate, and \
             the local host has none",
            item.app_name
        )));
    };
    let key = data_key()?;
    let server = find_server_by_id(db, server_id).await?.ok_or_else(|| JobError::NotFound {
        resource_type: "server".to_owned(),
        id: server_id.to_owned(),
    })?;
    Ok(Located {
        server_id: server_id.to_owned(),
        names: tls_certificate_names(&item.app_name, Some(&server.ip_address)),
        key,
    })
}

/// The TLS description of `engine`, or why a database of it is not made to speak TLS.
fn tls_of(engine: Engine) -> JobResult<EngineTls> {
    engine.tls().ok_or_else(|| {
        JobError::DeployFailed(format!(
            "{} is not made to speak TLS: its server takes no certificate here",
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
/// returned bind mounts read-only.
///
/// The key is made over to the user the server runs as, and nothing else may read it.
///
/// # Errors
///
/// With [`JobError`] when a file cannot be written, given its mode or made over, and where
/// `engine` is not made to speak TLS.
pub(crate) async fn write_files(
    server_ctx: &ServerContext,
    dir: &Path,
    engine: Engine,
    pair: &ca::Pair,
    ca_certificate: &str,
) -> JobResult<String> {
    let tls = tls_of(engine)?;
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
    let key_file = files.join(key_name);
    server_ctx.write_file_atomic(&key_file, key.as_bytes()).await.map_err(failed)?;
    server_ctx.set_file_mode(&key_file, 0o600).await.map_err(failed)?;
    // A file keeps the user it has on the server when it is bound into a container.
    let target = key_file.display().to_string();
    let out = server_ctx
        .executor()
        .exec(&format!("chown {FILES_UID}:{FILES_UID} {}", shell_word(&target)))
        .await?;
    if out.exit_code != 0 {
        return Err(JobError::DeployFailed(format!(
            "could not make the key of {name} over to user {FILES_UID}, which its server runs as \
             (exit code {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(format!("{}:{}:ro", files.display(), tls.dir))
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
    let located = locate(db, item).await?;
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
    let bind = write_files(server_ctx, &dir, engine, &pair, &certificate).await?;
    Ok(DeployTls {
        bind,
        args: tls.args.iter().map(|part| part.replace("$dir", tls.dir)).collect(),
    })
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
    let located = locate(db, item).await?;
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
    write_files(&server_ctx, &dir, engine, &pair, &certificate).await?;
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
