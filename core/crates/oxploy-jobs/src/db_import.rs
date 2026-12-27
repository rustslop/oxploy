//! Importing a dump into a managed database (P07.S05).
//!
//! A route of the API stages an upload under the data directory, or names an object of an S3
//! destination, and puts a `database_import` job on the queue; the worker runs
//! [`run_database_import`]. The job reads the credentials from the engine row when it runs,
//! checks that the database is empty unless the request said `overwrite`, and streams the dump
//! through the Docker API of the database's server into the engine's import tool. What the job
//! does and what the tool prints go to the log of its deployment while it runs.
//!
//! An engine takes back what its dump tool makes ([`Engine::dump`]): a `pg_dump` archive or a
//! plain SQL file, a `mysqldump` file, a `mongodump` archive, a `sqlite3 .dump` file, or a
//! ClickHouse `BACKUP` archive.
//!
//! The dump of an upload is a file, up to 10 GiB, and it goes once nothing reads it. The job
//! removes it when it has run, however the import went. A job that ends without running to its
//! end removes nothing: [`discard_staged`] removes the dump of one that is cancelled from the
//! queue or whose database is deleted under it, and
//! [`recovery::remove_staged_imports`](crate::recovery::remove_staged_imports) removes what ends
//! any other way (DBS-037). The same sweep removes the dump of a request that died before it
//! queued its job, once an hour has gone without a write to it (DBS-040).

use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::Duration;

use oxploy_infra::databases::{DatabaseRecord, Engine, IMPORT_MAX_BYTES, find_database};
use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
use oxploy_infra::db::entities::job;
use oxploy_infra::docker::{DockerClient, ExecChunk, ExecOutput, ExecResult};
use oxploy_infra::s3::S3Service;
use oxploy_infra::server::ServerContext;
use sea_orm::sea_query::Expr;
use sea_orm::sea_query::extension::postgres::PgExpr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder};
use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};
use tracing::{info, instrument, warn};

use crate::cancel::CancelScope;
use crate::job::{DatabaseImportJob, DatabaseImportResult, ImportSource};
use crate::queue::{self, QueueError};
use crate::{JobError, JobResult, secrets};

/// The most the tools print that the log keeps.
const MAX_OUTPUT_BYTES: usize = 65_536;

/// How often what the tools printed is written to the log while they run.
const LOG_INTERVAL: Duration = Duration::from_secs(1);

/// After this many bytes of the dump the log says how far it has got.
const PROGRESS_BYTES: u64 = 256 * 1024 * 1024;

/// A mebibyte, as the log counts the dump.
const MIB: u64 = 1024 * 1024;

/// How much of what a tool said an error repeats.
const SAID_CHARS: usize = 600;

/// The directory of a ClickHouse container that `RESTORE ... FROM File` reads an archive from.
const CLICKHOUSE_BACKUP_DIR: &str = "/var/lib/clickhouse/backups";

const SESSION_END_RETRY: Duration = Duration::from_secs(1);

/// What a user made in a PostgreSQL database: everything outside the schemas of the server.
const POSTGRES_OBJECTS: &str = "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = \
     c.relnamespace WHERE n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT \
     LIKE 'pg_toast%'";

/// What a user made in a MySQL or MariaDB database.
const SQL_OBJECTS: &str = "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = \
                           DATABASE()";

/// What a user made in an SQLite file.
const SQLITE_OBJECTS: &str = "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'";

/// The user tables and views of an SQLite file, one `table name` or `view name` a line.
const SQLITE_LIST: &str = "SELECT type || ' ' || name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT \
     LIKE 'sqlite_%'";

/// Execute a database import that the queue handed to a worker.
///
/// The row's credentials are read here and nowhere earlier, the database is checked to be empty
/// unless the job says `overwrite`, and the dump is streamed into the import tool of its engine.
/// A staged upload is removed once the job has read it, however the import went.
///
/// `s3` is the client of the destination an S3 source names, and `None` for an upload.
///
/// A cancel ends the import while nothing is written yet. PostgreSQL also rolls back an import
/// that is under way; the other engines cannot, so theirs is finished.
///
/// # Errors
///
/// Returns [`JobError::Cancelled`] when the job was asked to stop and the database is as it was,
/// [`JobError::NotFound`] when the database row is gone, [`JobError::RestoreFailed`]
/// when the database holds something and the job does not say `overwrite`, when a tool ends
/// with a code other than 0, or when nothing reached the database.
#[instrument(skip_all, fields(
    deployment_id = %job.deployment_id,
    database_type = ?job.database_type,
    database_id = %job.database_id,
    server_id = ?job.server_id,
))]
pub async fn run_database_import(
    db: &DatabaseConnection,
    s3: Option<&S3Service>,
    job: DatabaseImportJob,
    cancel: &CancelScope,
) -> JobResult<DatabaseImportResult> {
    let log = Log { path: &job.log_path };
    let outcome = import(db, s3, &job, cancel, &log).await;
    if let ImportSource::Upload { path, .. } = &job.source {
        discard(path).await;
    }
    match outcome {
        Ok(bytes) => {
            if cancel.is_stopped() {
                log.say("The cancel came once the import was writing, so the import was finished")
                    .await;
            }
            log.say(&format!(
                "Import completed: {bytes} bytes of the dump went into the {} database",
                job.database_type.label()
            ))
            .await;
            Ok(DatabaseImportResult { database_id: job.database_id, bytes_imported: bytes })
        }
        Err(JobError::Cancelled) => {
            log.say("Import cancelled: the database holds what it held before").await;
            Err(JobError::Cancelled)
        }
        Err(e) => {
            log.say(&format!("Import failed: {e}")).await;
            Err(e)
        }
    }
}

/// Remove the staged dump at `path`, and say when it could not be removed. One that is gone
/// already is not an error.
async fn discard(path: &str) {
    if let Err(e) = tokio::fs::remove_file(path).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        warn!(path, error = %e, "the staged dump of an import was left behind");
    }
}

/// Remove the staged dump of the job `row`, when it is an import that read an upload.
///
/// For a job that ended without reading its dump, so that the file goes at once and does not
/// wait for [`recovery::remove_staged_imports`](crate::recovery::remove_staged_imports). A job
/// of another kind, one that read an S3 object, and one whose payload does not read back are
/// left alone.
pub async fn discard_staged(row: &job::Model) {
    if row.kind != JobKind::DatabaseImport {
        return;
    }
    let Ok(payload) = serde_json::from_value::<DatabaseImportJob>(row.payload.clone()) else {
        return;
    };
    if let ImportSource::Upload { path, .. } = payload.source {
        info!(job_id = %row.id, path = %path, "the staged dump of an import that will not read it was removed");
        discard(&path).await;
    }
}

/// End the imports of the database `database_id` that are still waiting, and remove the dumps
/// staged for them.
///
/// What the delete of a database does with the imports queued for it (DBS-037): nothing can be
/// imported into a row that is gone, so each is cancelled as a cancel from the task history
/// cancels it, and its staged dump goes at once. One that a worker claimed since is asked to
/// stop and left to that worker, which removes its dump when the job ends. Returns the jobs
/// that were cancelled.
///
/// # Errors
///
/// Returns [`QueueError::Database`] if a read or a move fails.
#[instrument(skip_all, fields(database_id))]
pub async fn cancel_waiting_for(
    db: &DatabaseConnection,
    database_id: &str,
) -> Result<Vec<job::Model>, QueueError> {
    let waiting = job::Entity::find()
        .filter(job::Column::Kind.eq(JobKind::DatabaseImport))
        .filter(job::Column::Status.eq(JobStatus::Queued))
        .filter(Expr::col(job::Column::Payload).cast_json_field("database_id").eq(database_id))
        .order_by_asc(job::Column::Id)
        .all(db)
        .await?;
    let queue::Cancelled { cancelled, stopping: _ } = queue::cancel_jobs(db, waiting).await?;
    for row in &cancelled {
        discard_staged(row).await;
    }
    Ok(cancelled)
}

/// The decrypted credentials of the row, as the import runs with them.
struct Credentials {
    user: String,
    password: String,
    root_password: String,
}

/// Import the dump of `job` into its database, and return how many bytes of it were streamed.
async fn import(
    db: &DatabaseConnection,
    s3: Option<&S3Service>,
    job: &DatabaseImportJob,
    cancel: &CancelScope,
    log: &Log<'_>,
) -> JobResult<u64> {
    let engine = job.database_type;
    if engine.dump().is_none() {
        return Err(JobError::RestoreFailed(format!(
            "{} has no dump tool, so there is no dump of it to import",
            engine.label()
        )));
    }
    let item = find_database(db, engine, &job.database_id).await?.ok_or_else(|| {
        JobError::NotFound { resource_type: engine.slug().to_owned(), id: job.database_id.clone() }
    })?;
    let decrypt = |stored: &str| {
        secrets::decrypt_stored(stored).map_err(|e| {
            JobError::RestoreFailed(format!("a password of the row could not be read: {e}"))
        })
    };
    let credentials = Credentials {
        user: item.database_user.clone().unwrap_or_else(|| "postgres".to_owned()),
        password: decrypt(&item.database_password)?,
        root_password: match item.database_root_password.as_deref() {
            Some(stored) => decrypt(stored)?,
            None => String::new(),
        },
    };
    // A per-database restore names the logical database the dump goes into (P07.S07).
    let database = match job.database.as_deref() {
        Some(name) if is_plain(name) => name.to_owned(),
        Some(name) => {
            return Err(JobError::RestoreFailed(format!(
                "{name:?} is not a database an import into {} can address: a letter or a digit, \
                 then letters, digits, '.', '_' or '-'",
                engine.label()
            )));
        }
        None => database_of(engine, &item)?,
    };
    let server_ctx =
        ServerContext::resolve(db, job.server_id.as_deref().or(item.server_id.as_deref())).await?;
    let docker = server_ctx.docker();
    let container = crate::restore::find_container_for_service(docker, &item.app_name).await?;

    let where_from = match &job.source {
        ImportSource::Upload { size_bytes, .. } => {
            format!("from an upload of {size_bytes} bytes")
        }
        ImportSource::S3 { s3_key, .. } => format!("from the S3 object {s3_key}"),
    };
    log.say(format!(
        "Importing into the {} database {database} of container {}, {where_from}",
        engine.label(),
        item.app_name
    ))
    .await;

    // Nothing is written while the database holds something the request did not say to replace.
    log.say(format!("Checking that {database} holds nothing")).await;
    let held = cancel
        .until_stopped(count_objects(docker, engine, &container, &database, &credentials))
        .await?;
    cancel.check()?;
    if held > 0 {
        if !job.overwrite {
            return Err(JobError::RestoreFailed(format!(
                "{database} holds {held} {} already: an import into it needs overwrite, which \
                 replaces what the dump names",
                if held == 1 { "thing" } else { "things" }
            )));
        }
        log.say(format!(
            "{database} holds {held} {} already, and the import was asked to overwrite",
            if held == 1 { "thing" } else { "things" }
        ))
        .await;
        drop_what_it_holds(docker, engine, &container, &database, &[], log).await?;
    }

    let reader: Box<dyn AsyncRead + Unpin + Send> = match &job.source {
        ImportSource::Upload { path, .. } => {
            Box::new(tokio::fs::File::open(path).await.map_err(|e| {
                JobError::RestoreFailed(format!("the staged dump {path} could not be opened: {e}"))
            })?)
        }
        ImportSource::S3 { destination_id: _, s3_key } => {
            let s3 = s3.ok_or_else(|| {
                JobError::Other(
                    "the import reads an S3 object, and the worker built no client for it"
                        .to_owned(),
                )
            })?;
            let stream = s3.get_object_stream(s3_key).await.map_err(|e| {
                JobError::RestoreFailed(format!("the S3 object {s3_key} could not be read: {e}"))
            })?;
            Box::new(stream.into_async_read())
        }
    };
    let bytes = import_dump(
        docker,
        &container,
        engine,
        &database,
        &credentials,
        reader,
        job.overwrite,
        cancel,
        log,
    )
    .await?;

    // A tool that ended well and changed nothing has imported no dump: that is said, not reported as done.
    let now_holds = count_objects(docker, engine, &container, &database, &credentials).await?;
    if now_holds == 0 {
        return Err(JobError::RestoreFailed(format!(
            "nothing was imported: {database} still holds nothing, so the dump held nothing this \
             {engine} import could read",
            engine = engine.label()
        )));
    }
    Ok(bytes)
}

/// The database of `item` that the import tool of `engine` addresses: the one its row names for
/// the engines that have a database of their own, and the service's own name for MongoDB, which
/// keeps none, and for LibSQL, whose file is named after the row.
fn database_of(engine: Engine, item: &DatabaseRecord) -> JobResult<String> {
    let database = if engine.has_database_name() {
        item.database_name.clone().unwrap_or_default()
    } else {
        item.name.clone()
    };
    // For these engines the name goes into a path or a pattern, so nothing that makes one may
    // be in it.
    let in_a_path =
        matches!(engine, Engine::Clickhouse | Engine::Libsql | Engine::Sqlite | Engine::Mongo);
    if database.is_empty() || (in_a_path && !is_plain(&database)) {
        return Err(JobError::RestoreFailed(format!(
            "{database:?} is not a database an import into {} can address{}",
            engine.label(),
            if in_a_path {
                ": a letter or a digit, then letters, digits, '.', '_' or '-'"
            } else {
                ""
            }
        )));
    }
    Ok(database)
}

/// Whether a name is plain: it starts with a letter or a digit, and holds letters, digits, a
/// dot, an underscore or a dash and nothing else.
pub(crate) fn is_plain(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// How many things a user made the database `database` holds, asked of the server in `container`.
async fn count_objects(
    docker: &DockerClient,
    engine: Engine,
    container: &str,
    database: &str,
    credentials: &Credentials,
) -> JobResult<u64> {
    let output = match engine {
        Engine::Postgres | Engine::Postgis | Engine::Timescaledb => {
            postgres_query(docker, container, database, credentials, POSTGRES_OBJECTS).await?
        }
        Engine::Mysql | Engine::Mariadb => {
            sql_query(docker, engine, container, database, credentials, SQL_OBJECTS).await?
        }
        Engine::Mongo => {
            let script =
                format!("db.getSiblingDB({}).getCollectionNames().length", js_string(database));
            // The shell of the container expands nothing: every value is quoted for it.
            let line = format!(
                "mongosh --quiet -u {} -p {} --authenticationDatabase admin --eval {}",
                crate::deploy::shell_quote(&credentials.user),
                crate::deploy::shell_quote(&credentials.password),
                crate::deploy::shell_quote(&script)
            );
            docker
                .exec_output(container, &["sh", "-c", &line], &[])
                .await
                .map_err(|e| JobError::RestoreFailed(format!("mongosh could not run: {e}")))?
        }
        Engine::Libsql | Engine::Sqlite => docker
            .exec_output(
                container,
                &["sqlite3", &sqlite_path(engine, database), SQLITE_OBJECTS],
                &[],
            )
            .await
            .map_err(|e| JobError::RestoreFailed(format!("sqlite3 could not run: {e}")))?,
        Engine::Clickhouse => docker
            .exec_output(
                container,
                &[
                    "clickhouse-client",
                    "--query",
                    &format!("SELECT count() FROM system.tables WHERE database = '{database}'"),
                ],
                &[],
            )
            .await
            .map_err(|e| {
                JobError::RestoreFailed(format!("clickhouse-client could not run: {e}"))
            })?,
        Engine::Redis
        | Engine::Keydb
        | Engine::Dragonfly
        | Engine::Valkey
        | Engine::Rustfs
        | Engine::Cassandra
        | Engine::Scylladb => {
            return Err(JobError::RestoreFailed(format!(
                "{} has no dump tool, so there is nothing to count",
                engine.label()
            )));
        }
    };
    parse_count(&output, engine)
}

/// The file of the database `database` in a container of the SQLite family.
fn sqlite_path(engine: Engine, database: &str) -> String {
    match engine {
        Engine::Libsql => format!("/var/lib/libsql/{database}"),
        _ => format!("/var/lib/sqlite/{database}"),
    }
}

/// Ask PostgreSQL, as the user of the row, for what `query` prints on one line.
async fn postgres_query(
    docker: &DockerClient,
    container: &str,
    database: &str,
    credentials: &Credentials,
    query: &str,
) -> JobResult<ExecOutput> {
    let env = postgres_env(&credentials.password);
    let output = docker
        .exec_output(
            container,
            &["psql", "-X", "-U", &credentials.user, "-d", database, "-Atc", query],
            &env,
        )
        .await
        .map_err(|e| JobError::RestoreFailed(format!("psql could not run: {e}")))?;
    Ok(output)
}

/// The environment `psql` and `pg_restore` read the password from.
fn postgres_env(password: &str) -> Vec<(&'static str, &str)> {
    if password.is_empty() { Vec::new() } else { vec![("PGPASSWORD", password)] }
}

/// Ask MySQL or MariaDB, as its superuser, for what `query` prints on one line.
async fn sql_query(
    docker: &DockerClient,
    engine: Engine,
    container: &str,
    database: &str,
    credentials: &Credentials,
    query: &str,
) -> JobResult<ExecOutput> {
    let client = if engine == Engine::Mysql { "mysql" } else { "mariadb" };
    let env = crate::restore::password_env(&credentials.root_password);
    // MySQL's client does not find the server's socket in the image's container (the server
    // is reached over TCP, as `change-password` already does for it): root over TCP.
    let mut argv: Vec<&str> = vec![client, "-u", "root"];
    if engine == Engine::Mysql {
        argv.extend(["-h", "127.0.0.1"]);
    }
    let database_arg = format!("--database={database}");
    argv.extend(["-N", "-B", "-e", query, &database_arg]);
    let output = docker
        .exec_output(container, &argv, &env)
        .await
        .map_err(|e| JobError::RestoreFailed(format!("{client} could not run: {e}")))?;
    Ok(output)
}

/// The number a query printed on one line.
fn parse_count(output: &ExecOutput, engine: Engine) -> JobResult<u64> {
    let said = String::from_utf8_lossy(&output.stdout);
    if output.exit_code != 0 {
        return Err(JobError::RestoreFailed(format!(
            "{} could not be asked what the database holds (exit code {}): {}",
            engine.label(),
            output.exit_code,
            output.stderr.trim()
        )));
    }
    said.trim().parse::<u64>().map_err(|_| {
        JobError::RestoreFailed(format!(
            "{} answered {} to the question what the database holds",
            engine.label(),
            said.trim()
        ))
    })
}

/// Remove what the database holds before an import that was asked to overwrite: what the tools
/// of these two engines take on standard input cannot replace anything in it.
///
/// PostgreSQL, MySQL, MariaDB and MongoDB are left to their tools, which drop what a dump names
/// before they make it again. `env` is the environment of the ClickHouse client, which reads its
/// user and password from it (P08.S07).
pub(crate) async fn drop_what_it_holds(
    docker: &DockerClient,
    engine: Engine,
    container: &str,
    database: &str,
    env: &[(&str, &str)],
    log: &Log<'_>,
) -> JobResult<()> {
    let statements = match engine {
        Engine::Libsql | Engine::Sqlite => {
            let listed = docker
                .exec_output(
                    container,
                    &["sqlite3", &sqlite_path(engine, database), SQLITE_LIST],
                    &[],
                )
                .await
                .map_err(|e| JobError::RestoreFailed(format!("sqlite3 could not run: {e}")))?;
            if listed.exit_code != 0 {
                return Err(JobError::RestoreFailed(format!(
                    "the tables of {database} could not be listed: {}",
                    String::from_utf8_lossy(&listed.stdout).trim()
                )));
            }
            String::from_utf8_lossy(&listed.stdout)
                .lines()
                .filter_map(|line| line.trim().split_once(' '))
                .map(|(kind, name)| {
                    format!("DROP {kind} IF EXISTS \"{}\"", name.replace('"', "\"\""))
                })
                .collect::<Vec<_>>()
        }
        Engine::Clickhouse => {
            let listed = docker
                .exec_output(
                    container,
                    &[
                        "clickhouse-client",
                        "--query",
                        &format!("SELECT name FROM system.tables WHERE database = '{database}'"),
                    ],
                    env,
                )
                .await
                .map_err(|e| {
                    JobError::RestoreFailed(format!("clickhouse-client could not run: {e}"))
                })?;
            if listed.exit_code != 0 {
                return Err(JobError::RestoreFailed(format!(
                    "the tables of {database} could not be listed: {}",
                    listed.stderr.trim()
                )));
            }
            String::from_utf8_lossy(&listed.stdout)
                .lines()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(|name| {
                    format!("DROP TABLE IF EXISTS `{database}`.`{}`", name.replace('`', "``"))
                })
                .collect()
        }
        _ => return Ok(()),
    };
    if statements.is_empty() {
        return Ok(());
    }
    log.say(format!(
        "Dropping the {} {} the database holds before the import, as overwrite asked",
        statements.len(),
        if statements.len() == 1 { "table" } else { "tables" }
    ))
    .await;
    for statement in &statements {
        let failed = |said: String| {
            JobError::RestoreFailed(format!("`{statement}` failed in the container: {said}"))
        };
        match engine {
            Engine::Libsql | Engine::Sqlite => {
                let dropped = docker
                    .exec_with_stdin(
                        container,
                        &[
                            "sqlite3",
                            "-bail",
                            "-cmd",
                            ".timeout 30000",
                            &sqlite_path(engine, database),
                        ],
                        &[],
                        format!("{statement};").as_bytes(),
                    )
                    .await
                    .map_err(|e| JobError::RestoreFailed(format!("sqlite3 could not run: {e}")))?;
                if dropped.exit_code != 0 {
                    return Err(failed(dropped.stderr.trim().to_owned()));
                }
            }
            _ => {
                let dropped = docker
                    .exec_output(container, &["clickhouse-client", "--query", statement], env)
                    .await
                    .map_err(|e| {
                        JobError::RestoreFailed(format!("clickhouse-client could not run: {e}"))
                    })?;
                if dropped.exit_code != 0 {
                    return Err(failed(dropped.stderr.trim().to_owned()));
                }
            }
        }
    }
    Ok(())
}

/// Stream `reader`, the dump, into the import tool of `engine`, and return how many bytes of it
/// the tool read.
#[allow(clippy::too_many_arguments)]
async fn import_dump(
    docker: &DockerClient,
    container: &str,
    engine: Engine,
    database: &str,
    credentials: &Credentials,
    reader: Box<dyn AsyncRead + Unpin + Send>,
    overwrite: bool,
    cancel: &CancelScope,
    log: &Log<'_>,
) -> JobResult<u64> {
    let mut reader = reader;
    let (argv, env): (Vec<String>, Vec<(&'static str, &str)>) = match engine {
        Engine::Postgres | Engine::Postgis | Engine::Timescaledb => {
            // A pg_dump archive starts with PGDMP; anything else is taken for the plain SQL
            // pg_dump writes, so that both of its formats are imported.
            let head = peek(&mut reader, 5)
                .await
                .map_err(|e| JobError::RestoreFailed(format!("the dump could not be read: {e}")))?;
            let archive = head == b"PGDMP";
            // What was looked at is the start of what the tool reads.
            reader = Box::new(std::io::Cursor::new(head).chain(reader));
            log.say(if archive {
                "The dump is a pg_dump archive, read by pg_restore".to_owned()
            } else {
                "The dump is taken for plain SQL, read by psql".to_owned()
            })
            .await;
            let mut argv = vec![
                if archive { "pg_restore" } else { "psql" }.to_owned(),
                "-U".to_owned(),
                credentials.user.clone(),
                "-d".to_owned(),
                database.to_owned(),
            ];
            if archive {
                // What the archive names is dropped first, and the roles it names are left out,
                // since the server it came from is not this one. It is all one transaction, so
                // a failure leaves the database as it was.
                argv.extend(
                    ["--clean", "--if-exists", "--no-owner", "--no-acl", "--single-transaction"]
                        .iter()
                        .map(|part| (*part).to_owned()),
                );
            } else {
                // Plain SQL replaces only what it drops itself: a dump made with --clean.
                argv.extend(
                    ["-X", "-v", "ON_ERROR_STOP=1", "--single-transaction"]
                        .iter()
                        .map(|part| (*part).to_owned()),
                );
            }
            let session = PostgresSession {
                docker,
                container,
                database,
                credentials,
                name: format!("oxploy-import-{}", uuid::Uuid::new_v4().simple()),
            };
            return import_postgres(&session, &argv, reader, cancel, log).await;
        }
        Engine::Mysql | Engine::Mariadb => {
            // A dump can hold what only the superuser may run, so the client runs as root, and
            // the dump's own DROP TABLE statements replace the tables it names.
            let client = if engine == Engine::Mysql { "mysql" } else { "mariadb" };
            let mut argv: Vec<String> = vec![client.to_owned(), "-u".to_owned(), "root".to_owned()];
            if engine == Engine::Mysql {
                argv.extend(["-h".to_owned(), "127.0.0.1".to_owned()]);
            }
            argv.push(format!("--database={database}"));
            (argv, crate::restore::password_env(&credentials.root_password))
        }
        Engine::Mongo => {
            // The archive is read into the database of this row, whatever database it was
            // dumped from, and each collection it holds is dropped first when it may overwrite.
            let config_path = crate::restore::write_mongo_password_config(
                docker,
                container,
                &credentials.password,
            )
            .await
            .map_err(|e| {
                JobError::RestoreFailed(format!(
                    "the mongo import config could not be written: {e}"
                ))
            })?;
            let mut argv = vec![
                "mongorestore".to_owned(),
                "--username".to_owned(),
                credentials.user.clone(),
                "--authenticationDatabase".to_owned(),
                "admin".to_owned(),
            ];
            if let Some(path) = config_path.as_deref() {
                argv.extend(["--config".to_owned(), path.to_owned()]);
            }
            argv.extend([
                "--archive".to_owned(),
                "--nsFrom".to_owned(),
                "*.*".to_owned(),
                "--nsTo".to_owned(),
                format!("{database}.*"),
            ]);
            if overwrite {
                argv.push("--drop".to_owned());
            }
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let outcome = run_tool(docker, container, &refs, &[], reader, log).await;
            if let Some(path) = config_path.as_deref() {
                crate::restore::remove_mongo_password_config(docker, container, path).await;
            }
            let (output, bytes) = outcome?;
            succeeded("mongorestore", &output)?;
            return Ok(bytes);
        }
        Engine::Libsql | Engine::Sqlite => {
            // The text of .dump is run against the file, stopping at its first error.
            (
                vec!["sqlite3".to_owned(), "-bail".to_owned(), sqlite_path(engine, database)],
                Vec::new(),
            )
        }
        Engine::Clickhouse => {
            return import_clickhouse(docker, container, database, reader, log).await;
        }
        Engine::Redis
        | Engine::Keydb
        | Engine::Dragonfly
        | Engine::Valkey
        | Engine::Rustfs
        | Engine::Cassandra
        | Engine::Scylladb => {
            return Err(JobError::RestoreFailed(format!(
                "{} has no dump tool, so there is no dump of it to import",
                engine.label()
            )));
        }
    };
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let (output, bytes) = run_tool(docker, container, &refs, &env, reader, log).await?;
    succeeded(argv.first().map_or("the import tool", String::as_str), &output)?;
    Ok(bytes)
}

struct PostgresSession<'a> {
    docker: &'a DockerClient,
    container: &'a str,
    database: &'a str,
    credentials: &'a Credentials,
    name: String,
}

impl PostgresSession<'_> {
    async fn end(&self) {
        let query = format!(
            "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity WHERE application_name \
             = '{}'",
            self.name
        );
        let ended =
            postgres_query(self.docker, self.container, self.database, self.credentials, &query)
                .await
                .and_then(|output| parse_count(&output, Engine::Postgres));
        if let Err(e) = ended {
            warn!(container = self.container, error = %e, "the session of a cancelled import could not be ended yet");
        }
    }
}

async fn import_postgres(
    session: &PostgresSession<'_>,
    argv: &[String],
    reader: Box<dyn AsyncRead + Unpin + Send>,
    cancel: &CancelScope,
    log: &Log<'_>,
) -> JobResult<u64> {
    let mut env = postgres_env(&session.credentials.password);
    env.push(("PGAPPNAME", &session.name));
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let tool = run_tool(session.docker, session.container, &refs, &env, reader, log);
    tokio::pin!(tool);
    let ended = tokio::select! {
        ended = &mut tool => ended,
        () = cancel.stopped() => {
            log.say("The import was cancelled: rolling it back").await;
            loop {
                session.end().await;
                tokio::select! {
                    ended = &mut tool => break ended,
                    () = tokio::time::sleep(SESSION_END_RETRY) => {}
                }
            }
        }
    };
    let imported = ended.and_then(|(output, bytes)| {
        succeeded(argv.first().map_or("the import tool", String::as_str), &output)?;
        Ok(bytes)
    });
    if imported.is_err() {
        cancel.check()?;
    }
    imported
}

/// Import a ClickHouse `BACKUP` archive: the dump is written under the backups directory of the
/// container, the server restores the database from it, and the archive is removed again.
async fn import_clickhouse(
    docker: &DockerClient,
    container: &str,
    database: &str,
    reader: Box<dyn AsyncRead + Unpin + Send>,
    log: &Log<'_>,
) -> JobResult<u64> {
    let archive = format!("oxploy-import-{}.backup", uuid::Uuid::new_v4().simple());
    let path = format!("{CLICKHOUSE_BACKUP_DIR}/{archive}");
    log.say(format!("Writing the dump to {path} in the container")).await;
    // The path is the script's first parameter, so no quoting stands between it and the shell.
    let writer = "cat > \"$1\" && [ -s \"$1\" ] || { echo 'the dump is empty or could not be \
                  written' >&2; exit 1; }";
    let (written, bytes) =
        run_tool(docker, container, &["sh", "-c", writer, "sh", &path], &[], reader, log).await?;
    if written.exit_code != 0 {
        let _ = docker.exec_output(container, &["rm", "-f", &path], &[]).await;
        return Err(failed("the ClickHouse archive could not be written", &written));
    }
    let restored = docker
        .exec_output(
            container,
            &[
                "clickhouse-client",
                "--query",
                &format!("RESTORE DATABASE `{database}` FROM File('{archive}')"),
            ],
            &[],
        )
        .await;
    // The archive sits in the database's own volume, so it goes however the restore ended.
    if let Err(e) = docker.exec_output(container, &["rm", "-f", &path], &[]).await {
        warn!(container, path, error = %e, "the archive of an import was left in the database's volume");
    }
    let restored = restored
        .map_err(|e| JobError::RestoreFailed(format!("clickhouse-client could not run: {e}")))?;
    let said = String::from_utf8_lossy(&restored.stdout).trim().to_owned();
    if !said.is_empty() {
        log.say(said).await;
    }
    if restored.exit_code != 0 {
        return Err(failed(
            "RESTORE",
            &ExecResult {
                stdout: String::new(),
                stderr: restored.stderr,
                exit_code: restored.exit_code,
            },
        ));
    }
    Ok(bytes)
}

/// The first `len` bytes of `reader`, however few it holds.
pub(crate) async fn peek(
    reader: &mut (impl AsyncRead + Unpin),
    len: usize,
) -> std::io::Result<Vec<u8>> {
    let mut head = vec![0u8; len];
    let mut filled = 0;
    while filled < len {
        let read = reader.read(&mut head[filled..]).await?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    head.truncate(filled);
    Ok(head)
}

/// The error of a tool that ended with a code other than 0.
fn failed(tool: &str, output: &ExecResult) -> JobError {
    let said = format!("{} {}", output.stdout.trim(), output.stderr.trim());
    let said: String =
        said.chars().rev().take(SAID_CHARS).collect::<Vec<_>>().into_iter().rev().collect();
    JobError::RestoreFailed(format!("{tool} ended with code {}: {said}", output.exit_code))
}

/// [`failed`] when `output` did not end with 0.
fn succeeded(tool: &str, output: &ExecResult) -> JobResult<()> {
    if output.exit_code == 0 { Ok(()) } else { Err(failed(tool, output)) }
}

/// `text` as a JavaScript string literal.
fn js_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

/// What the tools have printed that the log has not been written to yet.
#[derive(Debug, Default)]
struct LogBuffer {
    /// The start of a line that no line end has closed yet.
    tail: String,
    /// Lines waiting to be written.
    ready: Vec<String>,
    /// Whether output was left out for being more than [`MAX_OUTPUT_BYTES`].
    full: bool,
}

impl LogBuffer {
    /// Add output, keeping at most [`MAX_OUTPUT_BYTES`] of it and closing the lines that are
    /// complete.
    fn push(&mut self, text: &str) {
        if self.full {
            return;
        }
        let kept = self.tail.len() + self.ready.iter().map(String::len).sum::<usize>();
        let room = MAX_OUTPUT_BYTES.saturating_sub(kept);
        let text = if text.len() > room {
            self.full = true;
            &text[..text.floor_char_boundary(room)]
        } else {
            text
        };
        self.tail.push_str(text);
        if self.full {
            self.ready
                .push("...the rest of what the tools printed is left out of this log".to_owned());
        }
        while let Some(at) = self.tail.find(['\n', '\r']) {
            self.ready.push(self.tail[..at].trim().to_owned());
            self.tail.drain(..=at);
        }
    }

    /// The lines that are complete.
    fn take_lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.ready)
    }

    /// The last line, which no line end closed.
    fn take_tail(&mut self) -> String {
        std::mem::take(&mut self.tail).trim().to_owned()
    }
}

/// The lock of a [`LogBuffer`], which is taken for no longer than a memory operation.
fn locked(buffer: &Mutex<LogBuffer>) -> MutexGuard<'_, LogBuffer> {
    buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The log of the import's deployment, which is read while the job runs.
pub(crate) struct Log<'a> {
    pub(crate) path: &'a str,
}

impl Log<'_> {
    /// Write one line, and say it in the server's own log.
    async fn say(&self, line: impl AsRef<str>) {
        let line = line.as_ref();
        info!("database import: {line}");
        crate::deploy::append_log(&Some(self.path.to_owned()), line).await;
    }

    /// Write what the tools have printed since the last time.
    async fn flush(&self, buffer: &Mutex<LogBuffer>) {
        let lines = locked(buffer).take_lines();
        for line in lines.iter().filter(|line| !line.is_empty()) {
            self.say(line).await;
        }
    }
}

/// A dump on its way into a tool, which says every [`PROGRESS_BYTES`] how far it has got and
/// cuts off a dump larger than [`IMPORT_MAX_BYTES`].
struct Counting<R> {
    inner: R,
    streamed: u64,
    next_report: u64,
    buffer: Arc<Mutex<LogBuffer>>,
}

impl<R: AsyncRead + Unpin> AsyncRead for Counting<R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let polled = Pin::new(&mut this.inner).poll_read(cx, buf);
        if matches!(polled, Poll::Ready(Ok(()))) {
            let read = u64::try_from(buf.filled().len().saturating_sub(before)).unwrap_or(u64::MAX);
            this.streamed = this.streamed.saturating_add(read);
            if this.streamed > IMPORT_MAX_BYTES {
                locked(&this.buffer).push(&format!(
                    "the dump is larger than the {IMPORT_MAX_BYTES} bytes an import takes, so it \
                     was cut off\n"
                ));
                return Poll::Ready(Err(std::io::Error::other(
                    "the dump is larger than the import limit",
                )));
            }
            if this.streamed >= this.next_report {
                locked(&this.buffer)
                    .push(&format!("{} MiB of the dump streamed so far\n", this.streamed / MIB));
                this.next_report = this.streamed.saturating_add(PROGRESS_BYTES);
            }
        }
        polled
    }
}

/// Stream `reader` into the standard input of `argv`, run with no shell around it in
/// `container`, and write what it prints to the log while it runs.
async fn run_tool<R>(
    docker: &DockerClient,
    container: &str,
    argv: &[&str],
    env: &[(&str, &str)],
    reader: R,
    log: &Log<'_>,
) -> JobResult<(ExecResult, u64)>
where
    R: AsyncRead + Unpin + Send,
{
    let buffer = Arc::new(Mutex::new(LogBuffer::default()));
    let tapped = Arc::clone(&buffer);
    let counting = Counting {
        inner: reader,
        streamed: 0,
        next_report: PROGRESS_BYTES,
        buffer: Arc::clone(&buffer),
    };
    let tool = argv.first().copied().unwrap_or("the import tool");
    let run = docker.exec_with_stdin_stream_tapping(container, argv, env, counting, move |chunk| {
        let text = match chunk {
            ExecChunk::Stdout(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            ExecChunk::Stderr(text) => text,
        };
        locked(&tapped).push(&text);
    });
    tokio::pin!(run);
    let outcome = loop {
        tokio::select! {
            outcome = &mut run => break outcome,
            () = tokio::time::sleep(LOG_INTERVAL) => log.flush(&buffer).await,
        }
    };
    log.flush(&buffer).await;
    let tail = locked(&buffer).take_tail();
    if !tail.is_empty() {
        log.say(tail).await;
    }
    let (output, bytes) = outcome.map_err(|e| {
        JobError::RestoreFailed(format!("{tool} could not run in {container}: {e}"))
    })?;
    Ok((output, bytes))
}
