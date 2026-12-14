//! The continuous archive of a PostgreSQL database (P08.S05, BAK-022).
//!
//! The server of the database archives every WAL segment it finishes into a
//! spool directory inside its own data directory: its `archive_command`
//! compresses the segment under a temporary name and renames it, so a segment
//! is in the spool only once it is whole. Oxploy ships what the spool holds to
//! the destination ([`ship_spool`]): after a backup that keeps the archive,
//! and every half minute from then on ([`ship_all`]). With the base backup the
//! same run takes ([`take_base_backup`]), the archive restores the database to
//! a moment ([`restore_to_moment`]).
//!
//! Nothing in the container is needed but PostgreSQL's own tools, `gzip`,
//! `tar` and `sh`.

use std::io;
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};
use oxploy_infra::db::entities::backup;
use oxploy_infra::docker::DockerClient;
use oxploy_infra::s3::S3Service;
use oxploy_infra::server::ServerContext;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWriteExt};
use tracing::{info, instrument, warn};

use crate::backup::Log;
use crate::{JobError, JobResult};

/// The directory inside the data directory where the server's archive command
/// drops the segments it finishes.
pub const SPOOL_DIR: &str = "oxploy_wal_spool";

/// The directory inside the data directory where a restore to a moment puts
/// the archived segments, which its `restore_command` reads.
pub const RESTORE_DIR: &str = "oxploy_wal";

/// How long a server may write one WAL segment before it is switched and
/// archived, so that a quiet database is archived within a minute too.
const ARCHIVE_TIMEOUT: &str = "60s";

/// PostgreSQL's data directory in its image, when the container names none.
const DEFAULT_DATA_DIR: &str = "/var/lib/postgresql/data";

/// How long the server is given to stop cleanly.
const STOP_TIMEOUT_SECS: i64 = 60;

/// How long the server is given to answer again after it was restarted.
const COMEBACK: Duration = Duration::from_secs(90);

/// How long a restore waits for the server to replay the archive and promote.
const RECOVERY_LIMIT: Duration = Duration::from_mins(15);

/// How long a restore gives the server to come up before it gives up on it
/// because it is not running.
const START_GRACE: Duration = Duration::from_secs(30);

/// How much of the WAL tar is held in memory while it is written into the
/// data directory.
const PIPE_BYTES: usize = 256 * 1024;

/// A base backup the restore of a moment reads, as its manifest in the
/// destination describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseBackup {
    /// When `pg_basebackup` was started, as RFC 3339.
    pub started_at: String,
    /// When `pg_basebackup` had returned, as RFC 3339: everything committed
    /// by then is in the backup.
    pub finished_at: String,
    /// The version of the server that was backed up, as `SHOW server_version`
    /// gives it.
    pub server_version: String,
    /// The same as `SHOW server_version_num` gives it.
    pub server_version_num: u32,
    /// The identifier of the cluster, as `pg_control_system()` gives it.
    pub system_identifier: String,
    /// The position of the checkpoint before the backup was taken, as a log
    /// sequence number: the archive is read from its segment on. Empty when
    /// the server did not tell, and then all of it is read.
    pub wal_from: String,
    /// How many bytes the backup holds in the destination.
    pub size_bytes: u64,
}

/// A base backup in the destination: its manifest, and where its file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseBackupRecord {
    /// What the manifest of the backup says.
    pub manifest: BaseBackup,
    /// The key of the backup itself, a tar archive of the data directory.
    pub tar_key: String,
}

/// An archived WAL segment in the destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalObject {
    /// The name of the segment, as a WAL file is named, with `.gz`.
    pub name: String,
    /// Its key in the destination.
    pub key: String,
    /// How many bytes it holds, compressed.
    pub size_bytes: u64,
}

/// What a restore to a moment reads: the base backup and the archived WAL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    /// The base backup, the newest one that ended before the moment.
    pub base: BaseBackupRecord,
    /// The moment, as RFC 3339.
    pub restore_to: String,
    /// The archived WAL the backup is replayed with.
    pub wal: Vec<WalObject>,
}

/// Where the data directory of a database is on its server, and the image of
/// its container: what a helper container needs to reach the data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataMount {
    /// The image of the database's container.
    pub image: String,
    /// The data directory, as the container sees it.
    pub data: String,
    /// What a helper container binds to reach the data directory, as `docker
    /// run -v` takes it.
    pub bind: String,
    /// Whether the container is a task of a Swarm service.
    pub swarm: bool,
}

/// The folder of the archive of `app_name` under `prefix`, ending in a slash.
/// It is beside the folder of the dumps, so the rotation of the dumps never
/// counts it.
#[must_use]
pub fn pitr_folder(app_name: &str, prefix: &str) -> String {
    let base = prefix.trim_end_matches('/');
    let base = if base.is_empty() { "backups" } else { base };
    format!("{base}/{app_name}/pitr/")
}

/// The key of the base backup a run started at `timestamp` uploads.
#[must_use]
pub fn base_backup_key(app_name: &str, prefix: &str, timestamp: &str) -> String {
    format!("{}base/{timestamp}.tar", pitr_folder(app_name, prefix))
}

/// The key of the manifest of the base backup at `tar_key`.
#[must_use]
pub fn manifest_key(tar_key: &str) -> String {
    tar_key
        .strip_suffix(".tar")
        .map_or_else(|| format!("{tar_key}.json"), |stem| format!("{stem}.json"))
}

/// The prefix the archived WAL is stored under, ending in a slash.
#[must_use]
pub fn wal_prefix(app_name: &str, prefix: &str) -> String {
    format!("{}wal/", pitr_folder(app_name, prefix))
}

/// The archive command of the server: compress the segment into the spool
/// under a temporary name, then rename it. `data` is a plain absolute path.
#[must_use]
pub fn archive_command(data: &str) -> String {
    let spool = format!("{data}/{SPOOL_DIR}");
    format!("gzip -c %p > {spool}/%f.gz.part && mv {spool}/%f.gz.part {spool}/%f.gz")
}

/// The settings a server reads to replay the archive up to `restore_to`.
#[must_use]
pub fn recovery_settings(data: &str, restore_to: &str) -> String {
    format!(
        "restore_command = 'gunzip -c {data}/{RESTORE_DIR}/%f.gz > \"%p\"'\nrecovery_target_time = \
         '{restore_to}'\nrecovery_target_action = 'promote'\n"
    )
}

/// Whether `path` is an absolute path of letters, digits, slashes, dots,
/// underscores and dashes: it can go into a setting and a shell script as it
/// is.
#[must_use]
pub fn is_plain_path(path: &str) -> bool {
    path.starts_with('/')
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'_' | b'-' | b'.'))
}

/// Whether `name` is what the archive command leaves in the spool: a WAL
/// segment or a timeline history file, compressed.
#[must_use]
pub fn is_shipped_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".gz") else {
        return false;
    };
    let (digits, history) =
        stem.strip_suffix(".history").map_or((stem, false), |timeline| (timeline, true));
    digits.len() == if history { 8 } else { 24 }
        && digits.bytes().all(|byte| byte.is_ascii_digit() || (b'A'..=b'F').contains(&byte))
}

/// Of a WAL file name, the number of its segment: the log and the segment
/// together, which grows along the archive. `None` for any other name.
#[must_use]
pub fn segment_number(name: &str) -> Option<u64> {
    if !is_shipped_name(name) || name.len() != 27 {
        return None;
    }
    u64::from_str_radix(&name[8..24], 16).ok()
}

/// Of a log sequence number such as `0/3000060`, the number of the segment it
/// is in, as [`segment_number`] counts them. `None` when it is not one.
#[must_use]
pub fn segment_of_lsn(lsn: &str) -> Option<u64> {
    let (log, offset) = lsn.trim().split_once('/')?;
    let log = u64::from_str_radix(log, 16).ok()?;
    let offset = u64::from_str_radix(offset, 16).ok()?;
    Some(((log << 32) | offset) >> 24)
}

/// The data directory of the PostgreSQL server in `container`: what its
/// `PGDATA` names, or the one of its image.
///
/// # Errors
///
/// Returns [`JobError::Infra`] when the container cannot be inspected, and
/// [`JobError::Other`] when its data directory is not a plain path.
pub async fn data_dir(docker: &DockerClient, container: &str) -> JobResult<String> {
    let info = docker.inspect_container(container).await?;
    let dir = info
        .config
        .as_ref()
        .and_then(|config| config.env.as_ref())
        .and_then(|env| env.iter().find_map(|entry| entry.strip_prefix("PGDATA=")))
        .unwrap_or(DEFAULT_DATA_DIR)
        .to_owned();
    if !is_plain_path(&dir) {
        return Err(JobError::Other(format!(
            "the data directory of {container} is '{dir}', which is not a plain absolute path"
        )));
    }
    Ok(dir)
}

/// Where the data directory of `container` is on its server: the volume or
/// the host directory it is mounted from.
///
/// # Errors
///
/// Returns [`JobError::Infra`] when the container cannot be inspected, and
/// [`JobError::Other`] when its data directory is not mounted, or is a
/// temporary file system, which no helper container can reach.
pub async fn data_mount(docker: &DockerClient, container: &str) -> JobResult<DataMount> {
    use bollard::models::MountPointTypeEnum;

    let info = docker.inspect_container(container).await?;
    let config = info.config.as_ref();
    let data = data_dir(docker, container).await?;
    let swarm = config
        .and_then(|config| config.labels.as_ref())
        .is_some_and(|labels| labels.contains_key("com.docker.swarm.service.id"));
    for mount in info.mounts.iter().flatten() {
        if mount.destination.as_deref() != Some(data.as_str()) {
            continue;
        }
        let (source, plain_path) = match mount.typ {
            Some(MountPointTypeEnum::VOLUME) => (mount.name.as_deref(), false),
            Some(MountPointTypeEnum::BIND) => (mount.source.as_deref(), true),
            _ => (None, false),
        };
        let source = source
            .filter(|source| !source.is_empty())
            .ok_or_else(|| {
                JobError::Other(format!(
                    "the data directory of {container} is mounted in a way no helper container can reach"
                ))
            })?;
        if plain_path && !is_plain_path(source) {
            return Err(JobError::Other(format!(
                "the data directory of {container} is mounted from '{source}', which is not a \
                 plain absolute path"
            )));
        }
        return Ok(DataMount {
            image: config.and_then(|config| config.image.clone()).unwrap_or_default(),
            bind: format!("{source}:{data}"),
            data,
            swarm,
        });
    }
    Err(JobError::Other(format!(
        "the data directory {data} of {container} is not on a volume, so no helper container can \
         write the restored cluster into it"
    )))
}

/// The owner of the data directory in `container`, as `chown` takes it.
async fn owner_of(docker: &DockerClient, container: &str, data: &str) -> JobResult<String> {
    let out = docker.exec_output(container, &["stat", "-c", "%u:%g", data], &[]).await?;
    if out.exit_code != 0 {
        return Err(JobError::Other(format!(
            "the owner of {data} in {container} could not be read (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    let owner = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if owner.is_empty() || !owner.bytes().all(|byte| byte.is_ascii_digit() || byte == b':') {
        return Err(JobError::Other(format!(
            "the owner of {data} in {container} reads '{owner}', which is not a user and a group"
        )));
    }
    Ok(owner)
}

/// Run a shell script in `container`, as root, and fail when it fails.
async fn run_script(docker: &DockerClient, container: &str, script: &str) -> JobResult<()> {
    let out = docker.exec_output(container, &["sh", "-c", script], &[]).await?;
    if out.exit_code != 0 {
        return Err(JobError::Other(format!(
            "a command in {container} failed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(())
}

pub(crate) fn pg_env(password: &str) -> Vec<(&'static str, &str)> {
    if password.is_empty() { Vec::new() } else { vec![("PGPASSWORD", password)] }
}

/// Run one statement or more in the server of `container` with `psql`, as
/// `user`, and return what it printed.
async fn psql(
    docker: &DockerClient,
    container: &str,
    user: &str,
    password: &str,
    database: &str,
    sql: &str,
) -> JobResult<String> {
    let database = if database.is_empty() { "postgres" } else { database };
    let out = docker
        .exec_output(
            container,
            &["psql", "-U", user, "-d", database, "-v", "ON_ERROR_STOP=1", "-At", "-c", sql],
            &pg_env(password),
        )
        .await?;
    if out.exit_code != 0 {
        return Err(JobError::Other(format!(
            "psql in {container} failed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Make the spool directory, owned as the data directory is, so the server
/// can write into it.
///
/// # Errors
///
/// Returns what the container reports when the directory cannot be made.
pub async fn ensure_spool(docker: &DockerClient, container: &str, data: &str) -> JobResult<()> {
    let spool = format!("{data}/{SPOOL_DIR}");
    run_script(
        docker,
        container,
        &format!(
            "set -eu\nmkdir -p {spool}\nowner=$(stat -c '%u:%g' {data})\nchown \"$owner\" \
             {spool}\nchmod 700 {spool}\n"
        ),
    )
    .await
}

/// Wait until the server of `container` answers `psql`, for at most `limit`.
async fn wait_for_server(
    docker: &DockerClient,
    container: &str,
    user: &str,
    password: &str,
    database: &str,
    limit: Duration,
) -> JobResult<()> {
    let started = Instant::now();
    loop {
        let out = docker
            .exec_output(
                container,
                &["psql", "-U", user, "-d", database, "-At", "-c", "SELECT 1"],
                &pg_env(password),
            )
            .await;
        if matches!(&out, Ok(out) if out.exit_code == 0) {
            return Ok(());
        }
        if started.elapsed() >= limit {
            return Err(JobError::Other(format!(
                "the server of {container} did not answer again within {} seconds after it was \
                 restarted",
                limit.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Turn WAL archiving on in the server of `container`, and say in `log` what
/// was done for it. `archive_mode` and `wal_level` are read by the postmaster
/// only when it starts, so the container is restarted when one of them has to
/// change; the rest is a reload.
///
/// # Errors
///
/// Returns what the container reports when a statement fails or the restart
/// does not bring the server back, and [`JobError::Other`] when archiving is
/// still off afterwards.
#[instrument(skip_all, fields(container))]
pub(crate) async fn enable_archiving(
    docker: &DockerClient,
    container: &str,
    data: &str,
    user: &str,
    password: &str,
    database: &str,
    log: &Log<'_>,
) -> JobResult<()> {
    ensure_spool(docker, container, data).await?;
    let setting = |name: &'static str| {
        let sql = format!("SELECT current_setting('{name}')");
        async move { psql(docker, container, user, password, database, &sql).await }
    };
    let wal_level = setting("wal_level").await?;
    let archive_mode = setting("archive_mode").await?;
    let restart = archive_mode != "on" || wal_level == "minimal";

    let command = archive_command(data);
    // One statement per psql call: several statements in a single `-c` run
    // in one transaction, and ALTER SYSTEM refuses to run inside one.
    let mut statements = vec![
        format!("ALTER SYSTEM SET archive_command = '{command}'"),
        format!("ALTER SYSTEM SET archive_timeout = '{ARCHIVE_TIMEOUT}'"),
        "ALTER SYSTEM SET archive_mode = 'on'".to_owned(),
    ];
    if wal_level == "minimal" {
        statements.push("ALTER SYSTEM SET wal_level = 'replica'".to_owned());
    }
    for statement in &statements {
        psql(docker, container, user, password, database, statement).await?;
    }
    psql(docker, container, user, password, database, "SELECT pg_reload_conf()").await?;
    log.say(format!(
        "WAL archiving is on for {container}: a segment is archived within {ARCHIVE_TIMEOUT}"
    ))
    .await;

    if restart {
        log.say(format!(
            "Restarting the server of {container}: archive_mode was '{archive_mode}' and wal_level \
             '{wal_level}', which the server reads when it starts"
        ))
        .await;
        docker.restart_container(container, Some(30)).await?;
        wait_for_server(docker, container, user, password, database, COMEBACK).await?;
        log.say(format!("The server of {container} is answering again")).await;
    }

    if setting("archive_mode").await? != "on" {
        return Err(JobError::Other(format!(
            "WAL archiving is still off on {container} after it was turned on"
        )));
    }
    Ok(())
}

/// Take a base backup of the server of `container` with `pg_basebackup`, as
/// the owner of its data directory, and upload it to `tar_key` with its
/// manifest beside it. The backup is streamed: nothing of it is held on the
/// Oxploy host.
///
/// # Errors
///
/// Returns what the container reports when `pg_basebackup` fails, and what
/// the destination reports when the backup cannot be uploaded.
#[instrument(skip_all, fields(container, tar_key))]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn take_base_backup(
    docker: &DockerClient,
    s3: &S3Service,
    container: &str,
    data: &str,
    user: &str,
    password: &str,
    database: &str,
    tar_key: &str,
    log: &Log<'_>,
) -> JobResult<BaseBackup> {
    let ask = |sql: &'static str| async move {
        psql(docker, container, user, password, database, sql).await
    };
    let started_at = Utc::now();
    let wal_from =
        ask("SELECT checkpoint_lsn FROM pg_control_checkpoint()").await.unwrap_or_default();
    let server_version = ask("SHOW server_version").await?;
    let version_num = ask("SHOW server_version_num").await?;
    let system_identifier =
        ask("SELECT system_identifier FROM pg_control_system()").await.unwrap_or_default();
    let owner = owner_of(docker, container, data).await?;
    let user = if user.is_empty() { "postgres" } else { user };
    let database = if database.is_empty() { "postgres" } else { database };

    log.say(format!("Taking a base backup of {container} with pg_basebackup")).await;
    // pg_basebackup's -d is a connection string, not a database name: a
    // bare name is read as a keyword without '=' and refused.
    let conninfo = format!("dbname={database}");
    let exec = docker
        .start_exec_output_as(
            container,
            owner.split(':').next(),
            &[
                "pg_basebackup",
                "-U",
                user,
                "-d",
                &conninfo,
                "-D",
                "-",
                "-F",
                "t",
                "-X",
                "fetch",
                "--checkpoint=fast",
                "--no-password",
            ],
            &pg_env(password),
        )
        .await?;
    let size_bytes = crate::backup::stream_exec_to_s3(
        exec,
        &oxploy_infra::s3::ObjectStore::S3(s3.clone()),
        tar_key,
        &format!("pg_basebackup of {container}"),
        log,
    )
    .await?;
    let finished_at = Utc::now();

    let manifest = BaseBackup {
        started_at: started_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        finished_at: finished_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        server_version,
        server_version_num: version_num.trim().parse().unwrap_or(0),
        system_identifier,
        wal_from,
        size_bytes,
    };
    let key = manifest_key(tar_key);
    let encoded = serde_json::to_vec(&manifest).map_err(|e| {
        JobError::Other(format!("the manifest of the base backup could not be encoded: {e}"))
    })?;
    s3.put_object(&key, &encoded).await?;
    log.say(format!(
        "The base backup is {tar_key} ({}), described by {key}",
        crate::backup::size(size_bytes)
    ))
    .await;
    Ok(manifest)
}

/// Ship what the spool of `container` holds to `prefix` in the destination,
/// and remove from the spool what was shipped. A segment is removed only
/// after its upload ended.
///
/// # Errors
///
/// Returns what the container and the destination report on the way. What was
/// uploaded before an error is not uploaded again: it is no longer in the
/// spool.
pub async fn ship_spool(
    docker: &DockerClient,
    container: &str,
    s3: &S3Service,
    data: &str,
    prefix: &str,
) -> JobResult<usize> {
    let spool = format!("{data}/{SPOOL_DIR}");
    let listed = docker.exec_output(container, &["ls", "-1", &spool], &[]).await?;
    if listed.exit_code != 0 {
        // A spool that is not there yet is archiving that was never turned on: nothing to ship.
        if listed.stderr.contains("No such file") {
            return Ok(0);
        }
        return Err(JobError::Other(format!(
            "the WAL spool of {container} could not be read (exit {}): {}",
            listed.exit_code,
            listed.stderr.trim()
        )));
    }
    let names: Vec<String> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .map(str::trim)
        .filter(|name| is_shipped_name(name))
        .map(str::to_owned)
        .collect();

    let nothing = Log::new("");
    let mut shipped = Vec::with_capacity(names.len());
    for name in names {
        let path = format!("{spool}/{name}");
        let exec = docker.start_exec_output(container, &["cat", &path], &[]).await?;
        crate::backup::stream_exec_to_s3(
            exec,
            &oxploy_infra::s3::ObjectStore::S3(s3.clone()),
            &format!("{prefix}{name}"),
            &format!("the WAL segment {name} of {container}"),
            &nothing,
        )
        .await?;
        shipped.push(path);
    }
    for batch in shipped.chunks(100) {
        let mut removal = vec!["rm", "-f"];
        removal.extend(batch.iter().map(String::as_str));
        run_script(docker, container, &shell_words(&removal)).await?;
    }
    Ok(shipped.len())
}

/// Quote each word for a shell, and join them: a command with words of its
/// own, as `sh -c` reads it.
fn shell_words(words: &[&str]) -> String {
    words
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every base backup of `app_name` in the destination, oldest first: a file
/// that is a tar archive, with the manifest of the same name.
///
/// # Errors
///
/// Returns what the destination reports when it cannot be listed or read.
pub async fn base_backups(
    s3: &S3Service,
    app_name: &str,
    prefix: &str,
) -> JobResult<Vec<BaseBackupRecord>> {
    let folder = format!("{}base/", pitr_folder(app_name, prefix));
    let objects = s3.list_every_object_with_sizes(&folder).await?;
    let mut records = Vec::new();
    for object in &objects {
        let Some(stem) =
            object.key.strip_prefix(&folder).and_then(|name| name.strip_suffix(".json"))
        else {
            continue;
        };
        let Some(tar) = objects.iter().find(|other| other.key == format!("{folder}{stem}.tar"))
        else {
            continue;
        };
        let encoded = match s3.get_object(&object.key).await {
            Ok(encoded) => encoded,
            Err(e) => {
                warn!(key = %object.key, error = %e, "the manifest of a base backup could not be read");
                continue;
            }
        };
        match serde_json::from_slice::<BaseBackup>(&encoded) {
            Ok(mut manifest) => {
                manifest.size_bytes = tar.size_bytes;
                records.push(BaseBackupRecord { manifest, tar_key: tar.key.clone() });
            }
            Err(e) => {
                warn!(key = %object.key, error = %e, "the manifest of a base backup cannot be read");
            }
        }
    }
    Ok(records)
}

/// Keep the newest `keep` base backups of `app_name`, delete the older ones
/// and the WAL archived before the oldest one kept. What cannot be deleted is
/// said in `log` and does not fail the backup.
pub(crate) async fn rotate(
    s3: &S3Service,
    app_name: &str,
    prefix: &str,
    keep: usize,
    log: &Log<'_>,
) -> JobResult<()> {
    let records = base_backups(s3, app_name, prefix).await?;
    if records.len() <= keep {
        return Ok(());
    }
    let retired = &records[..records.len() - keep];
    let oldest_kept = &records[retired.len()];
    for record in retired {
        for key in [&record.tar_key, &manifest_key(&record.tar_key)] {
            match s3.delete_object(key).await {
                Ok(()) => log.say(format!("Rotation deleted the base backup {key}")).await,
                Err(e) => log.say(format!("Rotation could not delete {key}: {e}")).await,
            }
        }
    }
    let Some(first) = segment_of_lsn(&oldest_kept.manifest.wal_from) else {
        return Ok(());
    };
    let folder = wal_prefix(app_name, prefix);
    for object in s3.list_every_object_with_sizes(&folder).await? {
        let Some(name) = object.key.strip_prefix(&folder) else {
            continue;
        };
        if segment_number(name).is_some_and(|number| number < first) {
            match s3.delete_object(&object.key).await {
                Ok(()) => {
                    info!(key = %object.key, "deleted WAL archived before the oldest kept base backup");
                }
                Err(e) => warn!(
                    key = %object.key,
                    error = %e,
                    "a WAL segment older than the oldest kept base backup could not be deleted"
                ),
            }
        }
    }
    log.say(format!(
        "Rotation keeps {keep} base backups and the WAL archived from {} on",
        oldest_kept.tar_key
    ))
    .await;
    Ok(())
}

/// Every archived WAL segment of `app_name` from the segment of `wal_from` on,
/// with every timeline history file, oldest first.
pub async fn wal_from(
    s3: &S3Service,
    app_name: &str,
    prefix: &str,
    wal_from: &str,
) -> JobResult<Vec<WalObject>> {
    wal_in_folder(s3, &wal_prefix(app_name, prefix), wal_from).await
}

/// Every archived WAL segment under `folder` from the segment of `wal_from`
/// on, with every timeline history file, oldest first.
pub(crate) async fn wal_in_folder(
    s3: &S3Service,
    folder: &str,
    wal_from: &str,
) -> JobResult<Vec<WalObject>> {
    let first = segment_of_lsn(wal_from);
    Ok(s3
        .list_every_object_with_sizes(folder)
        .await?
        .into_iter()
        .filter_map(|object| {
            let name = object.key.strip_prefix(&folder)?.to_owned();
            let wanted = segment_number(&name).map_or_else(
                || is_shipped_name(&name),
                |number| first.is_none_or(|first| number >= first),
            );
            wanted.then_some(WalObject { name, key: object.key, size_bytes: object.size_bytes })
        })
        .collect())
}

/// One pass of the shipper: ship the spool of every backup that keeps an
/// archive, whatever became of the others. A backup whose database cannot be
/// reached is warned of and tried again on the next pass.
pub async fn ship_all(db: &DatabaseConnection) {
    let rows = backup::Entity::find().filter(backup::Column::WalArchiving.eq(true)).all(db).await;
    let rows = match rows {
        Ok(rows) => rows,
        Err(e) => {
            warn!(error = %e, "the backups that keep a WAL archive could not be read");
            return;
        }
    };
    for record in rows {
        if let Err(e) = ship_one(db, &record).await {
            warn!(
                backup_id = %record.backup_id,
                app_name = %record.app_name,
                error = %e,
                "the WAL spool of a backup could not be shipped; it is tried again"
            );
        }
    }
}

async fn ship_one(db: &DatabaseConnection, record: &backup::Model) -> JobResult<()> {
    let server_id = match crate::worker::resolve_backup_target(db, &record.backup_id).await? {
        Some(resolved) => resolved.server_id,
        None => {
            return Err(JobError::NotFound {
                resource_type: "database of the backup".to_owned(),
                id: record.app_name.clone(),
            });
        }
    };
    let server_ctx = ServerContext::resolve(db, server_id.as_deref()).await?;
    let service = record.service_name.clone().unwrap_or_else(|| record.app_name.clone());
    let container =
        crate::restore::lookup_container(db, server_ctx.docker(), record, &service).await?;
    let data = data_dir(server_ctx.docker(), &container).await?;
    let destination = crate::worker::build_s3_for_destination(db, &record.destination_id).await?;
    ship_spool(
        server_ctx.docker(),
        &container,
        &destination,
        &data,
        &wal_prefix(&record.app_name, &record.prefix),
    )
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Restore to a moment
// ---------------------------------------------------------------------------

/// What the helper container does with the base backup: the data directory is
/// emptied, then the archive is extracted into it. `$1` is the data directory.
const BASE_SCRIPT: &str =
    "set -eu\ncd \"$1\"\nfind . -mindepth 1 -maxdepth 1 -exec rm -rf {} +\ntar xf -\n";

/// What the helper container does with the archived WAL: the archive is
/// extracted, the new directories are given to the owner of the data
/// directory, and the recovery settings replace those of the backup. `$1` is
/// the data directory.
const WAL_SCRIPT: &str = "set -eu\ncd \"$1\"\ntar xf -\nowner=$(stat -c '%u:%g' .)\nchown -R \
     \"$owner\" oxploy_wal recovery.signal\ntouch postgresql.auto.conf\nsed -i -e \
     '/^restore_command[[:space:]]*=/d' -e '/^recovery_target_time[[:space:]]*=/d' -e \
     '/^recovery_target_action[[:space:]]*=/d' postgresql.auto.conf\ncat oxploy_recovery.conf \
     >> postgresql.auto.conf\nrm -f oxploy_recovery.conf\n";

/// The header of one entry of a tar archive, as `tar` reads it: `name` is
/// short, and `size` is what the entry holds. A directory holds nothing.
fn tar_header(name: &str, size: u64, directory: bool) -> [u8; 512] {
    let mut block = [0u8; 512];
    let name = name.as_bytes();
    block[..name.len()].copy_from_slice(name);
    block[100..108].copy_from_slice(if directory { b"0000700\0" } else { b"0000600\0" });
    block[108..116].copy_from_slice(b"0000000\0");
    block[116..124].copy_from_slice(b"0000000\0");
    block[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
    block[136..148].copy_from_slice(b"00000000000\0");
    block[156] = u8::from(directory).saturating_mul(b'5' - b'0') + b'0';
    block[257..263].copy_from_slice(b"ustar\0");
    block[263..265].copy_from_slice(b"00");
    block[148..156].fill(b' ');
    let checksum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
    block[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
    block
}

/// How many bytes of zeros follow an entry of `size` bytes, up to the next
/// 512-byte block.
fn padding(size: u64) -> usize {
    (512 - (size % 512) as usize) % 512
}

/// A task feeding the pipe a helper container reads, which is aborted when
/// nothing waits for it, so the downloads it makes stop with the container.
struct Feeding(tokio::task::JoinHandle<()>);

impl Drop for Feeding {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The archive a helper container reads to put the WAL and the recovery
/// settings into the data directory: every segment of `moment`, streamed from
/// the destination one after the other, `recovery.signal` and the settings.
fn wal_tar(
    s3: &S3Service,
    mount: &DataMount,
    moment: &Moment,
) -> (tokio::io::DuplexStream, Feeding) {
    use tokio::io::AsyncReadExt;

    let (reader, mut writer) = tokio::io::duplex(PIPE_BYTES);
    let s3 = s3.clone();
    let entries = moment.wal.clone();
    let settings = recovery_settings(&mount.data, &moment.restore_to);
    let task = tokio::spawn(async move {
        let written = async {
            writer.write_all(&tar_header("oxploy_wal/", 0, true)).await?;
            for entry in &entries {
                writer
                    .write_all(&tar_header(
                        &format!("oxploy_wal/{}", entry.name),
                        entry.size_bytes,
                        false,
                    ))
                    .await?;
                let body = s3
                    .get_object_stream(&entry.key)
                    .await
                    .map_err(|e| io::Error::other(e.to_string()))?;
                let mut body = body.into_async_read().take(entry.size_bytes);
                let copied = tokio::io::copy(&mut body, &mut writer).await?;
                if copied != entry.size_bytes {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        format!(
                            "{} held {copied} bytes in the destination, not {}",
                            entry.key, entry.size_bytes
                        ),
                    ));
                }
                writer.write_all(&vec![0u8; padding(entry.size_bytes)]).await?;
            }
            let length = settings.len() as u64;
            writer.write_all(&tar_header("recovery.signal", 0, false)).await?;
            writer.write_all(&tar_header("oxploy_recovery.conf", length, false)).await?;
            writer.write_all(settings.as_bytes()).await?;
            writer.write_all(&vec![0u8; padding(length)]).await?;
            writer.write_all(&[0u8; 1024]).await?;
            Ok::<(), io::Error>(())
        }
        .await;
        let _ = writer.shutdown().await;
        if let Err(e) = written {
            warn!(error = %e, "the archived WAL could not be streamed into the data directory");
        }
    });
    (reader, Feeding(task))
}

/// Run `script` in a short-lived container of the database's image, with the
/// data directory bound where the database sees it, and `reader` on its
/// standard input.
async fn run_helper<R>(
    docker: &DockerClient,
    mount: &DataMount,
    script: &str,
    reader: R,
    what: &str,
) -> JobResult<()>
where
    R: AsyncRead + Unpin + Send,
{
    let (result, _) = docker
        .run_container_with_stdin_stream(
            &mount.image,
            &["sh", "-c", script, "oxploy", &mount.data],
            vec![mount.bind.clone()],
            reader,
        )
        .await?;
    if result.exit_code != 0 {
        return Err(JobError::RestoreFailed(format!(
            "{what}: the helper container of the image {} ended with exit code {}: {}",
            mount.image,
            result.exit_code,
            result.stderr.trim()
        )));
    }
    Ok(())
}

/// Replace the cluster in the data directory of `mount` with the base backup
/// of `moment`, and write the archived WAL and the recovery settings beside
/// it. The database is stopped while it runs. Returns how many bytes went in.
async fn replace_cluster(
    docker: &DockerClient,
    s3: &S3Service,
    mount: &DataMount,
    moment: &Moment,
    log: &Log<'_>,
) -> JobResult<u64> {
    log.say(format!(
        "Replacing everything in {} with the base backup {}",
        mount.data, moment.base.tar_key
    ))
    .await;
    let base = s3.get_object_stream(&moment.base.tar_key).await?;
    run_helper(
        docker,
        mount,
        BASE_SCRIPT,
        base.into_async_read(),
        "the base backup could not be extracted into the data directory",
    )
    .await?;

    let bytes = moment
        .wal
        .iter()
        .fold(moment.base.manifest.size_bytes, |sum, wal| sum.saturating_add(wal.size_bytes));
    log.say(format!(
        "Writing {} archived WAL segment(s), {} in all, and the settings that end the replay at {}",
        moment.wal.len(),
        crate::backup::size(bytes),
        moment.restore_to
    ))
    .await;
    let (reader, feeding) = wal_tar(s3, mount, moment);
    let written = run_helper(
        docker,
        mount,
        WAL_SCRIPT,
        reader,
        "the archived WAL could not be written into the data directory",
    )
    .await;
    drop(feeding);
    written?;
    Ok(bytes)
}

/// Wait until the server of `container` has replayed the archive and left
/// recovery, and say in `log` how long it takes. A server that is not running
/// is given [`START_GRACE`] to come up; after that its last lines are the error.
/// Where the server is a Swarm service its task is looked up again each pass,
/// and the id of the task that left recovery is answered for the caller.
async fn wait_out_of_recovery(
    docker: &DockerClient,
    container: &str,
    service: Option<&str>,
    user: &str,
    password: &str,
    database: &str,
    log: &Log<'_>,
) -> JobResult<String> {
    let started = Instant::now();
    let mut said = Instant::now();
    loop {
        let current = match service {
            Some(service) => docker
                .find_swarm_container(service)
                .await
                .ok()
                .flatten()
                .unwrap_or_else(|| container.to_owned()),
            None => container.to_owned(),
        };
        if started.elapsed() >= RECOVERY_LIMIT {
            let tail = docker.container_log_tail(&current, 40).await.unwrap_or_default();
            return Err(JobError::RestoreFailed(format!(
                "the server of {container} was still recovering after {} minutes. Its last lines:\n{tail}",
                RECOVERY_LIMIT.as_secs() / 60
            )));
        }
        let info = docker.inspect_container(&current).await?;
        let running = info.state.as_ref().and_then(|state| state.running).unwrap_or(false);
        if running {
            let asked = docker
                .exec_output(
                    &current,
                    &[
                        "psql",
                        "-U",
                        user,
                        "-d",
                        database,
                        "-At",
                        "-c",
                        "SELECT pg_is_in_recovery()",
                    ],
                    &pg_env(password),
                )
                .await;
            if let Ok(out) = asked
                && out.exit_code == 0
                && String::from_utf8_lossy(&out.stdout).trim() == "f"
            {
                log.say(format!(
                    "PostgreSQL reached the moment and left recovery {} seconds after the start",
                    started.elapsed().as_secs()
                ))
                .await;
                return Ok(current);
            }
        } else if started.elapsed() >= START_GRACE {
            let tail = docker.container_log_tail(&current, 60).await.unwrap_or_default();
            return Err(JobError::RestoreFailed(format!(
                "the server of {container} is not running: the replay of the archive failed. Its \
                 last lines:\n{tail}"
            )));
        }
        if said.elapsed() >= Duration::from_secs(15) {
            log.say(format!(
                "PostgreSQL is replaying the archived WAL, {} seconds in",
                started.elapsed().as_secs()
            ))
            .await;
            said = Instant::now();
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// Take the recovery settings out of the server again, remove the directory
/// the archived WAL was written to, and make sure the spool is there for the
/// WAL the recovered cluster archives. What fails here is a warning: the
/// restore itself is over.
async fn clean_up_after_recovery(
    docker: &DockerClient,
    container: &str,
    data: &str,
    user: &str,
    password: &str,
    database: &str,
    log: &Log<'_>,
) {
    for statement in [
        "ALTER SYSTEM RESET restore_command",
        "ALTER SYSTEM RESET recovery_target_time",
        "ALTER SYSTEM RESET recovery_target_action",
    ] {
        if let Err(e) = psql(docker, container, user, password, database, statement).await {
            log.say(format!("The setting could not be taken out again: {e}")).await;
        }
    }
    let _ = psql(docker, container, user, password, database, "SELECT pg_reload_conf()").await;
    let directory = format!("{data}/{RESTORE_DIR}");
    if let Err(e) = run_script(docker, container, &format!("set -eu\nrm -rf {directory}\n")).await {
        log.say(format!("The directory {directory} was left in the data directory: {e}")).await;
    }
    if let Err(e) = ensure_spool(docker, container, data).await {
        log.say(format!("The WAL spool could not be made again: {e}")).await;
    }
}

/// The Swarm service of `container`, where it is a task of one: stopping
/// such a container only has Swarm replace it, so a restore scales the
/// service to zero instead of stopping its task.
async fn swarm_service_of(docker: &DockerClient, container: &str) -> Option<String> {
    let info = docker.inspect_container(container).await.ok()?;
    info.config
        .and_then(|config| config.labels)
        .and_then(|labels| labels.get("com.docker.swarm.service.name").cloned())
}

/// Restore the database in `container` to `moment`: the server is stopped,
/// its data directory is replaced with the base backup and the archived WAL,
/// and when it is started again PostgreSQL replays the archive up to the
/// moment and promotes the cluster. Everything in the cluster after the moment
/// is gone afterwards.
///
/// The server is started again however the restore went, with what the data
/// directory then holds. Returns how many bytes went into the data directory.
///
/// # Errors
///
/// Returns what the containers and the destination report on the way, and
/// [`JobError::RestoreFailed`] when the server does not leave recovery.
#[instrument(skip_all, fields(container))]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn restore_to_moment(
    docker: &DockerClient,
    s3: &S3Service,
    container: &str,
    user: &str,
    password: &str,
    database: &str,
    moment: &Moment,
    wal_folder: &str,
    log: &Log<'_>,
) -> JobResult<u64> {
    log.say("Switching to a new WAL segment and shipping what the server archived, so the archive reaches this moment")
        .await;
    // The segment the server is writing now: switching archives it, and the
    // moment may lie in it, so the restore waits until the archive holds it.
    let current = psql(docker, container, user, password, database, "SELECT pg_current_wal_lsn()")
        .await
        .ok()
        .and_then(|lsn| segment_of_lsn(&lsn));
    if let Err(e) =
        psql(docker, container, user, password, database, "SELECT pg_switch_wal()").await
    {
        log.say(format!("The server could not be switched to a new WAL segment: {e}")).await;
    }
    let data = data_dir(docker, container).await?;
    // Ship what the spool holds, then read the archive again: the moment was
    // planned before this switch, so the segment switched away from may not
    // stand in its list yet. The archiver works after the switch, so the
    // shipping is retried until the archive holds that segment.
    let mut owned = moment.clone();
    let mut shipped_total = 0usize;
    for _ in 0..15 {
        shipped_total += ship_spool(docker, container, s3, &data, wal_folder).await?;
        let listed = wal_in_folder(s3, wal_folder, &moment.base.manifest.wal_from).await?;
        if !listed.is_empty() {
            owned.wal = listed;
        }
        let reached = current.is_none_or(|segment| {
            owned.wal.iter().any(|entry| segment_number(&entry.name) == Some(segment))
        });
        if reached {
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    log.say(format!("{shipped_total} WAL segment(s) shipped before the stop")).await;

    let mount = data_mount(docker, container).await?;
    // Stop the server for the replace: a Swarm service is scaled to zero
    // (a stopped task is replaced at once, and the replacement would start
    // on the half-replaced data directory), a plain container is stopped.
    let service = swarm_service_of(docker, container).await;
    let replicas = match &service {
        Some(service) => {
            let replicas = crate::backup::service_replicas(docker, service).await?;
            log.say(format!("Scaling the Swarm service {service} from {replicas} to 0 replicas"))
                .await;
            docker.scale_service(service, 0).await.map_err(|e| {
                JobError::Other(format!("failed to scale the Swarm service {service} to 0: {e}"))
            })?;
            crate::backup::wait_for_service_stopped(docker, service).await?;
            replicas
        }
        None => {
            log.say(format!("Stopping {container}")).await;
            docker.stop_container(container, Some(STOP_TIMEOUT_SECS)).await?;
            1
        }
    };

    let outcome = replace_cluster(docker, s3, &mount, &owned, log).await;
    if let Err(e) = &outcome {
        log.say(format!(
            "The restore did not finish: {e}. The server is started again with what the data \
             directory holds"
        ))
        .await;
    }
    log.say(format!(
        "Starting {container}: PostgreSQL replays the archived WAL up to {} and promotes the \
         cluster",
        moment.restore_to
    ))
    .await;
    match &service {
        Some(service) => {
            docker.scale_service(service, replicas).await.map_err(|e| {
                JobError::RestoreFailed(format!(
                    "the Swarm service {service} could not be started again after the restore: {e}"
                ))
            })?;
        }
        None => {
            if let Err(e) = docker.start_container_by_name(container).await {
                return Err(JobError::RestoreFailed(format!(
                    "{container} could not be started again after the restore: {e}"
                )));
            }
        }
    }
    let bytes = outcome?;

    let started =
        wait_out_of_recovery(docker, container, service.as_deref(), user, password, database, log)
            .await?;
    clean_up_after_recovery(docker, &started, &mount.data, user, password, database, log).await;
    Ok(bytes)
}

#[cfg(test)]
mod tar_header_tests {
    use super::tar_header;

    /// The header fields land in their tar offsets and the checksum over
    /// the block (with the checksum field as spaces) matches what is
    /// stored, as `tar` verifies it.
    #[test]
    fn a_tar_header_carries_its_fields_and_checksum() {
        let block = tar_header("oxploy_wal/00000001000000000000000A", 16 * 1024 * 1024, false);
        assert_eq!(&block[100..108], b"0000600\0");
        assert_eq!(&block[124..136], b"00100000000\0");
        assert_eq!(block[156], b'0');
        assert_eq!(&block[257..263], b"ustar\0");
        let stored = std::str::from_utf8(&block[148..154]).unwrap_or_default();
        let mut sum: u32 = block.iter().enumerate().fold(0, |acc, (at, byte)| {
            acc + if (148..156).contains(&at) { u32::from(b' ') } else { u32::from(*byte) }
        });
        assert_eq!(format!("{sum:06o}"), stored);
        let dir = tar_header("oxploy_wal/", 0, true);
        assert_eq!(&dir[100..108], b"0000700\0");
        assert_eq!(dir[156], b'5');
    }
}
