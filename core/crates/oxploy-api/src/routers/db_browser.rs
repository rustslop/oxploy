//! The SQL data editor (P22.S01, DEV-001 and DEV-002): browse schemas,
//! tables, structure and paged rows, edit rows, and run SQL with a timeout
//! and a row cap, for PostgreSQL and the MySQL family.
//!
//! Statements run inside the running container of the database, as the
//! superuser of its row for PostgreSQL and as root for MySQL and MariaDB --
//! the same exec pattern as the logical-database administration of P07.S07,
//! reached over the container network with no public port. A password
//! reaches the client in its environment, never on a command line. The
//! server is given a 15-second statement timeout of its own, an outer
//! timeout backs it, and reads are fetched one row past the cap so the
//! answer can say when more followed.
//!
//! Reading needs the read permission on the database; any write -- a row
//! edit or a statement the classifier calls a write -- needs update.
//! Every run is logged with who ran it, its access, its status, the row
//! counts and its duration; the logged text is redacted, and no database
//! credential ever appears in a response.

#![allow(missing_docs)]

use std::time::{Duration, Instant};

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
    routing::{get, post},
};
use oxploy_domain::devtools::{
    PrintedTable, ROW_CAP, SqlFamily, build_row_insert, build_row_update, is_plain_identifier,
    parse_csv_table, parse_tsv_table, redact_for_log, sql_writes,
};
use oxploy_domain::permissions::Action;
use oxploy_infra::databases::{DatabaseRecord, Engine, EngineStore};
use oxploy_infra::db::entities::db_query_log;
use oxploy_infra::docker::ExecResult;
use oxploy_infra::server::ServerContext;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::database::{load_for, resource_type};
use super::database_admin::{Family, literal};

/// One logged run of the data editor.
pub(crate) struct LogInput {
    pub engine: String,
    pub resource_type: String,
    pub resource_id: String,
    pub database_name: Option<String>,
    pub user_id: String,
    pub kind: String,
    pub command: String,
    pub access: String,
    pub status: String,
    pub rows_returned: Option<i32>,
    pub rows_affected: Option<i32>,
    pub duration_ms: i32,
}

/// Write one row of the query log. The command is redacted here, at the one
/// place every editor run passes through, so no caller can log a secret by
/// forgetting to.
pub(crate) async fn log_query(state: &AppState, input: LogInput) -> Result<(), ApiError> {
    let row = db_query_log::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        engine: Set(input.engine),
        resource_type: Set(input.resource_type),
        resource_id: Set(input.resource_id),
        database_name: Set(input.database_name),
        user_id: Set(input.user_id),
        kind: Set(input.kind),
        command: Set(redact_for_log(&input.command)),
        access: Set(input.access),
        status: Set(input.status),
        rows_returned: Set(input.rows_returned),
        rows_affected: Set(input.rows_affected),
        duration_ms: Set(input.duration_ms),
        created_at: Set(chrono::Utc::now().naive_utc()),
    };
    row.insert(&state.db)
        .await
        .map(|_| ())
        .map_err(|error| ApiError::Internal(format!("the query log could not be written: {error}")))
}

/// What an editor execution ended as, for the log and the answer.
enum ExecOutcome {
    Done(ExecResult),
    Timeout,
}

/// The running container of a database, as the editor reaches it.
struct SqlClient {
    ctx: ServerContext,
    container: String,
    family: Family,
    client: &'static str,
    user: String,
    password: String,
    root_password: String,
}

impl SqlClient {
    async fn open(
        state: &AppState,
        engine: Engine,
        item: &DatabaseRecord,
    ) -> Result<Self, ApiError> {
        let family = Family::of(engine)?;
        let decrypt = |stored: &str| {
            crypto::decrypt_value(state.encryption_key.as_deref(), stored)
                .map_err(|e| ApiError::Internal(e.to_string()))
        };
        let client = match engine {
            Engine::Mariadb => "mariadb",
            Engine::Mysql => "mysql",
            _ => "psql",
        };
        Ok(Self {
            ctx: state.resolve_server(item.server_id.as_deref()).await?,
            container: item.app_name.clone(),
            family,
            client,
            user: item.database_user.clone().unwrap_or_else(|| "postgres".to_owned()),
            password: decrypt(&item.database_password)?,
            root_password: match item.database_root_password.as_deref() {
                Some(stored) => decrypt(stored)?,
                None => String::new(),
            },
        })
    }

    fn sql_family(&self) -> SqlFamily {
        match self.family {
            Family::Postgres => SqlFamily::Postgres,
            Family::Sql => SqlFamily::Mysql,
        }
    }

    fn env(&self) -> [(&'static str, &str); 1] {
        match self.family {
            Family::Postgres => [("PGPASSWORD", self.password.as_str())],
            Family::Sql => [("MYSQL_PWD", self.root_password.as_str())],
        }
    }

    fn argv(&self, database: &str) -> Vec<String> {
        match self.family {
            Family::Postgres => vec![
                "psql".to_owned(),
                "-X".to_owned(),
                "-q".to_owned(),
                "-v".to_owned(),
                "ON_ERROR_STOP=1".to_owned(),
                "-U".to_owned(),
                self.user.clone(),
                "-d".to_owned(),
                database.to_owned(),
            ],
            Family::Sql => {
                let mut argv = vec![self.client.to_owned(), "-u".to_owned(), "root".to_owned()];
                if self.client == "mysql" {
                    argv.extend(["-h".to_owned(), "127.0.0.1".to_owned()]);
                }
                argv.extend(["-N".to_owned(), "-B".to_owned(), format!("--database={database}")]);
                argv
            }
        }
    }

    /// Run the client with the statement script on its standard input,
    /// under the outer timeout that backs the server statement timeout.
    async fn script(&self, database: &str, script: &str) -> ExecOutcome {
        let mut argv = self.argv(database);
        // The MySQL client is asked without -N here: a read needs its
        // header row, and a write still ends on its ROW_COUNT() line.
        if self.family == Family::Sql {
            argv.retain(|part| part != "-N");
        }
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let env = self.env();
        let run =
            self.ctx.docker().exec_with_stdin(&self.container, &refs, &env, script.as_bytes());
        match tokio::time::timeout(Duration::from_secs(20), run).await {
            Ok(Ok(output)) => ExecOutcome::Done(output),
            Ok(Err(error)) => {
                tracing::warn!(container = %self.container, error = %error, "the data editor client failed");
                ExecOutcome::Done(ExecResult {
                    stdout: String::new(),
                    stderr: "the database client could not run".to_owned(),
                    exit_code: -1,
                })
            }
            Err(_) => ExecOutcome::Timeout,
        }
    }

    /// Ask one metadata query and return its output lines. The queries
    /// carry table names, never a password, so a failure may repeat what
    /// the server answered, cut short.
    async fn lines(&self, database: &str, query: &str) -> Result<Vec<String>, ApiError> {
        let mut argv = self.argv(database);
        match self.family {
            Family::Postgres => {
                argv.extend(["-At".to_owned(), "-F".to_owned(), "\t".to_owned(), "-c".to_owned()]);
            }
            Family::Sql => argv.push("-e".to_owned()),
        }
        argv.push(query.to_owned());
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let env = self.env();
        let run = self.ctx.docker().exec_output(&self.container, &refs, &env);
        let output = match tokio::time::timeout(Duration::from_secs(20), run).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => return Err(ApiError::from(error)),
            Err(_) => {
                return Err(ApiError::Upstream(format!(
                    "the server of container {} did not answer within the timeout",
                    self.container
                )));
            }
        };
        if output.exit_code != 0 {
            let detail: String = output.stderr.chars().take(300).collect();
            return Err(ApiError::Upstream(format!(
                "the server of container {} could not be asked (exit code {}): {}",
                self.container,
                output.exit_code,
                detail.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| line.trim_end_matches('\r').to_owned())
            .filter(|line| !line.trim().is_empty())
            .collect())
    }
}

/// The database of a request: the one the row names, or the maintenance
/// database of the family when the row keeps none.
fn default_database(family: Family, item: &DatabaseRecord) -> String {
    match &item.database_name {
        Some(name) if !name.is_empty() => name.clone(),
        _ => match family {
            Family::Postgres => "postgres".to_owned(),
            Family::Sql => "mysql".to_owned(),
        },
    }
}

fn checked_database(
    family: Family,
    item: &DatabaseRecord,
    requested: Option<&str>,
) -> Result<String, ApiError> {
    match requested {
        Some(name) if !name.trim().is_empty() => {
            let name = name.trim();
            if is_plain_identifier(name) {
                Ok(name.to_owned())
            } else {
                Err(ApiError::BadRequest(format!(
                    "database {name:?} is not a plain name (a letter or underscore, then letters, digits and underscores)"
                )))
            }
        }
        _ => Ok(default_database(family, item)),
    }
}

fn checked_schema(family: Family, requested: Option<&str>) -> Result<String, ApiError> {
    let schema = requested.map(str::trim).filter(|name| !name.is_empty()).unwrap_or("public");
    if family == Family::Postgres && !is_plain_identifier(schema) {
        return Err(ApiError::BadRequest(format!("schema {schema:?} is not a plain name")));
    }
    Ok(schema.to_owned())
}

/// A JSON cell as the text a row edit writes.
fn cell_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Bool(flag) => Some(flag.to_string()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        other => Some(other.to_string()),
    }
}

#[derive(Debug, Deserialize)]
pub struct DatabaseParam {
    pub database: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TableParam {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowEditRequest {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: String,
    #[serde(default)]
    pub primary_key: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub changes: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub values: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunQueryRequest {
    pub database: Option<String>,
    pub sql: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TableResponse {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub truncated: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SchemaTable {
    pub schema: String,
    pub table: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ColumnResponse {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct QueryResponse {
    pub access: &'static str,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub truncated: bool,
    pub rows_affected: Option<i64>,
    pub duration_ms: i64,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct QueryLogEntry {
    pub id: String,
    pub engine: String,
    pub database_name: Option<String>,
    pub kind: String,
    pub command: String,
    pub access: String,
    pub status: String,
    pub rows_returned: Option<i32>,
    pub rows_affected: Option<i32>,
    pub duration_ms: i32,
    pub created_at: String,
}

/// The routes of the SQL data editor, beside every engine's own.
pub fn routes<S: EngineStore>() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/{id}/browser/schemas", get(list_schemas::<S>))
        .route("/{id}/browser/table", get(table_structure::<S>))
        .route("/{id}/browser/rows", get(table_rows::<S>))
        .route("/{id}/browser/rows/update", post(update_row::<S>))
        .route("/{id}/browser/rows/insert", post(insert_row::<S>))
        .route("/{id}/browser/rows/delete", post(delete_row::<S>))
        .route("/{id}/browser/query", post(run_query::<S>))
        .route("/{id}/browser/query-log", get(query_log::<S>))
}

fn log_base(engine: Engine, item: &DatabaseRecord, database: &str, user_id: &str) -> LogInput {
    LogInput {
        engine: engine.slug().to_owned(),
        resource_type: resource_type(engine).to_string(),
        resource_id: item.id.clone(),
        database_name: Some(database.to_owned()),
        user_id: user_id.to_owned(),
        kind: "sql".to_owned(),
        command: String::new(),
        access: String::new(),
        status: String::new(),
        rows_returned: None,
        rows_affected: None,
        duration_ms: 0,
    }
}

async fn open_editor<S: EngineStore>(
    auth: &AuthUser,
    state: &AppState,
    id: &str,
    action: Action,
) -> Result<(Engine, DatabaseRecord, SqlClient), ApiError> {
    let engine = S::ENGINE;
    auth.require_permission(action, resource_type(engine))?;
    let item = load_for::<S>(auth, &state.db, id, action).await?;
    let client = SqlClient::open(state, engine, &item).await?;
    Ok((engine, item, client))
}

/// GET /{engine}/{id}/browser/schemas: every schema and table of the
/// default (or named) database.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/browser/schemas",
    params(("id" = String, Path)),
    operation_id = "db_browser_list_schemas",
    tag = "database",
    responses((status = OK, body = Vec<SchemaTable>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_schemas<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<DatabaseParam>,
) -> Result<Json<Vec<SchemaTable>>, ApiError> {
    let (engine, item, client) = open_editor::<S>(&auth, &state, &id, Action::Read).await?;
    let family = client.family;
    let database = checked_database(family, &item, params.database.as_deref())?;
    let started = Instant::now();
    let query = match family {
        Family::Postgres => "SELECT n.nspname, c.relname FROM pg_class c JOIN pg_namespace n ON \
             n.oid = c.relnamespace WHERE c.relkind IN ('r', 'p', 'v', 'm') AND n.nspname NOT IN \
             ('pg_catalog', 'information_schema') ORDER BY 1, 2"
            .to_owned(),
        Family::Sql => "SELECT table_schema, table_name FROM information_schema.tables WHERE \
             table_type = 'BASE TABLE' AND table_schema NOT IN ('information_schema', 'mysql', \
             'performance_schema', 'sys') ORDER BY 1, 2"
            .to_owned(),
    };
    let lines = client.lines(&database, &query).await?;
    let mut tables = Vec::new();
    for line in &lines {
        let mut parts = line.splitn(2, '\t');
        if let (Some(schema), Some(table)) = (parts.next(), parts.next())
            && !schema.is_empty()
            && !table.is_empty()
        {
            tables.push(SchemaTable { schema: schema.to_owned(), table: table.to_owned() });
        }
    }
    let mut entry = log_base(engine, &item, &database, &auth.user_id());
    entry.command = query;
    "read".clone_into(&mut entry.access);
    "success".clone_into(&mut entry.status);
    entry.duration_ms = duration_ms(started);
    log_query(&state, entry).await?;
    Ok(Json(tables))
}

fn duration_ms(started: Instant) -> i32 {
    let millis = started.elapsed().as_millis();
    i32::try_from(millis).unwrap_or(i32::MAX)
}

/// GET /{engine}/{id}/browser/table: the structure of one table.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/browser/table",
    params(("id" = String, Path)),
    operation_id = "db_browser_table_structure",
    tag = "database",
    responses((status = OK, body = Vec<ColumnResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn table_structure<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<TableParam>,
) -> Result<Json<Vec<ColumnResponse>>, ApiError> {
    let (engine, item, client) = open_editor::<S>(&auth, &state, &id, Action::Read).await?;
    let family = client.family;
    let database = checked_database(family, &item, params.database.as_deref())?;
    let _ = checked_schema(family, params.schema.as_deref())?;
    let table = params
        .table
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| ApiError::BadRequest("table is required".to_owned()))?;
    if !is_plain_identifier(table) {
        return Err(ApiError::BadRequest(format!("table {table:?} is not a plain name")));
    }
    let started = Instant::now();
    let query = match family {
        Family::Postgres => format!(
            "SELECT column_name, data_type, is_nullable, coalesce(column_default, '') \
                 FROM information_schema.columns WHERE table_name = {} AND table_schema NOT IN ('pg_catalog', 'information_schema') \
                 ORDER BY ordinal_position",
            literal(family, table)
        ),
        Family::Sql => format!(
            "SELECT column_name, data_type, is_nullable, coalesce(column_default, '') \
                 FROM information_schema.columns WHERE table_schema = {} AND table_name = {} \
                 ORDER BY ordinal_position",
            literal(family, &database),
            literal(family, table)
        ),
    };
    let lines = client.lines(&database, &query).await?;
    let mut columns = Vec::new();
    for line in &lines {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 4 {
            columns.push(ColumnResponse {
                name: parts[0].to_owned(),
                data_type: parts[1].to_owned(),
                nullable: matches!(parts[2].trim(), "YES" | "yes" | "true"),
                default: (!parts[3].is_empty()).then(|| parts[3].to_owned()),
            });
        }
    }
    let mut entry = log_base(engine, &item, &database, &auth.user_id());
    entry.command = query;
    "read".clone_into(&mut entry.access);
    "success".clone_into(&mut entry.status);
    entry.duration_ms = duration_ms(started);
    log_query(&state, entry).await?;
    Ok(Json(columns))
}

/// The one-statement rule of the runner: a trailing semicolon is fine, a
/// second statement is refused, so the timeout and the cap always belong
/// to the statement that ran.
fn check_one_statement(sql: &str) -> Result<String, ApiError> {
    let mut in_literal = false;
    let mut chars = sql.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_literal {
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                } else {
                    in_literal = false;
                }
            }
            continue;
        }
        match ch {
            '\'' => in_literal = true,
            ';' => {
                let rest: String = chars.collect();
                if rest.trim().trim_end_matches(';').trim().is_empty() {
                    return Ok(sql.trim().trim_end_matches(';').trim().to_owned());
                }
                return Err(ApiError::BadRequest("run one statement at a time".to_owned()));
            }
            _ => {}
        }
    }
    Ok(sql.trim().to_owned())
}

/// Whether a failing command failed because the server's own 15-second
/// statement timeout fired (PostgreSQL SQLSTATE 57014 / MySQL 3024).
fn timed_out_output(output: &ExecResult) -> bool {
    let text = format!("{} {}", output.stdout, output.stderr).to_ascii_lowercase();
    text.contains("statement timeout")
        || text.contains("maximum statement execution time")
        || text.contains("maximum execution time exceeded")
        || text.contains("query execution was interrupted")
}

/// Run a read through the client of its family and parse the printed
/// table: CSV for PostgreSQL, batch TSV for MySQL, one row past the cap.
async fn run_read(
    client: &SqlClient,
    database: &str,
    sql: &str,
) -> Result<PrintedTable, ExecOutcome> {
    let script = match client.family {
        Family::Postgres => format!(
            "SET statement_timeout = '15s';\n\\copy (SELECT * FROM ({sql}) AS ox_peek LIMIT {}) \
             TO STDOUT WITH (FORMAT csv, HEADER true)\n",
            ROW_CAP + 1
        ),
        Family::Sql => format!(
            "SET SESSION MAX_EXECUTION_TIME = 15000;\nSELECT * FROM ({sql}) AS ox_peek LIMIT {};\n",
            ROW_CAP + 1
        ),
    };
    match client.script(database, &script).await {
        ExecOutcome::Timeout => Err(ExecOutcome::Timeout),
        ExecOutcome::Done(output) => {
            if output.exit_code != 0 {
                if timed_out_output(&output) {
                    return Err(ExecOutcome::Timeout);
                }
                return Err(ExecOutcome::Done(output));
            }
            let text = output.stdout;
            Ok(match client.family {
                Family::Postgres => parse_csv_table(&text, ROW_CAP),
                Family::Sql => parse_tsv_table(&text, "NULL", ROW_CAP),
            })
        }
    }
}

/// Run a write and read back how many rows it touched: the command tag for
/// PostgreSQL, ROW_COUNT for MySQL and MariaDB.
async fn run_write(
    client: &SqlClient,
    database: &str,
    sql: &str,
) -> Result<Option<i64>, ExecOutcome> {
    let script = match client.family {
        Family::Postgres => format!("SET statement_timeout = '15s';\n{sql};\n"),
        Family::Sql => {
            format!("SET SESSION MAX_EXECUTION_TIME = 15000;\n{sql};\nSELECT ROW_COUNT();\n")
        }
    };
    match client.script(database, &script).await {
        ExecOutcome::Timeout => Err(ExecOutcome::Timeout),
        ExecOutcome::Done(output) => {
            if output.exit_code != 0 {
                if timed_out_output(&output) {
                    return Err(ExecOutcome::Timeout);
                }
                return Err(ExecOutcome::Done(output));
            }
            let text = output.stdout;
            Ok(match client.family {
                Family::Postgres => affected_from_tag(&text),
                Family::Sql => text
                    .lines()
                    .rfind(|line| !line.trim().is_empty())
                    .and_then(|line| line.trim().parse::<i64>().ok()),
            })
        }
    }
}

fn affected_from_tag(output: &str) -> Option<i64> {
    for line in output.lines().rev() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if matches!(words.first(), Some(&"INSERT" | &"UPDATE" | &"DELETE" | &"MERGE" | &"SELECT"))
            && let Some(last) = words.last()
            && let Ok(count) = last.parse::<i64>()
        {
            return Some(count);
        }
    }
    None
}

/// GET /{engine}/{id}/browser/rows: one page of a table, at most the cap.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/browser/rows",
    params(("id" = String, Path)),
    operation_id = "db_browser_table_rows",
    tag = "database",
    responses((status = OK, body = TableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn table_rows<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<TableParam>,
) -> Result<Json<TableResponse>, ApiError> {
    let (engine, item, client) = open_editor::<S>(&auth, &state, &id, Action::Read).await?;
    let family = client.family;
    let database = checked_database(family, &item, params.database.as_deref())?;
    let schema = checked_schema(family, params.schema.as_deref())?;
    let table = params
        .table
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| ApiError::BadRequest("table is required".to_owned()))?;
    if !is_plain_identifier(table) {
        return Err(ApiError::BadRequest(format!("table {table:?} is not a plain name")));
    }
    let qualified = match family {
        Family::Postgres => SqlFamily::Postgres.quote_qualified(&[&schema, table]),
        Family::Sql => SqlFamily::Mysql.quote_identifier(table),
    };
    let sql = format!("SELECT * FROM {qualified} LIMIT {}", ROW_CAP + 1);
    let started = Instant::now();
    let table_data =
        finish_read(&state, &client, &item, engine, &database, &auth, &sql, started).await?;
    Ok(Json(TableResponse {
        columns: table_data.columns,
        rows: table_data.rows,
        truncated: table_data.truncated,
    }))
}

#[allow(clippy::too_many_arguments)]
async fn finish_read(
    state: &AppState,
    client: &SqlClient,
    item: &DatabaseRecord,
    engine: Engine,
    database: &str,
    auth: &AuthUser,
    sql: &str,
    started: Instant,
) -> Result<PrintedTable, ApiError> {
    match run_read(client, database, sql).await {
        Ok(table) => {
            let mut entry = log_base(engine, item, database, &auth.user_id());
            entry.command = sql.to_owned();
            "read".clone_into(&mut entry.access);
            "success".clone_into(&mut entry.status);
            entry.rows_returned = Some(i32::try_from(table.rows.len()).unwrap_or(i32::MAX));
            entry.duration_ms = duration_ms(started);
            log_query(state, entry).await?;
            Ok(table)
        }
        Err(ExecOutcome::Timeout) => {
            log_outcome(state, engine, item, database, auth, sql, "read", "timeout", started).await;
            Err(ApiError::Upstream(
                "the query exceeded the 15-second timeout and was stopped".to_owned(),
            ))
        }
        Err(ExecOutcome::Done(output)) => {
            log_outcome(state, engine, item, database, auth, sql, "read", "error", started).await;
            let detail: String = output.stderr.chars().take(300).collect();
            Err(ApiError::Upstream(format!(
                "the server refused the query (exit code {}): {}",
                output.exit_code,
                detail.trim()
            )))
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn log_outcome(
    state: &AppState,
    engine: Engine,
    item: &DatabaseRecord,
    database: &str,
    auth: &AuthUser,
    command: &str,
    access: &str,
    status: &str,
    started: Instant,
) {
    let entry = LogInput {
        engine: engine.slug().to_owned(),
        resource_type: resource_type(engine).to_string(),
        resource_id: item.id.clone(),
        database_name: Some(database.to_owned()),
        user_id: auth.user_id(),
        kind: "sql".to_owned(),
        command: command.to_owned(),
        access: access.to_owned(),
        status: status.to_owned(),
        rows_returned: None,
        rows_affected: None,
        duration_ms: duration_ms(started),
    };
    if let Err(error) = log_query(state, entry).await {
        tracing::warn!(error = ?error, "the query log could not be written");
    }
}

fn pairs_of(map: &serde_json::Map<String, serde_json::Value>) -> Vec<(String, Option<String>)> {
    map.iter().map(|(key, value)| (key.clone(), cell_text(value))).collect()
}

fn ref_pairs(pairs: &[(String, Option<String>)]) -> Vec<(&str, Option<&str>)> {
    pairs.iter().map(|(key, value)| (key.as_str(), value.as_deref())).collect()
}

/// Run one built write (a row edit), log it, and answer its row count.
#[allow(clippy::too_many_arguments)]
async fn finish_write(
    state: &AppState,
    client: &SqlClient,
    item: &DatabaseRecord,
    engine: Engine,
    database: &str,
    auth: &AuthUser,
    sql: &str,
    started: Instant,
) -> Result<Option<i64>, ApiError> {
    match run_write(client, database, sql).await {
        Ok(affected) => {
            let entry = LogInput {
                engine: engine.slug().to_owned(),
                resource_type: resource_type(engine).to_string(),
                resource_id: item.id.clone(),
                database_name: Some(database.to_owned()),
                user_id: auth.user_id(),
                kind: "sql".to_owned(),
                command: sql.to_owned(),
                access: "write".to_owned(),
                status: "success".to_owned(),
                rows_returned: None,
                rows_affected: affected.and_then(|n| i32::try_from(n).ok()),
                duration_ms: duration_ms(started),
            };
            log_query(state, entry).await?;
            Ok(affected)
        }
        Err(ExecOutcome::Timeout) => {
            log_outcome(state, engine, item, database, auth, sql, "write", "timeout", started)
                .await;
            Err(ApiError::Upstream(
                "the statement exceeded the 15-second timeout and was stopped".to_owned(),
            ))
        }
        Err(ExecOutcome::Done(_output)) => {
            // What the server answered a write is not repeated: it can hold
            // the statement, literals and all.
            log_outcome(state, engine, item, database, auth, sql, "write", "error", started).await;
            Err(ApiError::Upstream(
                "the server refused the statement; the refusal is in the database log".to_owned(),
            ))
        }
    }
}

/// POST /{engine}/{id}/browser/rows/update: change the row the primary key
/// names. Needs update (editor) access.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/browser/rows/update",
    params(("id" = String, Path)),
    operation_id = "db_browser_update_row",
    tag = "database",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_row<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RowEditRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (engine, item, client) = open_editor::<S>(&auth, &state, &id, Action::Update).await?;
    let family = client.family;
    let database = checked_database(family, &item, body.database.as_deref())?;
    let schema = checked_schema(family, body.schema.as_deref())?;
    if !is_plain_identifier(&body.table) {
        return Err(ApiError::BadRequest(format!("table {:?} is not a plain name", body.table)));
    }
    let sql_family = client.sql_family();
    let table_parts: Vec<&str> = match family {
        Family::Postgres => vec![schema.as_str(), body.table.as_str()],
        Family::Sql => vec![body.table.as_str()],
    };
    let pk = pairs_of(&body.primary_key);
    let changes = pairs_of(&body.changes);
    let sql = build_row_update(sql_family, &table_parts, &ref_pairs(&pk), &ref_pairs(&changes))
        .map_err(ApiError::BadRequest)?;
    let started = Instant::now();
    let affected =
        finish_write(&state, &client, &item, engine, &database, &auth, &sql, started).await?;
    Ok(Json(serde_json::json!({ "rows_affected": affected, "duration_ms": duration_ms(started) })))
}

/// POST /{engine}/{id}/browser/rows/insert: add one row.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/browser/rows/insert",
    params(("id" = String, Path)),
    operation_id = "db_browser_insert_row",
    tag = "database",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn insert_row<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RowEditRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (engine, item, client) = open_editor::<S>(&auth, &state, &id, Action::Update).await?;
    let family = client.family;
    let database = checked_database(family, &item, body.database.as_deref())?;
    let schema = checked_schema(family, body.schema.as_deref())?;
    if !is_plain_identifier(&body.table) {
        return Err(ApiError::BadRequest(format!("table {:?} is not a plain name", body.table)));
    }
    let sql_family = client.sql_family();
    let table_parts: Vec<&str> = match family {
        Family::Postgres => vec![schema.as_str(), body.table.as_str()],
        Family::Sql => vec![body.table.as_str()],
    };
    let values = pairs_of(&body.values);
    let sql = build_row_insert(sql_family, &table_parts, &ref_pairs(&values))
        .map_err(ApiError::BadRequest)?;
    let started = Instant::now();
    let affected =
        finish_write(&state, &client, &item, engine, &database, &auth, &sql, started).await?;
    Ok(Json(serde_json::json!({ "rows_affected": affected, "duration_ms": duration_ms(started) })))
}

/// POST /{engine}/{id}/browser/rows/delete: delete the row the primary key
/// names.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/browser/rows/delete",
    params(("id" = String, Path)),
    operation_id = "db_browser_delete_row",
    tag = "database",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_row<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RowEditRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (engine, item, client) = open_editor::<S>(&auth, &state, &id, Action::Update).await?;
    let family = client.family;
    let database = checked_database(family, &item, body.database.as_deref())?;
    let schema = checked_schema(family, body.schema.as_deref())?;
    if !is_plain_identifier(&body.table) {
        return Err(ApiError::BadRequest(format!("table {:?} is not a plain name", body.table)));
    }
    let sql_family = client.sql_family();
    let qualified = match family {
        Family::Postgres => sql_family.quote_qualified(&[&schema, &body.table]),
        Family::Sql => sql_family.quote_identifier(&body.table),
    };
    let pk = pairs_of(&body.primary_key);
    if pk.is_empty() {
        return Err(ApiError::BadRequest(
            "a delete names the primary key of the row it removes".to_owned(),
        ));
    }
    let mut wheres = Vec::new();
    for (column, value) in &pk {
        if !is_plain_identifier(column) {
            return Err(ApiError::BadRequest(format!("column {column:?} is not a plain name")));
        }
        let literal = match value {
            None => "NULL".to_owned(),
            Some(text) => sql_family.literal(text),
        };
        wheres.push(format!("{} = {literal}", sql_family.quote_identifier(column)));
    }
    let sql = format!("DELETE FROM {qualified} WHERE {}", wheres.join(" AND "));
    let started = Instant::now();
    let affected =
        finish_write(&state, &client, &item, engine, &database, &auth, &sql, started).await?;
    Ok(Json(serde_json::json!({ "rows_affected": affected, "duration_ms": duration_ms(started) })))
}

/// POST /{engine}/{id}/browser/query: run one statement with the timeout
/// and the row cap. A read needs read access; a write needs update.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/browser/query",
    params(("id" = String, Path)),
    operation_id = "db_browser_run_query",
    tag = "database",
    request_body = Object,
    responses((status = OK, body = QueryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_query<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RunQueryRequest>,
) -> Result<Json<QueryResponse>, ApiError> {
    let engine = S::ENGINE;
    let sql = body.sql.trim();
    if sql.is_empty() || sql.chars().count() > 100_000 {
        return Err(ApiError::BadRequest("sql is between 1 and 100000 characters".to_owned()));
    }
    let writes = sql_writes(sql);
    let needed = if writes { Action::Update } else { Action::Read };
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let database = {
        let family = Family::of(engine)?;
        checked_database(family, &item, body.database.as_deref())?
    };
    if let Err(error) = auth
        .require_permission(needed, resource_type(engine))
        .and_then(|()| auth.require_environment_access(&item.environment_id, needed))
    {
        log_outcome(
            &state,
            engine,
            &item,
            &database,
            &auth,
            sql,
            if writes { "write" } else { "read" },
            "denied",
            Instant::now(),
        )
        .await;
        return Err(error);
    }
    let client = SqlClient::open(&state, engine, &item).await?;
    let statement = check_one_statement(sql)?;
    let started = Instant::now();
    if writes {
        let affected =
            finish_write(&state, &client, &item, engine, &database, &auth, &statement, started)
                .await?;
        Ok(Json(QueryResponse {
            access: "write",
            columns: Vec::new(),
            rows: Vec::new(),
            truncated: false,
            rows_affected: affected,
            duration_ms: i64::from(duration_ms(started)),
        }))
    } else {
        let table =
            finish_read(&state, &client, &item, engine, &database, &auth, &statement, started)
                .await?;
        Ok(Json(QueryResponse {
            access: "read",
            columns: table.columns,
            rows: table.rows,
            truncated: table.truncated,
            rows_affected: None,
            duration_ms: i64::from(duration_ms(started)),
        }))
    }
}

/// GET /{engine}/{id}/browser/query-log: the latest runs against one
/// database, newest first.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/browser/query-log",
    params(("id" = String, Path)),
    operation_id = "db_browser_query_log",
    tag = "database",
    responses((status = OK, body = Vec<QueryLogEntry>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn query_log<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<QueryLogEntry>>, ApiError> {
    let engine = S::ENGINE;
    auth.require_permission(Action::Read, resource_type(engine))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let rows = db_query_log::Entity::find()
        .filter(db_query_log::Column::ResourceId.eq(item.id.clone()))
        .order_by_desc(db_query_log::Column::CreatedAt)
        .all(&state.db)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let mut entries: Vec<QueryLogEntry> = rows
        .into_iter()
        .take(100)
        .map(|row| QueryLogEntry {
            id: row.id,
            engine: row.engine,
            database_name: row.database_name,
            kind: row.kind,
            command: row.command,
            access: row.access,
            status: row.status,
            rows_returned: row.rows_returned,
            rows_affected: row.rows_affected,
            duration_ms: row.duration_ms,
            created_at: row.created_at.to_string(),
        })
        .collect();
    entries.truncate(100);
    Ok(Json(entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_statement_rule() {
        assert_eq!(check_one_statement("SELECT 1;").unwrap(), "SELECT 1");
        assert_eq!(check_one_statement("SELECT ';'").unwrap(), "SELECT ';'");
        assert!(check_one_statement("SELECT 1; SELECT 2").is_err());
    }

    #[test]
    fn affected_counts_come_from_the_tag() {
        assert_eq!(affected_from_tag("INSERT 0 1\n"), Some(1));
        assert_eq!(affected_from_tag("UPDATE 42\n"), Some(42));
        assert_eq!(affected_from_tag("CREATE TABLE\n"), None);
    }
}
