//! Emergency export (BAK-024, P08.S06).
//!
//! `POST /export/{application|compose|project|server}/{id}` streams a
//! password-protected zip of the environment variables and the local database
//! dumps of a service, a project or a server into the response body. Nothing is
//! written to disk: the archive is built in memory on a thread of its own and
//! its bytes go out as they are made.
//!
//! Every entry is encrypted with AES-256 (the WinZip AES extension), and the
//! last entry, `manifest.json`, says of everything the export set out to put in
//! whether it is in the archive and, when it is not, why.

#![allow(missing_docs)]

use std::collections::HashSet;
use std::io::Write;

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, header},
    response::Response,
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::{
    databases::types::{Dump, Engine},
    db::entities::{
        application, compose, compose_service_database, engine_database, environment, libsql,
        mariadb, mongo, mysql, postgres, redis,
    },
    db::services::core::{
        find_application_by_id, find_applications_by_environment, find_compose_by_id,
        find_composes_by_environment, find_environments_by_project, find_project_by_id,
        find_server_by_id,
    },
    docker::{AttachedExec, DockerClient, ExecChunk},
    export::{EntryKind, EntryStatus, ExportError, ExportZip, ManifestScope},
    server::is_local_server_id,
};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Deserialize;
use tokio::{runtime::Handle, sync::mpsc};
use tracing::{error, info, instrument, warn};

use crate::{crypto, error::ApiError, extractors::AuthUser, state::AppState};

/// How many chunks of the archive may wait to be sent.
const CHANNEL_SLOTS: usize = 8;

/// How much of what a dump tool printed on stderr a reason repeats.
const STDERR_TAIL_BYTES: usize = 2048;

/// The directory ClickHouse's `BACKUP ... TO File(...)` writes into.
const CLICKHOUSE_BACKUP_DIR: &str = "/var/lib/clickhouse/backups";

/// What the export is encrypted with.
#[derive(Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ExportRequest {
    #[garde(length(min = 1, max = 1024))]
    pub password: String,
}

impl std::fmt::Debug for ExportRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportRequest").finish_non_exhaustive()
    }
}

/// What is exported: a service, as an application or a compose, a project or a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportKind {
    /// One application.
    Application,
    /// One compose.
    Compose,
    /// A project, with everything in its environments.
    Project,
    /// A server, with everything that runs on it.
    Server,
}

impl ExportKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Compose => "compose",
            Self::Project => "project",
            Self::Server => "server",
        }
    }

    fn resource_type(self) -> ResourceType {
        match self {
            Self::Application => ResourceType::Application,
            Self::Compose => ResourceType::Compose,
            Self::Project => ResourceType::Project,
            Self::Server => ResourceType::Server,
        }
    }
}

/// Where the container of a database is found.
enum Container {
    /// A Swarm service by that name, or else a container of that name.
    Named(String),
    /// A service of a compose, by the labels Docker Compose gives its containers.
    ComposeService(oxploy_jobs::backup::ComposeService),
}

/// A database the export sets out to dump.
struct DatabaseToDump {
    path: String,
    resource: String,
    engine: Option<Engine>,
    database: String,
    user: Option<String>,
    password: Option<String>,
    server_id: Option<String>,
    container: Container,
}

/// One thing the export puts in the archive, or says it did not.
enum Item {
    Env { path: String, resource: String, env: Option<String> },
    Database(Box<DatabaseToDump>),
}

/// Everything an export sets out to put in the archive.
struct ExportPlan {
    scope: ManifestScope,
    file_name: String,
    items: Vec<Item>,
}

/// Keeps the paths of the archive apart: two resources can have the same name.
#[derive(Default)]
struct Namer {
    taken: HashSet<String>,
}

/// `file` numbered `n` before its extension: `orders-2.sql`.
fn numbered(dir: &str, file: &str, n: usize) -> String {
    let (stem, rest) = file.find('.').map_or((file, ""), |at| (&file[..at], &file[at..]));
    format!("{dir}{stem}-{n}{rest}")
}

impl Namer {
    fn unique(&mut self, path: String) -> String {
        if self.taken.insert(path.clone()) {
            return path;
        }
        let at = path.rfind('/').map_or(0, |slash| slash + 1);
        let (dir, file) = path.split_at(at);
        // `stem-N` differs for every N, and only finitely many paths are taken, so this ends.
        let mut n = 2_usize;
        loop {
            let candidate = numbered(dir, file, n);
            if self.taken.insert(candidate.clone()) {
                return candidate;
            }
            n += 1;
        }
    }
}

/// `name` with only what a file name takes.
fn safe_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '-' })
        .collect();
    if stem.is_empty() { "export".to_owned() } else { stem }
}

/// The extension a dump of `engine` is saved with.
fn dump_extension(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres | Engine::Postgis | Engine::Timescaledb => "pgdump",
        Engine::Mysql | Engine::Mariadb | Engine::Sqlite | Engine::Libsql => "sql",
        Engine::Mongo => "archive",
        Engine::Clickhouse => "backup",
        _ => "dump",
    }
}

/// A value that is set, or `None` when it is empty.
fn present(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn decrypt(key: Option<&Vec<u8>>, stored: &str) -> Result<String, ApiError> {
    crypto::decrypt_value(key, stored).map_err(|e| ApiError::Internal(e.to_string()))
}

/// The name of a resource, with its kind: `postgres 'payments'`.
fn named(kind: &str, name: &str) -> String {
    format!("{kind} '{name}'")
}

/// Which rows of the database tables an export takes.
enum Within {
    /// The databases of these environments.
    Environments(Vec<String>),
    /// The databases of this server.
    Server(String),
}

type PlanResult = Result<ExportPlan, ApiError>;

/// Read everything a scope exports, with its secrets decrypted, before the first byte of the
/// archive is written.
async fn load_plan(
    db: &DatabaseConnection,
    key: Option<&Vec<u8>>,
    kind: ExportKind,
    id: &str,
) -> PlanResult {
    let missing = || ApiError::NotFound(format!("{} {id} not found", kind.as_str()));
    let mut namer = Namer::default();
    let mut items: Vec<Item> = Vec::new();
    let name = match kind {
        ExportKind::Application => {
            let row = find_application_by_id(db, id).await?.ok_or_else(missing)?;
            let path = namer.unique(format!("applications/{}/.env", row.app_name));
            items.push(Item::Env {
                path,
                resource: named("application", &row.name),
                env: reveal_env(key, row.env.as_deref())?,
            });
            row.name
        }
        ExportKind::Compose => {
            let row = find_compose_by_id(db, id).await?.ok_or_else(missing)?;
            push_compose(db, key, &row, &mut namer, &mut items).await?;
            row.name
        }
        ExportKind::Project => {
            let row = find_project_by_id(db, id).await?.ok_or_else(missing)?;
            let path = namer.unique(format!("projects/{}/.env", safe_stem(&row.name)));
            items.push(Item::Env {
                path,
                resource: named("project", &row.name),
                env: Some(row.env.clone()),
            });
            let environments: Vec<environment::Model> =
                find_environments_by_project(db, id).await?;
            for env in &environments {
                for app in find_applications_by_environment(db, &env.environment_id).await? {
                    push_application(key, &app, &mut namer, &mut items)?;
                }
                for compose_row in find_composes_by_environment(db, &env.environment_id).await? {
                    push_compose(db, key, &compose_row, &mut namer, &mut items).await?;
                }
            }
            let ids: Vec<String> = environments.into_iter().map(|env| env.environment_id).collect();
            if !ids.is_empty() {
                push_databases(db, key, &Within::Environments(ids), &mut namer, &mut items).await?;
            }
            row.name
        }
        ExportKind::Server => {
            let row = find_server_by_id(db, id).await?.ok_or_else(missing)?;
            let apps = application::Entity::find()
                .filter(application::Column::ServerId.eq(id))
                .all(db)
                .await?;
            for app in &apps {
                push_application(key, app, &mut namer, &mut items)?;
            }
            let composes =
                compose::Entity::find().filter(compose::Column::ServerId.eq(id)).all(db).await?;
            for compose_row in &composes {
                push_compose(db, key, compose_row, &mut namer, &mut items).await?;
            }
            push_databases(db, key, &Within::Server(id.to_owned()), &mut namer, &mut items).await?;
            row.name
        }
    };
    let file_name = format!(
        "oxploy-export-{}-{}-{}.zip",
        kind.as_str(),
        safe_stem(&name),
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    );
    Ok(ExportPlan {
        scope: ManifestScope { kind: kind.as_str().to_owned(), id: id.to_owned(), name },
        file_name,
        items,
    })
}

fn push_application(
    key: Option<&Vec<u8>>,
    app: &application::Model,
    namer: &mut Namer,
    items: &mut Vec<Item>,
) -> Result<(), ApiError> {
    let path = namer.unique(format!("applications/{}/.env", app.app_name));
    items.push(Item::Env {
        path,
        resource: named("application", &app.name),
        env: reveal_env(key, app.env.as_deref())?,
    });
    Ok(())
}

/// A stored application or compose env blob with its sealed values in the
/// clear, for the archive (P15.S03): an export carries secrets decrypted, as
/// it carries database passwords decrypted. A legacy plaintext blob is
/// returned as it is.
fn reveal_env(key: Option<&Vec<u8>>, env: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(env) = env else {
        return Ok(None);
    };
    let key = key.map(Vec::as_slice);
    Ok(Some(oxploy_infra::db::services::env_var::reveal_env_text(key, env)?))
}

/// The env of a compose and the dumps of the database services its file defines (P06.S05).
async fn push_compose(
    db: &DatabaseConnection,
    key: Option<&Vec<u8>>,
    row: &compose::Model,
    namer: &mut Namer,
    items: &mut Vec<Item>,
) -> Result<(), ApiError> {
    let path = namer.unique(format!("composes/{}/.env", row.app_name));
    items.push(Item::Env {
        path,
        resource: named("compose", &row.name),
        env: reveal_env(key, row.env.as_deref())?,
    });
    let recorded = compose_service_database::Entity::find()
        .filter(compose_service_database::Column::ComposeId.eq(&row.compose_id))
        .all(db)
        .await?;
    for service in recorded {
        let engine = Engine::parse(&service.engine);
        let extension = engine.map_or("dump", dump_extension);
        let path = namer.unique(format!(
            "composes/{}/databases/{}.{}",
            row.app_name, service.service_name, extension
        ));
        let service_name = if row.randomize && !row.suffix.is_empty() {
            oxploy_domain::compose::randomize::add_suffix(&service.service_name, &row.suffix)
        } else {
            service.service_name.clone()
        };
        let password = match service.database_password.as_deref() {
            Some(stored) => Some(decrypt(key, stored)?),
            None => None,
        };
        items.push(Item::Database(Box::new(DatabaseToDump {
            path,
            resource: format!(
                "{} (service '{}')",
                named("compose", &row.name),
                service.service_name
            ),
            engine,
            database: service.database_name.clone().unwrap_or_default(),
            user: present(service.database_user.unwrap_or_default()),
            password,
            server_id: row.server_id.clone(),
            container: Container::ComposeService(oxploy_jobs::backup::ComposeService {
                project: row.app_name.clone(),
                service: service_name,
                stack: row.compose_type == oxploy_infra::db::entities::enums::ComposeType::Stack,
                randomized: row.randomize,
            }),
        })));
    }
    Ok(())
}

/// Every managed database in `within`, of each table the engines are kept in.
async fn push_databases(
    db: &DatabaseConnection,
    key: Option<&Vec<u8>>,
    within: &Within,
    namer: &mut Namer,
    items: &mut Vec<Item>,
) -> Result<(), ApiError> {
    /// The rows of one table an export takes.
    macro_rules! rows {
        ($entity:ident) => {{
            let query = $entity::Entity::find();
            let taken = match within {
                Within::Environments(ids) => {
                    query.filter($entity::Column::EnvironmentId.is_in(ids.clone()))
                }
                Within::Server(server_id) => query.filter($entity::Column::ServerId.eq(server_id)),
            };
            taken.all(db).await?
        }};
    }

    /// Put a managed database in the plan.
    macro_rules! managed {
        ($row:expr, $engine:expr, $database:expr, $user:expr, $password:expr $(,)?) => {{
            let row = &$row;
            let engine: Engine = $engine;
            let database: String = $database;
            let path = namer.unique(format!(
                "databases/{}/{}.{}",
                row.app_name,
                database,
                dump_extension(engine)
            ));
            items.push(Item::Database(Box::new(DatabaseToDump {
                resource: format!("{} (database '{database}')", named(engine.label(), &row.name)),
                path,
                engine: Some(engine),
                database,
                user: $user,
                password: $password,
                server_id: row.server_id.clone(),
                container: Container::Named(row.app_name.clone()),
            })));
        }};
    }

    for row in rows!(postgres) {
        managed!(
            row,
            Engine::Postgres,
            row.database_name.clone(),
            present(row.database_user.clone()),
            Some(decrypt(key, &row.database_password)?),
        );
    }
    for row in rows!(mysql) {
        managed!(
            row,
            Engine::Mysql,
            row.database_name.clone(),
            None,
            Some(decrypt(key, &row.database_root_password)?),
        );
    }
    for row in rows!(mariadb) {
        managed!(
            row,
            Engine::Mariadb,
            row.database_name.clone(),
            present(row.database_user.clone()),
            Some(decrypt(key, &row.database_password)?),
        );
    }
    for row in rows!(mongo) {
        managed!(
            row,
            Engine::Mongo,
            row.name.clone(),
            present(row.database_user.clone()),
            Some(decrypt(key, &row.database_password)?),
        );
    }
    for row in rows!(libsql) {
        managed!(row, Engine::Libsql, row.name.clone(), None, None);
    }
    for row in rows!(redis) {
        managed!(row, Engine::Redis, row.name.clone(), None, None);
    }
    for row in rows!(engine_database) {
        let engine = Engine::parse(&row.engine);
        let extension = engine.map_or("dump", dump_extension);
        let database = row.database_name.clone().unwrap_or_default();
        let path = namer.unique(format!("databases/{}/{}.{}", row.app_name, database, extension));
        items.push(Item::Database(Box::new(DatabaseToDump {
            path,
            resource: format!("{} (database '{database}')", named(&row.engine, &row.name)),
            engine,
            database,
            user: present(row.database_user.clone().unwrap_or_default()),
            password: Some(decrypt(key, &row.database_password)?),
            server_id: row.server_id.clone(),
            container: Container::Named(row.app_name.clone()),
        })));
    }
    Ok(())
}

/// The body of the response: the chunks the archive is written in, as they come.
struct ChunkStream(mpsc::Receiver<Result<Bytes, std::io::Error>>);

impl futures::Stream for ChunkStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

/// The writer the archive is built through: every write becomes a chunk on the channel to the
/// response.
struct ChannelWriter {
    tx: mpsc::Sender<Result<Bytes, std::io::Error>>,
}

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.tx
            .blocking_send(Ok(Bytes::copy_from_slice(buf)))
            .map_err(|_| std::io::Error::other("the download was closed"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How the stdout of a dump ended.
enum Streamed {
    /// The process closed its output after `bytes` bytes.
    Done { bytes: u64, stderr: String },
    /// The stream broke before that.
    Lost(String),
}

/// Keep the end of what a tool printed on stderr.
fn push_tail(tail: &mut Vec<u8>, text: &str) {
    tail.extend_from_slice(text.as_bytes());
    if tail.len() > STDERR_TAIL_BYTES {
        tail.drain(..tail.len() - STDERR_TAIL_BYTES);
    }
}

/// Write what a started exec prints on stdout into the open dump.
fn stream_into<W: Write>(
    zip: &mut ExportZip<W>,
    exec: &mut AttachedExec,
    handle: &Handle,
) -> Result<Streamed, ExportError> {
    let mut bytes: u64 = 0;
    let mut tail: Vec<u8> = Vec::new();
    loop {
        match handle.block_on(exec.next_chunk()) {
            Ok(Some(ExecChunk::Stdout(chunk))) => {
                bytes = bytes.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
                zip.write_dump(&chunk)?;
            }
            Ok(Some(ExecChunk::Stderr(text))) => push_tail(&mut tail, &text),
            Ok(None) => {
                let stderr = String::from_utf8_lossy(&tail).into_owned();
                return Ok(Streamed::Done { bytes, stderr });
            }
            Err(e) => return Ok(Streamed::Lost(format!("the stream of the dump broke: {e}"))),
        }
    }
}

/// Wait for a dump's process to end and write its line in the manifest.
fn finish_stdout_dump<W: Write>(
    zip: &mut ExportZip<W>,
    mut exec: AttachedExec,
    handle: &Handle,
    path: &str,
    resource: &str,
    program: &str,
) -> Result<(), ExportError> {
    let (bytes, stderr) = match stream_into(zip, &mut exec, handle)? {
        Streamed::Done { bytes, stderr } => (bytes, stderr),
        Streamed::Lost(reason) => return zip.dump_failed(path, resource, reason),
    };
    match handle.block_on(exec.finish()) {
        Ok(0) => zip.dump_done(path, resource, bytes),
        Ok(code) => zip.dump_failed(
            path,
            resource,
            format!("{program} ended with exit code {code}: {}", stderr.trim()),
        ),
        Err(e) => zip.dump_failed(path, resource, format!("its exit code could not be read: {e}")),
    }
}

/// The running container a database dumps in.
async fn resolve_container(docker: &DockerClient, target: &Container) -> Result<String, String> {
    match target {
        Container::Named(name) => {
            if let Ok(Some(id)) = docker.find_swarm_container(name).await {
                return Ok(id);
            }
            Ok(name.clone())
        }
        Container::ComposeService(service) => {
            oxploy_jobs::backup::find_compose_service_container(docker, service)
                .await
                .map_err(|e| e.to_string())
        }
    }
}

/// Whether `name` can go into a ClickHouse statement unquoted.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Dump a ClickHouse database: the server writes an archive of it, which is read out of the
/// container into the archive and removed from the database's volume again.
fn clickhouse_dump<W: Write>(
    zip: &mut ExportZip<W>,
    target: &DatabaseToDump,
    docker: &DockerClient,
    handle: &Handle,
    container: &str,
) -> Result<(), ExportError> {
    let path = target.path.as_str();
    let resource = target.resource.as_str();
    if !is_plain_name(&target.database) {
        zip.skipped(
            EntryKind::DatabaseDump,
            path,
            resource,
            format!(
                "'{}' is not a name a ClickHouse backup can take: letters, digits, '.', '_' and \
                 '-' only",
                target.database
            ),
        );
        return Ok(());
    }
    let archive = format!("oxploy-export-{}.backup", chrono::Utc::now().timestamp_millis());
    let path_in_container = format!("{CLICKHOUSE_BACKUP_DIR}/{archive}");
    let result = (|| {
        let statement = format!("BACKUP DATABASE `{}` TO File('{archive}')", target.database);
        let made = handle.block_on(docker.exec_output(
            container,
            &["clickhouse-client", "--query", &statement],
            &[],
        ));
        match made {
            Ok(out) if out.exit_code == 0 => {}
            Ok(out) => {
                return zip.dump_failed(
                    path,
                    resource,
                    format!(
                        "the ClickHouse backup ended with exit code {}: {}",
                        out.exit_code,
                        out.stderr.trim()
                    ),
                );
            }
            Err(e) => {
                return zip.dump_failed(
                    path,
                    resource,
                    format!("the ClickHouse backup could not run: {e}"),
                );
            }
        }
        let started =
            handle.block_on(docker.start_exec_output(container, &["cat", &path_in_container], &[]));
        let cat = match started {
            Ok(exec) => exec,
            Err(e) => {
                return zip.dump_failed(
                    path,
                    resource,
                    format!("the ClickHouse backup could not be read: {e}"),
                );
            }
        };
        zip.begin_dump(path)?;
        finish_stdout_dump(zip, cat, handle, path, resource, "cat")
    })();
    // The archive is in the database's own volume, so it is removed however the dump went.
    match handle.block_on(docker.exec_output(container, &["rm", "-f", &path_in_container], &[])) {
        Ok(removed) if removed.exit_code == 0 => {}
        Ok(removed) => warn!(
            container,
            archive = %archive,
            exit_code = removed.exit_code,
            "the ClickHouse backup archive was left in the database's volume"
        ),
        Err(e) => warn!(
            container,
            archive = %archive,
            error = %e,
            "the ClickHouse backup archive was left in the database's volume"
        ),
    }
    result
}

/// Dump one database into the archive, or say in the manifest why it is not in it.
///
/// The Docker calls are awaited one at a time from the thread that builds the archive, which is
/// not a thread of the runtime: the bytes of a dump are written between them.
fn dump_database<W: Write>(
    zip: &mut ExportZip<W>,
    target: &DatabaseToDump,
    docker: &DockerClient,
    handle: &Handle,
) -> Result<(), ExportError> {
    let path = target.path.as_str();
    let resource = target.resource.as_str();
    let Some(engine) = target.engine else {
        zip.skipped(
            EntryKind::DatabaseDump,
            path,
            resource,
            "its engine is not one Oxploy knows how to dump",
        );
        return Ok(());
    };
    let Some(dump) = engine.dump() else {
        zip.skipped(
            EntryKind::DatabaseDump,
            path,
            resource,
            format!("{} has no dump tool; its data is kept by a volume backup", engine.label()),
        );
        return Ok(());
    };
    if !is_local_server_id(target.server_id.as_deref()) {
        zip.skipped(
            EntryKind::DatabaseDump,
            path,
            resource,
            format!(
                "it runs on the remote server '{}', and an export dumps the databases of this \
                 server only",
                target.server_id.clone().unwrap_or_default()
            ),
        );
        return Ok(());
    }
    let container = match handle.block_on(resolve_container(docker, &target.container)) {
        Ok(container) => container,
        Err(reason) => {
            zip.skipped(EntryKind::DatabaseDump, path, resource, reason);
            return Ok(());
        }
    };

    match dump {
        Dump::ToFile => clickhouse_dump(zip, target, docker, handle, &container),
        Dump::ToStdout { program, arguments, password_variable } => {
            let user = match (engine, target.user.as_deref()) {
                (Engine::Postgres | Engine::Postgis | Engine::Timescaledb, None) => {
                    Some("postgres")
                }
                (Engine::Mysql, None) => Some("root"),
                (Engine::Mariadb, None) => Some("mariadb"),
                (_, user) => user,
            };
            let mut cmd: Vec<String> = std::iter::once(program.to_owned())
                .chain(arguments.iter().map(|argument| {
                    argument
                        .replace("$database", &target.database)
                        .replace("$user", user.unwrap_or_default())
                }))
                .collect();
            let mut env: Vec<(&str, &str)> = Vec::new();
            if let Some(variable) = password_variable
                && let Some(password) = target.password.as_deref().filter(|p| !p.is_empty())
            {
                env.push((variable, password));
            }
            // mongodump reads no password from an environment: it gets one in a private file of
            // the container, which is removed when the dump has ended however it ended.
            let config = if engine == Engine::Mongo {
                let written = handle.block_on(oxploy_jobs::restore::write_mongo_password_config(
                    docker,
                    &container,
                    target.password.as_deref().unwrap_or_default(),
                ));
                match written {
                    Ok(config) => config,
                    Err(e) => {
                        return zip.dump_failed(
                            path,
                            resource,
                            format!("its password file could not be written: {e}"),
                        );
                    }
                }
            } else {
                None
            };
            if engine == Engine::Mongo {
                if let Some(user) = user {
                    cmd.extend([
                        "--username".to_owned(),
                        user.to_owned(),
                        "--authenticationDatabase".to_owned(),
                        "admin".to_owned(),
                    ]);
                }
                if let Some(file) = config.as_deref() {
                    cmd.extend(["--config".to_owned(), file.to_owned()]);
                }
            }
            let result = (|| {
                let started = handle.block_on(docker.start_exec_output(
                    &container,
                    &cmd.iter().map(String::as_str).collect::<Vec<_>>(),
                    &env,
                ));
                let exec = match started {
                    Ok(exec) => exec,
                    Err(e) => {
                        return zip.dump_failed(
                            path,
                            resource,
                            format!("the dump could not start: {e}"),
                        );
                    }
                };
                zip.begin_dump(path)?;
                finish_stdout_dump(zip, exec, handle, path, resource, program)
            })();
            if let Some(file) = config.as_deref() {
                handle.block_on(oxploy_jobs::restore::remove_mongo_password_config(
                    docker, &container, file,
                ));
            }
            result
        }
    }
}

/// Build the archive of `plan` on the thread that runs this, outside the runtime.
fn run(
    plan: ExportPlan,
    docker: DockerClient,
    password: String,
    handle: Handle,
    tx: mpsc::Sender<Result<Bytes, std::io::Error>>,
) {
    let ExportPlan { scope, file_name, items } = plan;
    let failure = tx.clone();
    let mut zip = ExportZip::new(ChannelWriter { tx }, password, scope);
    for item in items {
        let written = match item {
            Item::Env { path, resource, env } => zip.add_env(&path, &resource, env.as_deref()),
            Item::Database(target) => dump_database(&mut zip, &target, &docker, &handle),
        };
        if let Err(e) = written {
            error!(error = %e, file_name = %file_name, "the export stopped before its end");
            drop(zip);
            let _ = failure.blocking_send(Err(std::io::Error::other(e.to_string())));
            return;
        }
    }
    let entries = &zip.manifest().entries;
    let count = |status| entries.iter().filter(|entry| entry.status == status).count();
    info!(
        file_name = %file_name,
        included = count(EntryStatus::Included),
        skipped = count(EntryStatus::Skipped),
        failed = count(EntryStatus::Failed),
        "the export was streamed"
    );
    if let Err(e) = zip.finish() {
        error!(error = %e, file_name = %file_name, "the export could not be finished");
        let _ = failure.blocking_send(Err(std::io::Error::other(e.to_string())));
    }
}

async fn require_exportable(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    kind: ExportKind,
    id: &str,
) -> Result<(), ApiError> {
    match kind {
        ExportKind::Application => {
            super::ownership::application(auth, db, id, Action::Read).await.map(drop)
        }
        ExportKind::Compose => {
            super::ownership::compose(auth, db, id, Action::Read).await.map(drop)
        }
        ExportKind::Project => {
            super::ownership::project(auth, db, id).await?;
            let environments: std::collections::HashSet<String> =
                oxploy_infra::db::services::core::find_environments_by_project(db, id)
                    .await?
                    .into_iter()
                    .map(|row| row.environment_id)
                    .collect();
            for environment_id in &environments {
                auth.require_environment_access(environment_id, Action::Read)?;
            }
            let services = super::resources::service_ids(db, Some(&environments)).await?;
            if !services.iter().all(|service| auth.can_access_service(service)) {
                return Err(ApiError::NotFound(format!("project {id} not found")));
            }
            Ok(())
        }
        ExportKind::Server => crate::tenancy::require_host(auth, db, Some(id)).await,
    }
}

/// Stream the password-protected export of one service, project or server as the response.
#[instrument(skip_all, fields(kind = kind.as_str(), id = %id))]
#[utoipa::path(
    post,
    path = "/export/{kind}/{id}",
    operation_id = "export_export_resource",
    tag = "export",
    params(("kind" = String, Path), ("id" = String, Path)),
    request_body = ExportRequest,
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn export_resource(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((kind, id)): Path<(ExportKind, String)>,
    Json(body): Json<ExportRequest>,
) -> Result<Response, ApiError> {
    auth.require_permission(Action::Read, kind.resource_type())?;
    auth.require_sensitive_access()?;
    require_exportable(&auth, &state.db, kind, &id).await?;
    body.validate()?;
    let plan = load_plan(&state.db, state.encryption_key.as_deref(), kind, &id).await?;
    let docker = state.resolve_server(None).await?.docker().clone();
    let file_name = plan.file_name.clone();

    let (tx, rx) = mpsc::channel(CHANNEL_SLOTS);
    let handle = Handle::current();
    tokio::task::spawn_blocking(move || run(plan, docker, body.password, handle, tx));

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    let attachment = format!("attachment; filename=\"{file_name}\"");
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&attachment).map_err(|e| ApiError::Internal(e.to_string()))?,
    );
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(Response::new(Body::from_stream(ChunkStream(rx))))
}
