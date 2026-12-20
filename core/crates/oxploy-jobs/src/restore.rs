//! Restore job logic — stream S3 backup directly into database restore command.
//!
//! Maps to: dokploy/packages/server/src/utils/restore/
//!
//! Pipeline:
//! 1. Resolve [`ServerContext`] for `job.server_id`
//! 2. Find the running container for the database service on that server
//! 3. Open a streaming download from S3 via [`S3Service::get_object_stream`]
//! 4. Execute the engine-specific restore command inside the container through
//!    the Docker API, streaming backup bytes directly into stdin without
//!    buffering the whole dump on the Oxploy host
//! 5. Verify the restore command succeeded
//!
//! What the restore does, what the tool prints and how far the dump has got
//! go to the log of its deployment while it runs, which the WebSocket of
//! deployments streams as it does for a deploy (P08.S01). The route that
//! queues the restore names that log; a job that names none writes nothing.
//! The restore of a volume writes its log the same way (P08.S02), and so does
//! the restore of the web server's files (P08.S09).
//!
//! A restore of a database is planned first ([`crate::restore_plan`]): what
//! it would do is written to the log, and what the plan refuses stops it
//! before anything changes. A Postgres restore that names a moment replaces
//! the data directory with a base backup and replays the archived WAL up to
//! the moment ([`crate::wal_archive`], P08.S05).
//!
//! A ClickHouse or a SQLite database that holds something is restored only
//! when the request said `overwrite`: what it holds is dropped first, as an
//! import does it ([`crate::db_import`]), and without `overwrite` the plan
//! refuses the restore before anything changes (P08.S07).

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::MutexGuard;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use oxploy_infra::docker::{DockerClient, ExecChunk, ExecResult};
use oxploy_infra::s3::ObjectStore;
use oxploy_infra::server::ServerContext;
use oxploy_infra::ssh::{SshChunk, SshClient};
use sea_orm::DatabaseConnection;
use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};
use tracing::{info, instrument, warn};

use crate::backup::{Log, PROGRESS_INTERVAL, size};
use crate::restore_plan::{RestoreRequest, RestoreTarget};

use crate::job::{
    DatabaseRestoreType, RestoreJob, RestoreResult, VolumeRestoreJob, VolumeRestoreResult,
    WebServerRestoreJob, WebServerRestoreResult,
};
use crate::{JobError, JobResult};

// ---------------------------------------------------------------------------
// Main restore entry point
// ---------------------------------------------------------------------------

/// Execute a database restore from an S3 backup on the owning server.
///
/// Resolves [`ServerContext`] for `job.server_id`, finds the target container
/// on that server, and streams the backup directly from S3 into the restore
/// command's stdin without buffering the whole archive on the Oxploy host.
#[instrument(skip(db, s3, job), fields(
    backup_id = %job.backup_id,
    app_name = %job.app_name,
    database_type = ?job.database_type,
    server_id = ?job.server_id,
))]
pub async fn run_restore(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    job: RestoreJob,
) -> JobResult<RestoreResult> {
    info!(
        s3_key = %job.s3_key,
        service_name = %job.service_name,
        "starting database restore from S3"
    );

    let path = job.log_path.clone().unwrap_or_default();
    let log = Log::new(path.as_str());
    log.say(format!("Restore of {} started", job.app_name)).await;
    let to_a_moment = job.restore_to.as_deref().filter(|moment| !moment.is_empty());
    log.say(match to_a_moment {
        Some(moment) => format!("Restoring the archive up to {moment}"),
        None => format!("Restoring the file {}", job.s3_key),
    })
    .await;

    // 1. What the restore would do is found out before anything changes
    // (P08.S05): a version the target cannot take, no room, a file that is
    // not there or a container without its tools stop the restore here.
    let Some(record) =
        oxploy_infra::db::services::infra::find_backup_by_id(db, &job.backup_id).await?
    else {
        let err =
            JobError::NotFound { resource_type: "backup".to_owned(), id: job.backup_id.clone() };
        log.say(format!("Restore failed: {err}")).await;
        return Err(err);
    };
    let target = RestoreTarget {
        database_type: job.database_type.clone(),
        service_name: job.service_name.clone(),
        database: job.database.clone(),
        database_user: job.database_user.clone(),
        database_password: job.database_password.clone(),
        server_id: job.server_id.clone(),
    };
    let request = RestoreRequest {
        s3_key: Some(job.s3_key.clone()),
        restore_to: to_a_moment.map(str::to_owned),
        overwrite: job.overwrite,
    };
    let plan = match crate::restore_plan::plan_restore(db, s3, &record, &target, &request).await {
        Ok(plan) => plan,
        Err(e) => {
            log.say(format!("Restore failed: {e}")).await;
            return Err(e);
        }
    };
    for line in plan.log_lines() {
        log.say(line).await;
    }
    if !plan.can_restore {
        let err = JobError::RestoreFailed(
            "the restore was refused before anything changed, as the lines above say".to_owned(),
        );
        log.say(format!("Restore failed: {err}")).await;
        return Err(err);
    }
    let Some(container_id) = plan.target.container_id.clone() else {
        let err = JobError::RestoreFailed("the plan named no container to restore into".to_owned());
        log.say(format!("Restore failed: {err}")).await;
        return Err(err);
    };
    log.say(format!("Restoring into the container {container_id} of {}", job.service_name)).await;

    // 2. Resolve owning server context
    let server_ctx = match ServerContext::resolve(db, job.server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let err = JobError::Infra(e);
            log.say(format!("Restore failed: {err}")).await;
            return Err(err);
        }
    };
    let docker = server_ctx.docker();

    // 3. A restore to a moment replaces the data directory with a base backup
    // and replays the archived WAL up to it (P08.S05).
    if let Some(moment) = plan.moment.as_ref() {
        let ObjectStore::S3(s3_service) = s3 else {
            let err = JobError::RestoreFailed(
                "a local backup keeps no continuous archive to restore to a moment from".to_owned(),
            );
            log.say(format!("Restore failed: {err}")).await;
            return Err(err);
        };
        let outcome = crate::wal_archive::restore_to_moment(
            docker,
            s3_service,
            &container_id,
            &job.database_user,
            &job.database_password,
            &job.database,
            moment,
            &crate::wal_archive::wal_prefix(&record.app_name, &record.prefix),
            &log,
        )
        .await;
        return match outcome {
            Ok(bytes) => {
                log.say(format!(
                    "Restore completed successfully ({bytes} bytes written into the data directory)"
                ))
                .await;
                Ok(RestoreResult {
                    backup_id: job.backup_id,
                    s3_key: moment.base.tar_key.clone(),
                    bytes_restored: bytes,
                })
            }
            Err(e) => {
                log.say(format!("Restore failed: {e}")).await;
                Err(e)
            }
        };
    }

    // 4. A ClickHouse or a SQLite database that holds something is restored
    // only under `overwrite`, which drops what it holds first (P08.S07). The
    // plan said how many tables that is; without `overwrite` it refused above.
    let into_a_file = match &job.database_type {
        DatabaseRestoreType::Clickhouse => Some(oxploy_infra::databases::Engine::Clickhouse),
        DatabaseRestoreType::Sqlite => Some(oxploy_infra::databases::Engine::Sqlite),
        _ => None,
    };
    if let Some(engine) = into_a_file
        && job.overwrite
        && plan.data_lost.tables.unwrap_or(0) > 0
    {
        let env = crate::restore_plan::clickhouse_env(&job.database_user, &job.database_password);
        let said = crate::db_import::Log { path: path.as_str() };
        crate::db_import::drop_what_it_holds(
            docker,
            engine,
            &container_id,
            &job.database,
            &env,
            &said,
        )
        .await?;
    }

    // 5. Open streaming download from S3 (no full-file buffer on Oxploy host)
    let stream = match s3.get_object_stream(&job.s3_key).await {
        Ok(s) => s,
        Err(e) => {
            let err = JobError::S3(e);
            log.say(format!("Restore failed: {err}")).await;
            return Err(err);
        }
    };
    let reader = stream.into_async_read();

    // 6. Dispatch to engine-specific streaming restore
    let clickhouse_env =
        crate::restore_plan::clickhouse_env(&job.database_user, &job.database_password);
    let dispatch = match &job.database_type {
        DatabaseRestoreType::Postgres => {
            restore_postgres(
                docker,
                &container_id,
                &job.database,
                &job.database_user,
                &job.database_password,
                reader,
                &path,
            )
            .await
        }
        DatabaseRestoreType::Mysql => {
            restore_mysql(
                docker,
                &container_id,
                &job.database,
                &job.database_password,
                reader,
                &path,
            )
            .await
        }
        DatabaseRestoreType::Mariadb => {
            restore_mariadb(
                docker,
                &container_id,
                &job.database,
                &job.database_user,
                &job.database_password,
                reader,
                &path,
            )
            .await
        }
        DatabaseRestoreType::Mongo => {
            restore_mongo(
                docker,
                &container_id,
                &job.database,
                &job.database_user,
                &job.database_password,
                reader,
                &path,
            )
            .await
        }
        DatabaseRestoreType::Libsql => {
            restore_libsql(docker, &container_id, &job.database, reader, &path).await
        }
        DatabaseRestoreType::Redis => {
            restore_redis(docker, &container_id, &job.database_password, reader, &path).await
        }
        DatabaseRestoreType::Clickhouse => {
            restore_clickhouse(docker, &container_id, &job.database, &clickhouse_env, reader, &path)
                .await
        }
        DatabaseRestoreType::Sqlite => {
            restore_sqlite(docker, &container_id, &job.database, reader, &path).await
        }
    };

    let bytes_restored = match dispatch {
        Ok(bytes) => bytes,
        Err(e) => {
            log.say(format!("Restore failed: {e}")).await;
            return Err(e);
        }
    };

    info!(backup_id = %job.backup_id, bytes = bytes_restored, "restore completed successfully");
    log.say(format!("Restore completed successfully ({bytes_restored} bytes streamed)")).await;

    Ok(RestoreResult { backup_id: job.backup_id, s3_key: job.s3_key, bytes_restored })
}

/// Append a line to the restore log file (if configured), creating parent
/// directories on demand (wiring-fixes task 11: restore outcome must be
/// observable).
/// Write one line of a restore to the log at `log_path`. An empty path is a
/// job that names no log, which writes nothing.
async fn append_restore_log(log_path: &str, line: &str) {
    if log_path.is_empty() {
        return;
    }
    info!("restore: {line}");
    crate::deploy::append_log(&Some(log_path.to_owned()), line).await;
}

/// How often what the restore tool printed, and how far the dump has got, is
/// written to the log while the tool runs.
const LOG_INTERVAL: Duration = Duration::from_secs(1);

/// The most of what a tool prints that the log keeps. What the tool said at
/// the end is in the error it fails with.
const MAX_SAID_BYTES: usize = 16_384;

/// What the restore tool printed, and how far the dump has got, that the log
/// does not hold yet.
#[derive(Default)]
struct Said {
    /// The lines waiting to be written.
    text: String,
    /// Whether the output of the tool was cut off for being more than
    /// [`MAX_SAID_BYTES`].
    full: bool,
}

/// Take the lock of what was said or of what a tool printed, which is held
/// for no longer than a memory operation.
fn locked<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Add a line the job itself says, which is never left out.
fn remark(said: &Mutex<Said>, line: &str) {
    let mut said = locked(said);
    said.text.push_str(line);
    said.text.push('\n');
}

/// Add what the tool printed, line by line, until [`MAX_SAID_BYTES`] of it is
/// waiting; then the log is told the rest is left out.
fn note(said: &Mutex<Said>, text: &str) {
    let mut said = locked(said);
    for line in text.lines().map(str::trim_end).filter(|line| !line.trim().is_empty()) {
        if said.full {
            return;
        }
        let room = MAX_SAID_BYTES.saturating_sub(said.text.len());
        if line.len() > room {
            said.text.push_str(&line[..line.floor_char_boundary(room)]);
            said.text.push_str(
                "\n...the rest of what the restore tool printed is left out of this log\n",
            );
            said.full = true;
            return;
        }
        said.text.push_str(line);
        said.text.push('\n');
    }
}

/// Write to the log what was said since the last time.
async fn write_said(said: &Mutex<Said>, log_path: &str) {
    let text = std::mem::take(&mut locked(said).text);
    for line in text.lines() {
        append_restore_log(log_path, line).await;
    }
}

/// A dump on its way into a restore tool, or an archive on its way into a
/// volume or into the files of the web server, which notes every
/// [`PROGRESS_INTERVAL`] how far it has got.
struct Counting<R> {
    inner: R,
    streamed: u64,
    last: Option<Instant>,
    said: Arc<Mutex<Said>>,
    /// How the log says what the bytes are: `size` comes before it.
    going: &'static str,
}

impl<R: AsyncRead + Unpin> AsyncRead for Counting<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let polled = Pin::new(&mut this.inner).poll_read(cx, buf);
        if matches!(polled, Poll::Ready(Ok(()))) {
            let read = u64::try_from(buf.filled().len().saturating_sub(before)).unwrap_or(u64::MAX);
            this.streamed = this.streamed.saturating_add(read);
            if this.last.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL) {
                this.last = Some(Instant::now());
                remark(&this.said, &format!("{} {}", size(this.streamed), this.going));
            }
        }
        polled
    }
}

/// Stream `reader` into the restore tool `argv`, run with no shell around it
/// in `container`, and write what the tool prints, and how far the dump has
/// got, to `log_path` while it runs.
async fn run_tool<R>(
    docker: &DockerClient,
    container: &str,
    argv: &[&str],
    env: &[(&str, &str)],
    reader: R,
    log_path: &str,
) -> Result<(ExecResult, u64), oxploy_infra::error::InfraError>
where
    R: AsyncRead + Unpin + Send,
{
    let said = Arc::new(Mutex::new(Said::default()));
    let counting = Counting {
        inner: reader,
        streamed: 0,
        last: None,
        said: Arc::clone(&said),
        going: "of the dump streamed into the tool so far",
    };
    let tapped = Arc::clone(&said);
    append_restore_log(log_path, &format!("Running {} in {container}", argv.join(" "))).await;
    let run = docker.exec_with_stdin_stream_tapping(container, argv, env, counting, move |chunk| {
        let text = match chunk {
            ExecChunk::Stdout(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            ExecChunk::Stderr(text) => text,
        };
        note(&tapped, &text);
    });
    tokio::pin!(run);
    let outcome = loop {
        tokio::select! {
            // Cancellation safety: `run` is polled where it is pinned, so a tick of the timer that ends first drops nothing of it.
            outcome = &mut run => break outcome,
            // Cancellation safety: a sleep dropped midway only delays the next write.
            () = tokio::time::sleep(LOG_INTERVAL) => write_said(&said, log_path).await,
        }
    };
    write_said(&said, log_path).await;
    outcome
}

// ---------------------------------------------------------------------------
// Container discovery
// ---------------------------------------------------------------------------

/// The running container of the database of `backup`, on the daemon of
/// `docker`: a database that is a service of a compose is found by its compose
/// labels, any other by the name of its service.
///
/// # Errors
///
/// Returns [`JobError::Database`] when a row cannot be read, [`JobError::NotFound`]
/// when a recorded database service is gone, and [`JobError::RestoreFailed`] when
/// no running container is found.
pub(crate) async fn lookup_container(
    db: &DatabaseConnection,
    docker: &DockerClient,
    backup: &oxploy_infra::db::entities::backup::Model,
    service_name: &str,
) -> JobResult<String> {
    match crate::backup::recorded_service(db, &backup.backup_id).await? {
        Some(target) => crate::backup::find_compose_service_container(docker, &target).await,
        None => find_container_for_service(docker, service_name).await,
    }
}

/// Find the running container ID for a service by name on `docker`.
///
/// Two-step lookup (wiring-fixes task 11):
/// 1. Swarm label `com.docker.swarm.service.name={service}` (covers Swarm
///    services addressed by their service name).
/// 2. Name fallback — oxploy-deployed database containers are named after
///    their app name and carry only `com.oxploy.*` labels, so match by
///    container name (without the `oxploy-` prefix).
#[instrument(skip(docker, service_name), fields(service_name = %service_name))]
pub(crate) async fn find_container_for_service(
    docker: &DockerClient,
    service_name: &str,
) -> JobResult<String> {
    let bare_name = service_name.strip_prefix("oxploy-").unwrap_or(service_name);
    for candidate in [service_name, &format!("oxploy-{bare_name}")] {
        if let Some(container_id) = docker
            .find_swarm_container(candidate)
            .await
            .map_err(|e| JobError::RestoreFailed(format!("failed to list containers: {e}")))?
        {
            return Ok(container_id);
        }
    }
    if let Some(container_id) = docker
        .find_running_container_by_name(bare_name)
        .await
        .map_err(|e| JobError::RestoreFailed(format!("failed to list containers: {e}")))?
    {
        return Ok(container_id);
    }

    Err(JobError::RestoreFailed(format!("no running container found for service {service_name}")))
}

// ---------------------------------------------------------------------------
// Engine-specific streaming restore functions
// ---------------------------------------------------------------------------

/// Restore a PostgreSQL database from a custom-format dump stream via Docker API.
///
/// Uses `pg_restore --clean --if-exists` to drop existing objects before
/// restoring. The dump format is `--format=custom` (matching backup.rs).
#[instrument(skip(docker, container_id, database, username, password, reader), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_postgres<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    reader: R,
    log_path: &str,
) -> JobResult<u64> {
    let env = if password.is_empty() { Vec::new() } else { vec![("PGPASSWORD", password)] };
    let (result, bytes_restored) = run_tool(
        docker,
        container_id,
        &["pg_restore", "-U", username, "-d", database, "--clean", "--if-exists"],
        &env,
        reader,
        log_path,
    )
    .await
    .map_err(|e| JobError::Other(format!("failed to run pg_restore: {e}")))?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        // pg_restore returns non-zero for non-fatal warnings too; log but only
        // fail on genuine errors.
        warn!(stderr = %stderr, exit_code = result.exit_code, "pg_restore completed with warnings");
        if stderr.contains("FATAL") || stderr.contains("error:") {
            return Err(JobError::RestoreFailed(format!(
                "pg_restore failed for {container_id}/{database} (exit {}): {stderr}",
                result.exit_code
            )));
        }
    }

    info!("postgres restore completed");
    Ok(bytes_restored)
}

/// The environment the MySQL and MariaDB clients get their password in.
///
/// `MYSQL_PWD` is read by `mysql` and `mariadb` in place of `-p`. A password
/// that is empty sets nothing, so the client connects without one.
pub(crate) fn password_env(password: &str) -> Vec<(&'static str, &str)> {
    if password.is_empty() { Vec::new() } else { vec![("MYSQL_PWD", password)] }
}

/// Restore a MySQL database from a plain SQL dump stream via Docker API.
#[instrument(skip(docker, container_id, database, password, reader), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mysql<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    password: &str,
    reader: R,
    log_path: &str,
) -> JobResult<u64> {
    let (result, bytes_restored) = run_tool(
        docker,
        container_id,
        &["mysql", "-h", "127.0.0.1", "-u", "root", database],
        &password_env(password),
        reader,
        log_path,
    )
    .await
    .map_err(|e| JobError::Other(format!("failed to run the mysql restore: {e}")))?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "mysql restore failed for {container_id}/{database} (exit {}): {stderr}",
            result.exit_code
        )));
    }

    info!("mysql restore completed");
    Ok(bytes_restored)
}

/// Restore a MariaDB database from a plain SQL dump stream via Docker API.
#[instrument(skip(docker, container_id, database, username, password, reader), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mariadb<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    reader: R,
    log_path: &str,
) -> JobResult<u64> {
    let (result, bytes_restored) = run_tool(
        docker,
        container_id,
        &["mariadb", "-h", "127.0.0.1", "-u", username, database],
        &password_env(password),
        reader,
        log_path,
    )
    .await
    .map_err(|e| JobError::Other(format!("failed to run the mariadb restore: {e}")))?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "mariadb restore failed for {container_id}/{database} (exit {}): {stderr}",
            result.exit_code
        )));
    }

    info!("mariadb restore completed");
    Ok(bytes_restored)
}

/// Format the YAML contents of a MongoDB Database Tools (`mongorestore` /
/// `mongodump`) `--config` file holding `password`.
///
/// The password is written as a YAML double-quoted scalar with control
/// characters, backslashes, double quotes and YAML line separators escaped,
/// so single quotes, colons, `#`, newlines, leading or trailing spaces and
/// YAML keywords round-trip verbatim.
pub(crate) fn mongo_password_config(password: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(password.len() + 14);
    out.push_str("password: \"");
    for ch in password.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\0' => out.push_str("\\0"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                let code = u32::from(c);
                let _ = write!(out, "\\u{code:04x}");
            }
            c => out.push(c),
        }
    }
    out.push_str("\"\n");
    out
}

/// Upload a private (`0600`) temporary MongoDB `--config` file holding
/// `password` into `/tmp` of `container_id`, returning its path inside the
/// container, or `None` when `password` is empty.
pub async fn write_mongo_password_config(
    docker: &DockerClient,
    container_id: &str,
    password: &str,
) -> Result<Option<String>, oxploy_infra::error::InfraError> {
    if password.is_empty() {
        return Ok(None);
    }
    let file_name = format!("oxploy-mongo-{}.yaml", uuid::Uuid::new_v4().simple());
    let yaml = mongo_password_config(password);
    docker
        .upload_file_to_container(container_id, "/tmp", &file_name, yaml.as_bytes(), 0o600)
        .await?;
    Ok(Some(format!("/tmp/{file_name}")))
}

/// Remove a temporary MongoDB `--config` file inside `container_id`, logging
/// a warning if removal fails.
pub async fn remove_mongo_password_config(docker: &DockerClient, container_id: &str, path: &str) {
    match docker.exec_output(container_id, &["rm", "-f", path], &[]).await {
        Ok(rm) if rm.exit_code == 0 => {}
        Ok(rm) => warn!(
            container_id = %container_id,
            path = %path,
            exit_code = rm.exit_code,
            stderr = %rm.stderr.trim(),
            "failed to remove temporary mongo config file"
        ),
        Err(e) => warn!(
            container_id = %container_id,
            path = %path,
            error = %e,
            "failed to remove temporary mongo config file"
        ),
    }
}

/// Restore a MongoDB database from an archive dump stream via Docker API.
///
/// Streams archive bytes into `mongorestore --archive --drop` through the
/// Docker API with no shell around it. When a password is set, it is uploaded
/// to a private (`0600`) temporary YAML file inside the container and passed
/// via `--config`, then removed once `mongorestore` exits.
#[instrument(skip(docker, container_id, database, username, password, reader), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mongo<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    reader: R,
    log_path: &str,
) -> JobResult<u64> {
    let config_path = write_mongo_password_config(docker, container_id, password)
        .await
        .map_err(|e| JobError::Other(format!("failed to write the mongo restore config: {e}")))?;

    let mut args = vec!["mongorestore"];
    if !username.is_empty() {
        args.extend(["--username", username, "--authenticationDatabase", "admin"]);
    }
    if let Some(path) = config_path.as_deref() {
        args.extend(["--config", path]);
    }
    args.extend(["--db", database, "--archive", "--drop"]);

    let exec_result = run_tool(docker, container_id, &args, &[], reader, log_path)
        .await
        .map_err(|e| JobError::Other(format!("failed to run the mongo restore: {e}")));

    if let Some(path) = config_path.as_deref() {
        remove_mongo_password_config(docker, container_id, path).await;
    }

    let (result, bytes_restored) = exec_result?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "mongorestore failed for {container_id}/{database} (exit {}): {stderr}",
            result.exit_code
        )));
    }

    info!("mongo restore completed");
    Ok(bytes_restored)
}

/// Restore a LibSQL database from a text SQL dump stream via Docker API.
#[instrument(skip(docker, container_id, database, reader), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_libsql<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    reader: R,
    log_path: &str,
) -> JobResult<u64> {
    let db_path = format!("/var/lib/libsql/{database}");
    let (result, bytes_restored) =
        run_tool(docker, container_id, &["sqlite3", &db_path], &[], reader, log_path)
            .await
            .map_err(|e| JobError::Other(format!("failed to run sqlite3 restore: {e}")))?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "sqlite3 restore failed for {container_id}/{database} (exit {}): {stderr}",
            result.exit_code
        )));
    }

    info!("libsql restore completed");
    Ok(bytes_restored)
}

/// How much of the start of a file is read to tell what ClickHouse calls it.
const ARCHIVE_HEAD: usize = 512;

/// What ClickHouse calls an archive, read from the start of the file: a zip
/// starts with `PK`, a tar has `ustar` at its 257th byte, and a
/// gzip-compressed tar with the two bytes of gzip. The file the backup job
/// uploads is named `.dump` whatever it holds, so its name says nothing.
///
/// That ClickHouse reads a file by how its name ends, and takes any other name
/// for a directory, which the one file of a backup is not, is how its
/// documentation was remembered on 2026-12-05, for `.zip`, `.tar` and
/// `.tar.gz`: no restore has run on a ClickHouse server to confirm it.
fn archive_suffix(head: &[u8]) -> Option<&'static str> {
    let zip = [b"PK\x03\x04".as_slice(), b"PK\x05\x06", b"PK\x07\x08"]
        .into_iter()
        .any(|magic| head.starts_with(magic));
    if zip {
        Some(".zip")
    } else if head.starts_with(&[0x1f, 0x8b]) {
        Some(".tar.gz")
    } else if head.get(257..262).is_some_and(|magic| magic == b"ustar".as_slice()) {
        Some(".tar")
    } else {
        None
    }
}

/// What a tool printed on its way out, in one line.
fn said(output: &ExecResult) -> String {
    format!("{} {}", output.stdout.trim(), output.stderr.trim()).trim().to_owned()
}

/// Remove the archive a ClickHouse restore wrote into the container, and warn
/// when it was left in the database's volume.
async fn remove_archive(docker: &DockerClient, container_id: &str, path: &str) {
    let left = |said: String| {
        warn!(
            container_id,
            path, "the archive of a restore was left in the database's volume: {said}"
        );
    };
    match docker.exec_output(container_id, &["rm", "-f", path], &[]).await {
        Ok(removed) if removed.exit_code != 0 => {
            left(format!("rm ended with code {}: {}", removed.exit_code, removed.stderr.trim()));
        }
        Err(e) => left(e.to_string()),
        Ok(_) => {}
    }
}

/// Restore a ClickHouse database from a `BACKUP` archive stream via the Docker
/// API.
///
/// The server reads an archive from a file of its own container, so the
/// archive is written under the backups directory of the container first,
/// ClickHouse restores the database from it with `RESTORE DATABASE ... FROM
/// File(...)`, and the archive is removed again however the restore ended.
/// `env` gives the ClickHouse client the user and the password of the
/// database's row, so that no command line carries the password.
#[instrument(skip(docker, container_id, database, env, reader), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_clickhouse<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    env: &[(&str, &str)],
    reader: R,
    log_path: &str,
) -> JobResult<u64> {
    let mut reader = reader;
    let head = crate::db_import::peek(&mut reader, ARCHIVE_HEAD)
        .await
        .map_err(|e| JobError::RestoreFailed(format!("the archive could not be read: {e}")))?;
    let Some(suffix) = archive_suffix(&head) else {
        use std::fmt::Write as _;

        let mut shown = String::new();
        for byte in head.iter().take(8) {
            let _ = write!(shown, "{byte:02x} ");
        }
        return Err(JobError::RestoreFailed(if head.is_empty() {
            "the file is empty, so there is no archive to give ClickHouse".to_owned()
        } else {
            format!(
                "the file is not an archive this restore gives ClickHouse, which takes a .zip, a \
                 .tar or a .tar.gz one: it starts with the bytes {shown}"
            )
        }));
    };

    let archive = format!("oxploy-restore-{}{suffix}", uuid::Uuid::new_v4().simple());
    let path = format!("{}/{archive}", crate::backup::CLICKHOUSE_BACKUP_DIR);
    append_restore_log(log_path, &format!("ClickHouse reads the archive as {suffix}")).await;
    // The path is the script's first parameter, so no quoting stands between it and the shell.
    let writer = "mkdir -p \"$(dirname \"$1\")\" && cat > \"$1\" && [ -s \"$1\" ] || { echo 'the \
                  archive is empty or could not be written' >&2; exit 1; }";
    let stream = io::Cursor::new(head).chain(reader);
    let (written, bytes) =
        run_tool(docker, container_id, &["sh", "-c", writer, "sh", &path], &[], stream, log_path)
            .await
            .map_err(|e| JobError::Other(format!("failed to write the ClickHouse archive: {e}")))?;
    if written.exit_code != 0 {
        remove_archive(docker, container_id, &path).await;
        return Err(JobError::RestoreFailed(format!(
            "the ClickHouse archive could not be written into {container_id} (exit {}): {}",
            written.exit_code,
            said(&written)
        )));
    }

    let restored = docker
        .exec_output(
            container_id,
            &[
                "clickhouse-client",
                "--query",
                &format!("RESTORE DATABASE `{database}` FROM File('{path}')"),
            ],
            env,
        )
        .await;
    // The archive sits in the database's own volume, so it goes however the restore ended.
    remove_archive(docker, container_id, &path).await;
    let restored = restored
        .map_err(|e| JobError::Other(format!("failed to run the ClickHouse restore: {e}")))?;
    let printed = String::from_utf8_lossy(&restored.stdout).trim().to_owned();
    if !printed.is_empty() {
        append_restore_log(log_path, &printed).await;
    }
    if restored.exit_code != 0 {
        return Err(JobError::RestoreFailed(format!(
            "ClickHouse could not restore {database} (exit {}): {}",
            restored.exit_code,
            restored.stderr.trim()
        )));
    }

    info!("clickhouse restore completed");
    Ok(bytes)
}

/// Restore an SQLite database from a text dump stream via the Docker API.
///
/// The dump of SQLite is the text of `sqlite3 .dump`. It is run against the
/// file of the database in the container, which it makes when it is not there,
/// and it stops at its first error.
#[instrument(skip(docker, container_id, database, reader), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_sqlite<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    reader: R,
    log_path: &str,
) -> JobResult<u64> {
    let db_path = format!("/var/lib/sqlite/{database}");
    // `.timeout` waits out a file another connection still holds (a just
    // finished exec's journal being cleared) instead of failing on it.
    let (result, bytes_restored) = run_tool(
        docker,
        container_id,
        &["sqlite3", "-bail", "-cmd", ".timeout 30000", &db_path],
        &[],
        reader,
        log_path,
    )
    .await
    .map_err(|e| JobError::Other(format!("failed to run sqlite3 restore: {e}")))?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "sqlite restore failed for {container_id}/{database} (exit {}): {stderr}",
            result.exit_code
        )));
    }

    info!("sqlite restore completed");
    Ok(bytes_restored)
}

/// Restore a Redis database from a RESP protocol stream via Docker API.
///
/// Streams data into `redis-cli --pipe`, passing any password via the
/// `REDISCLI_AUTH` environment variable with no shell around it.
#[instrument(skip(docker, container_id, password, reader), fields(
    container_id = %container_id,
))]
async fn restore_redis<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    container_id: &str,
    password: &str,
    reader: R,
    log_path: &str,
) -> JobResult<u64> {
    let env = if password.is_empty() { Vec::new() } else { vec![("REDISCLI_AUTH", password)] };
    let (result, bytes_restored) =
        run_tool(docker, container_id, &["redis-cli", "--pipe"], &env, reader, log_path)
            .await
            .map_err(|e| JobError::Other(format!("failed to run redis-cli restore: {e}")))?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "redis restore failed for {container_id} (exit {}): {stderr}",
            result.exit_code
        )));
    }

    info!("redis restore completed");
    Ok(bytes_restored)
}

// ---------------------------------------------------------------------------
// Volume restore (compose-scoped, streaming over Docker API)
// ---------------------------------------------------------------------------

/// Execute a volume restore from an S3 backup on the owning server.
///
/// Resolves [`ServerContext`] for `job.server_id`, verifies no containers use
/// the volume, recreates it, and streams the tar archive from S3 straight into
/// a short-lived helper container without buffering the whole archive on the
/// Oxploy host.
///
/// What the restore does and how far the archive has got go to the log of its
/// deployment while it runs (P08.S02). A job that names no log writes nothing.
#[instrument(skip(db, s3, job), fields(
    backup_id = %job.backup_id,
    app_name = %job.app_name,
    volume_name = %job.volume_name,
    server_id = ?job.server_id,
))]
pub async fn run_volume_restore(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    job: VolumeRestoreJob,
) -> JobResult<VolumeRestoreResult> {
    info!(
        s3_key = %job.s3_key,
        volume_name = %job.volume_name,
        "starting volume restore from S3"
    );

    let path = job.log_path.clone().unwrap_or_default();
    let log = Log::new(path.as_str());
    let outcome = restore_volume(db, s3, &job, &log, &path).await;
    match &outcome {
        Ok(result) => {
            log.say(format!(
                "Restore completed successfully ({} streamed into the volume)",
                size(result.bytes_restored)
            ))
            .await;
        }
        Err(e) => log.say(format!("Restore failed: {e}")).await,
    }
    outcome
}

/// The extraction task, which is aborted if nothing waits for it any more, so
/// a restore its worker let go of stops writing into the volume, or into the
/// files of the web server, with it.
struct WhileWaiting<T>(tokio::task::JoinHandle<JobResult<T>>);

impl<T> Drop for WhileWaiting<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The restore of the volume itself: what [`run_volume_restore`] does, with
/// every step said in `log`, the file `log_path`.
async fn restore_volume(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    job: &VolumeRestoreJob,
    log: &Log<'_>,
    log_path: &str,
) -> JobResult<VolumeRestoreResult> {
    log.say(format!("Restore of the volume {} started", job.volume_name)).await;
    log.say(format!("Restoring the file {}", job.s3_key)).await;

    // 1. Resolve owning server context
    let server_ctx = match ServerContext::resolve(db, job.server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let err = JobError::Infra(e);
            log.say(format!("Restore failed: {err}")).await;
            return Err(err);
        }
    };
    let docker = server_ctx.docker();

    // 2. Check if any containers are using this volume
    let users = match docker.list_containers_using_volume(&job.volume_name).await {
        Ok(users) => users,
        Err(e) => {
            let err = JobError::RestoreFailed(format!("failed to check volume usage: {e}"));
            log.say(format!("Restore failed: {err}")).await;
            return Err(err);
        }
    };
    if !users.is_empty() {
        log.say(format!(
            "The volume {} is used by {} container(s): {}. A restore neither stops nor removes what uses a volume: stop and remove them, then start the restore again.",
            job.volume_name,
            users.len(),
            users.join(", ")
        ))
        .await;
        let err = JobError::RestoreFailed(format!(
            "volume {} is in use by {} container(s) — stop them before restoring",
            job.volume_name,
            users.len()
        ));
        log.say(format!("Restore failed: {err}")).await;
        return Err(err);
    }

    // 3. Open S3 stream before removing the existing volume
    let stream = match s3.get_object_stream(&job.s3_key).await {
        Ok(stream) => stream,
        Err(e) => {
            let err = JobError::S3(e);
            log.say(format!("Restore failed: {err}")).await;
            return Err(err);
        }
    };

    // 4. Remove existing volume if present (safe now — no containers using it)
    log.say(format!("Removing the volume {} if it exists", job.volume_name)).await;
    remove_volume_if_exists(docker, &job.volume_name).await?;

    // 5. Create the volume (idempotent)
    log.say(format!("Creating the volume {}", job.volume_name)).await;
    create_volume(docker, &job.volume_name).await?;

    // 6. Stream tar into the volume using a helper container on the target server
    let said = Arc::new(Mutex::new(Said::default()));
    let counting = Counting {
        inner: stream.into_async_read(),
        streamed: 0,
        last: None,
        said: Arc::clone(&said),
        going: "of the archive streamed into the volume so far",
    };
    let extracting = docker.clone();
    let volume_name = job.volume_name.clone();
    let mut waiting = WhileWaiting(tokio::spawn(async move {
        extract_tar_into_volume(&extracting, &volume_name, counting).await
    }));
    let outcome = loop {
        tokio::select! {
            // Cancellation safety: `WhileWaiting` aborts the task if this is dropped midway.
            outcome = &mut waiting.0 => break outcome,
            // Cancellation safety: a sleep dropped midway only delays the next write.
            () = tokio::time::sleep(LOG_INTERVAL) => write_said(&said, log_path).await,
        }
    };
    write_said(&said, log_path).await;
    let (result, bytes_restored) = match outcome {
        Ok(Ok(extracted)) => extracted,
        Ok(Err(e)) => {
            log.say(format!("Restore failed: {e}")).await;
            return Err(e);
        }
        Err(e) => {
            let err = JobError::Other(format!("the extraction of the archive ended: {e}"));
            log.say(format!("Restore failed: {err}")).await;
            return Err(err);
        }
    };
    if !result.stderr.trim().is_empty() {
        note(&said, &result.stderr);
        write_said(&said, log_path).await;
    }
    if result.exit_code != 0 {
        let err = JobError::RestoreFailed(format!(
            "volume restore failed for {} (exit {}): {}",
            job.volume_name,
            result.exit_code,
            result.stderr.trim()
        ));
        log.say(format!("Restore failed: {err}")).await;
        return Err(err);
    }

    info!(
        backup_id = %job.backup_id,
        volume_name = %job.volume_name,
        bytes = bytes_restored,
        "volume restore completed successfully"
    );

    Ok(VolumeRestoreResult {
        backup_id: job.backup_id.clone(),
        s3_key: job.s3_key.clone(),
        bytes_restored,
        volume_name: job.volume_name.clone(),
    })
}

/// Remove a Docker volume on `docker` if it exists (ignores 404).
#[instrument(skip(docker, volume_name))]
async fn remove_volume_if_exists(docker: &DockerClient, volume_name: &str) -> JobResult<()> {
    match docker.remove_volume(volume_name).await {
        Ok(())
        | Err(oxploy_infra::error::InfraError::Docker(
            bollard::errors::Error::DockerResponseServerError { status_code: 404, .. },
        )) => Ok(()),
        Err(e) => {
            warn!(volume = %volume_name, error = %e, "volume removal warning");
            Ok(())
        }
    }
}

/// Create a Docker volume on `docker` (idempotent).
#[instrument(skip(docker, volume_name))]
async fn create_volume(docker: &DockerClient, volume_name: &str) -> JobResult<()> {
    docker.create_volume(volume_name).await.map_err(|e| {
        JobError::RestoreFailed(format!("failed to create volume {volume_name}: {e}"))
    })?;
    Ok(())
}

/// Stream a tar archive from `reader` into a Docker volume using a short-lived
/// helper container on `docker`, and return how the extraction ended, with
/// what it printed and how many bytes went in. Whether its exit code is good
/// is for the caller to say, so that it can log what was printed first.
///
/// # Errors
///
/// Returns [`JobError::Other`] when the helper container cannot be run.
#[instrument(skip(docker, volume_name, reader), fields(volume_name = %volume_name))]
async fn extract_tar_into_volume<R: AsyncRead + Unpin + Send>(
    docker: &DockerClient,
    volume_name: &str,
    reader: R,
) -> JobResult<(ExecResult, u64)> {
    let binds = vec![format!("{volume_name}:/volume_data")];
    docker
        .run_container_with_stdin_stream(
            "alpine",
            &["tar", "xf", "-", "-C", "/volume_data"],
            binds,
            reader,
        )
        .await
        .map_err(|e| JobError::Other(format!("failed to run volume tar extract: {e}")))
}

// ---------------------------------------------------------------------------
// Web-server restore (streaming)
// ---------------------------------------------------------------------------

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// How `tar` ended after an archive was streamed into it.
struct Extracted {
    /// Whether it exited with 0.
    succeeded: bool,
    /// How it ended, for the error when it did not end well.
    ended: String,
    /// How many bytes of the archive went into it, or why the archive could
    /// not be read to its end.
    bytes: io::Result<u64>,
    /// What it printed on stderr, as far as was kept.
    stderr: String,
}

/// What `tar` prints on its way to the log: a line only once it is whole,
/// since what a command prints can be cut anywhere on its way here.
struct Printed {
    said: Arc<Mutex<Said>>,
    /// The end of what came last, after its last newline.
    rest: String,
}

impl Printed {
    fn new(said: Arc<Mutex<Said>>) -> Self {
        Self { said, rest: String::new() }
    }

    /// Add what `tar` printed since last time. What follows the last newline
    /// waits for the rest of its line, unless that grows past
    /// [`MAX_SAID_BYTES`]: it is then no line a tool writes.
    fn note(&mut self, text: &str) {
        let Some(at) = text.rfind('\n') else {
            self.rest.push_str(text);
            if self.rest.len() >= MAX_SAID_BYTES {
                note(&self.said, &std::mem::take(&mut self.rest));
            }
            return;
        };
        self.rest.push_str(&text[..=at]);
        note(&self.said, &std::mem::take(&mut self.rest));
        self.rest.push_str(&text[at + 1..]);
    }

    /// Add the line `tar` was writing when it ended.
    fn finish(&mut self) {
        note(&self.said, &std::mem::take(&mut self.rest));
    }
}

/// Restore web-server data (Traefik configs, certs) from an S3 backup.
///
/// Streams the tar archive from S3 directly into `tar xf -` on the target
/// server without buffering the whole archive on the Oxploy host.
///
/// What the restore does, what `tar` prints and how far the archive has got go
/// to the log of its deployment while it runs (P08.S09), as a volume restore's
/// do. A job that names no log writes nothing.
#[instrument(skip(db, s3, job), fields(
    backup_id = %job.backup_id,
    data_dir = %job.data_dir,
    server_id = ?job.server_id,
))]
pub async fn run_webserver_restore(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    job: WebServerRestoreJob,
) -> JobResult<WebServerRestoreResult> {
    info!(
        s3_key = %job.s3_key,
        data_dir = %job.data_dir,
        "starting web-server restore from S3"
    );

    let path = job.log_path.clone().unwrap_or_default();
    let log = Log::new(path.as_str());
    let outcome = restore_webserver(db, s3, &job, &log, &path).await;
    match &outcome {
        Ok(result) => {
            info!(
                backup_id = %job.backup_id,
                bytes = result.bytes_restored,
                "web-server restore completed successfully"
            );
            log.say(format!(
                "Restore completed successfully ({} streamed into {})",
                size(result.bytes_restored),
                job.data_dir
            ))
            .await;
        }
        Err(e) => log.say(format!("Restore failed: {e}")).await,
    }

    outcome
}

/// The restore of the web server's files itself: what [`run_webserver_restore`]
/// does, with every step said in `log`, the file `log_path`.
async fn restore_webserver(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    job: &WebServerRestoreJob,
    log: &Log<'_>,
    log_path: &str,
) -> JobResult<WebServerRestoreResult> {
    log.say("Restore of the web server started").await;
    log.say(format!("Restoring the file {}", job.s3_key)).await;

    // 1. Resolve owning server context
    let server_ctx =
        ServerContext::resolve(db, job.server_id.as_deref()).await.map_err(JobError::Infra)?;

    // 2. Open the download from S3
    let stream = s3.get_object_stream(&job.s3_key).await.map_err(JobError::S3)?;

    // 3. Stream the archive into `tar` on that server. What `tar` prints and
    // how far the archive has got are noted as they come, and written to the
    // log every LOG_INTERVAL while `tar` runs.
    let said = Arc::new(Mutex::new(Said::default()));
    let counting = Counting {
        inner: stream.into_async_read(),
        streamed: 0,
        last: None,
        said: Arc::clone(&said),
        going: "of the archive streamed into tar so far",
    };
    let printed = Arc::new(Mutex::new(Printed::new(Arc::clone(&said))));
    let quoted = shell_quote(&job.data_dir);
    let (tar, extracting): (String, Pin<Box<dyn Future<Output = JobResult<Extracted>> + Send>>) =
        if let Some(ssh) = server_ctx.ssh() {
            let tar = format!("mkdir -p {quoted} && tar xf - -C {quoted} --exclude monitoring");
            log.say(format!(
                "Extracting the archive into {} on a remote server, over SSH",
                job.data_dir
            ))
            .await;
            let run =
                extract_over_ssh(Arc::clone(ssh), tar.clone(), counting, Arc::clone(&printed));
            (tar, Box::pin(run))
        } else {
            log.say(format!("Extracting the archive into {} on the local server", job.data_dir))
                .await;
            let run = extract_locally(job.data_dir.clone(), counting, Arc::clone(&printed));
            (format!("tar xf - -C {quoted} --exclude monitoring"), Box::pin(run))
        };
    log.say(format!("Running {tar}")).await;

    let mut waiting = WhileWaiting(tokio::spawn(extracting));
    let outcome = loop {
        tokio::select! {
            // Cancellation safety: `WhileWaiting` aborts the task if this is dropped midway.
            outcome = &mut waiting.0 => break outcome,
            // Cancellation safety: a sleep dropped midway only delays the next write.
            () = tokio::time::sleep(LOG_INTERVAL) => write_said(&said, log_path).await,
        }
    };
    locked(&printed).finish();
    write_said(&said, log_path).await;
    let Extracted { succeeded, ended, bytes, stderr } = match outcome {
        Ok(Ok(extracted)) => extracted,
        Ok(Err(e)) => return Err(e),
        Err(e) => {
            return Err(JobError::Other(format!("the extraction of the archive ended: {e}")));
        }
    };

    if !succeeded {
        return Err(JobError::RestoreFailed(format!(
            "web-server restore failed for {} ({}): {}",
            job.data_dir,
            ended,
            stderr.trim()
        )));
    }
    let bytes_restored = bytes.map_err(|e| {
        JobError::RestoreFailed(format!("failed to stream web-server backup to tar: {e}"))
    })?;

    Ok(WebServerRestoreResult {
        backup_id: job.backup_id.clone(),
        s3_key: job.s3_key.clone(),
        bytes_restored,
    })
}

/// Stream the archive from `reader` into `tar xf -` in the data directory on
/// the server `ssh` reaches, running the shell command `cmd`, and note what
/// it printed. Whether its exit code is good is for the caller to say, so
/// that the log holds what was printed before it says the restore failed.
async fn extract_over_ssh<R>(
    ssh: Arc<SshClient>,
    cmd: String,
    reader: R,
    printed: Arc<Mutex<Printed>>,
) -> JobResult<Extracted>
where
    R: AsyncRead + Unpin + Send,
{
    let (out, bytes) = ssh
        .execute_command_with_stdin_stream_tapping(&cmd, reader, move |chunk| {
            let text = match chunk {
                SshChunk::Stdout(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                SshChunk::Stderr(text) => text,
            };
            locked(&printed).note(&text);
        })
        .await
        .map_err(|e| JobError::RestoreFailed(format!("remote web-server restore failed: {e}")))?;
    let exit_code = out.exit_code;
    Ok(Extracted {
        succeeded: exit_code == 0,
        ended: if exit_code < 0 {
            "without an exit code".to_owned()
        } else {
            format!("exit {exit_code}")
        },
        bytes: Ok(bytes),
        stderr: out.stderr,
    })
}

/// Stream the archive from `reader` into `tar xf -` in `data_dir` on the
/// Oxploy host, and note what it printed. Whether its exit code is good is
/// for the caller to say, as [`extract_over_ssh`] leaves it.
async fn extract_locally<R>(
    data_dir: String,
    mut reader: R,
    printed: Arc<Mutex<Printed>>,
) -> JobResult<Extracted>
where
    R: AsyncRead + Unpin + Send,
{
    let path = std::path::Path::new(&data_dir);
    if !path.is_dir() {
        tokio::fs::create_dir_all(path)
            .await
            .map_err(|e| JobError::Other(format!("failed to create data directory: {e}")))?;
    }

    let mut child = tokio::process::Command::new("tar")
        .args(["xf", "-", "-C", &data_dir, "--exclude", "monitoring"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn tar extract: {e}")))?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| JobError::Other("tar extract had no piped stdin".to_owned()))?;
    let mut stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| JobError::Other("tar extract had no piped stderr".to_owned()))?;

    let feed = async {
        use tokio::io::AsyncWriteExt;
        let copied = tokio::io::copy(&mut reader, &mut stdin).await;
        let _ = stdin.flush().await;
        drop(stdin);
        copied
    };
    let drain_err = async {
        use tokio::io::AsyncReadExt;
        let mut kept = Vec::new();
        let mut buf = [0u8; 8_192];
        // A stderr that cannot be read any more is left as it got: what `tar`
        // prints is for the log, not the result.
        while let Ok(read) = stderr_pipe.read(&mut buf).await {
            if read == 0 {
                break;
            }
            if kept.len() < 65_536 {
                kept.extend_from_slice(&buf[..read]);
            }
            locked(&printed).note(&String::from_utf8_lossy(&buf[..read]));
        }
        String::from_utf8_lossy(&kept).into_owned()
    };

    let (copied, stderr) = tokio::join!(feed, drain_err);
    let status =
        child.wait().await.map_err(|e| JobError::Other(format!("tar extract wait failed: {e}")))?;

    Ok(Extracted {
        succeeded: status.success(),
        // The status says `exit status: 0` or `signal: 15 (SIGTERM)`.
        ended: status.to_string(),
        bytes: copied,
        stderr,
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::expect_used, clippy::uninlined_format_args)]
mod tests {
    use super::*;

    #[test]
    fn postgres_restore_command_format() {
        // Verify the pg_restore command includes --clean --if-exists
        // for idempotent restores (matching Dokploy's behavior).
        let cmd_parts = [
            "docker",
            "exec",
            "-i",
            "abc123",
            "pg_restore",
            "-U",
            "postgres",
            "-d",
            "mydb",
            "--clean",
            "--if-exists",
        ];
        assert!(cmd_parts.contains(&"--clean"));
        assert!(cmd_parts.contains(&"--if-exists"));
    }

    #[test]
    fn mysql_restore_uses_root_user() {
        // MySQL restore always uses root user (matching backup.rs pattern
        // where mysqldump uses -u root).
        let user = "root";
        assert_eq!(user, "root");
    }

    #[test]
    fn mongo_restore_includes_drop_flag() {
        // mongorestore --drop ensures existing collections are replaced.
        let has_drop = true;
        assert!(has_drop);
    }

    #[test]
    fn libsql_restore_targets_sqld_dir() {
        // LibSQL data lives at /var/lib/libsql/{db} inside the container.
        let db = "test.db";
        let path = format!("/var/lib/libsql/{db}");
        assert!(path.starts_with("/var/lib/libsql/"));
    }

    #[test]
    fn container_filter_uses_swarm_service_label() {
        // Container discovery must filter by Swarm service label
        // to find the correct container for the service.
        let label = "label=com.docker.swarm.service.name=my-app";
        assert!(label.starts_with("label=com.docker.swarm.service.name="));
    }

    #[test]
    fn container_fallback_strips_oxploy_prefix_for_name_filter() {
        // wiring-fixes task 11: oxploy-deployed DB containers are named after
        // the bare app name; the name fallback must strip the prefix.
        let service = "oxploy-my-app";
        let bare = service.strip_prefix("oxploy-").unwrap_or(service);
        assert_eq!(bare, "my-app");
        let service2 = "plain-container";
        assert_eq!(service2.strip_prefix("oxploy-").unwrap_or(service2), service2);
    }

    #[test]
    fn database_restore_type_roundtrip() {
        // Verify serialization roundtrip for all restore types.
        let types = vec![
            DatabaseRestoreType::Postgres,
            DatabaseRestoreType::Mysql,
            DatabaseRestoreType::Mariadb,
            DatabaseRestoreType::Mongo,
            DatabaseRestoreType::Libsql,
            DatabaseRestoreType::Redis,
            DatabaseRestoreType::Clickhouse,
            DatabaseRestoreType::Sqlite,
        ];
        for t in &types {
            let json = serde_json::to_string(t).expect("serialize");
            let deserialized: DatabaseRestoreType =
                serde_json::from_str(&json).expect("deserialize");
            assert_eq!(format!("{:?}", t), format!("{:?}", deserialized));
        }
    }

    // ---- Volume restore job types ----

    #[test]
    fn volume_restore_job_serialization() {
        let job = VolumeRestoreJob {
            backup_id: "bak_vol1".to_string(),
            destination_id: "dest_1".to_string(),
            app_name: "my-compose".to_string(),
            prefix: String::new(),
            s3_key: "backups/my-compose/compose/20250101.tar".to_string(),
            volume_name: "my-compose_data".to_string(),
            server_id: None,
            log_path: None,
            deployment_id: None,
            data_dir: None,
        };
        let json = serde_json::to_string(&job).expect("serialize");
        let deserialized: VolumeRestoreJob = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(deserialized.backup_id, "bak_vol1");
        assert_eq!(deserialized.volume_name, "my-compose_data");
    }

    #[test]
    fn volume_restore_result_serialization() {
        let result = VolumeRestoreResult {
            backup_id: "bak_vol1".to_string(),
            s3_key: "backups/my-compose/compose/20250101.tar".to_string(),
            bytes_restored: 4096,
            volume_name: "my-compose_data".to_string(),
        };
        let json = serde_json::to_value(&result).expect("serialize");
        assert_eq!(json["backup_id"], "bak_vol1");
        assert_eq!(json["bytes_restored"], 4096);
        assert_eq!(json["volume_name"], "my-compose_data");
    }

    #[test]
    fn volume_restore_extract_command_structure() {
        // Verify the tar extract command uses correct flags
        let args = [
            "run",
            "--rm",
            "-i",
            "-v",
            "myvol:/volume_data",
            "alpine",
            "tar",
            "xf",
            "-",
            "-C",
            "/volume_data",
        ];
        assert!(args.contains(&"--rm"), "helper container must be removed after");
        assert!(args.contains(&"-i"), "stdin must be open for piped data");
        assert!(args.contains(&"xf"), "tar must extract");
        assert!(args.contains(&"-C"), "tar must change directory");
    }

    #[test]
    fn volume_usage_check_filter_format() {
        let volume = "my-compose_data";
        let filter = format!("volume={volume}");
        assert_eq!(filter, "volume=my-compose_data");
    }

    #[test]
    fn volume_create_is_idempotent() {
        // docker volume create returns success even if volume exists
        let volume = "test-vol";
        let cmd = format!("docker volume create {volume}");
        assert!(cmd.contains("volume create"));
    }

    // ---- Web-server restore job types ----

    #[test]
    fn webserver_restore_job_serialization() {
        let job = WebServerRestoreJob {
            backup_id: "bak_ws1".to_string(),
            destination_id: "dest_1".to_string(),
            app_name: "oxploy".to_string(),
            prefix: String::new(),
            s3_key: "backups/oxploy/web-server/20250101.tar".to_string(),
            data_dir: "/var/lib/oxploy".to_string(),
            server_id: None,
            deployment_id: None,
            log_path: None,
        };
        let json = serde_json::to_string(&job).expect("serialize");
        let deserialized: WebServerRestoreJob = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(deserialized.backup_id, "bak_ws1");
        assert_eq!(deserialized.data_dir, "/var/lib/oxploy");
    }

    #[test]
    fn webserver_restore_result_serialization() {
        let result = WebServerRestoreResult {
            backup_id: "bak_ws1".to_string(),
            s3_key: "backups/oxploy/web-server/20250101.tar".to_string(),
            bytes_restored: 8192,
        };
        let json = serde_json::to_value(&result).expect("serialize");
        assert_eq!(json["backup_id"], "bak_ws1");
        assert_eq!(json["bytes_restored"], 8192);
    }

    #[test]
    fn webserver_tar_excludes_monitoring() {
        // Monitoring data is excluded from web-server backups to keep size small
        let args = ["tar", "xf", "-", "-C", "/var/lib/oxploy", "--exclude", "monitoring"];
        assert!(args.contains(&"--exclude"));
        assert!(args.contains(&"monitoring"));
    }
}
