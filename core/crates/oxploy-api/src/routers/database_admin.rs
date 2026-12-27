//! What a database server holds inside it: logical databases, users and their privileges
//! (P07.S07, DBS-030).
//!
//! The statements run in the running container of the database: as the superuser of the row for
//! PostgreSQL, and as `root` over the Unix socket for MySQL and MariaDB. A name is a plain
//! identifier and is quoted again for the server. A password reaches the server on the standard
//! input of its client, so it is on no command line, and what the server answers a statement is
//! never repeated, because it can hold the statement.
//!
//! A role of PostgreSQL may connect to any database of its cluster unless the cluster says
//! otherwise, so every other database is closed to `PUBLIC` when a user is made or granted on
//! one: the user then reaches that database alone.
//!
//! PostgreSQL keeps what its statements cost in `pg_stat_statements` when that extension is on
//! (DBS-034): the top queries of the database are read from it, and the answer says how to turn
//! it on when it is not.

#![allow(missing_docs)]

use std::collections::BTreeSet;

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
    routing::{get, post},
};
use garde::Validate;
use oxploy_domain::permissions::Action;
use oxploy_infra::databases::{DatabaseRecord, Engine, EngineStore, sql_account, sql_literal};
use oxploy_infra::docker::ExecOutput;
use oxploy_infra::server::ServerContext;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::database::{load_for, resource_type};

/// Which server writes the statements: PostgreSQL, or MySQL and MariaDB, which share a grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    Postgres,
    Sql,
}

impl Family {
    /// The family of `engine`, or why there is nothing in it to administer.
    pub(crate) fn of(engine: Engine) -> Result<Self, ApiError> {
        match engine {
            Engine::Postgres | Engine::Postgis | Engine::Timescaledb => Ok(Self::Postgres),
            Engine::Mysql | Engine::Mariadb => Ok(Self::Sql),
            other => Err(ApiError::BadRequest(format!(
                "{} keeps no logical databases or users to create, list or drop: only PostgreSQL, \
                 PostGIS, TimescaleDB, MySQL and MariaDB do",
                other.label()
            ))),
        }
    }

    /// The database a statement about the server connects to, which is always there.
    fn maintenance(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Postgres => "postgres",
            Self::Sql => "mysql",
        }
        .into()
    }

    /// `name` as a quoted identifier.
    fn quote(self, name: &str) -> String {
        match self {
            Self::Postgres => format!("\"{}\"", name.replace('"', "\"\"")),
            Self::Sql => format!("`{}`", name.replace('`', "``")),
        }
    }

    /// The user `name` as MySQL and MariaDB name one, from any host, as the image makes the
    /// application user.
    fn account(name: &str) -> String {
        sql_account(name)
    }
}

/// Whether `name` is an identifier these servers take as it is: a letter or an underscore, then
/// letters, digits and underscores.
pub(crate) fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Refuse a name that is not a plain identifier.
pub(crate) fn check_identifier(field: &str, name: &str) -> Result<(), ApiError> {
    if is_identifier(name) {
        return Ok(());
    }
    Err(super::field_validation_error(
        field,
        format!(
            "{name:?} is not a name these servers take as it is: a letter or an underscore, then \
             letters, digits and underscores"
        ),
    ))
}

/// `text` as a string literal of the server, quotes included. PostgreSQL reads a backslash as it
/// is; MySQL and MariaDB read it as the start of an escape, so it is doubled for them.
pub(super) fn literal(family: Family, text: &str) -> String {
    match family {
        Family::Postgres => format!("'{}'", text.replace('\'', "''")),
        Family::Sql => sql_literal(text),
    }
}

/// What a user may do in one database. Each level holds the ones below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivilegeLevel {
    /// Read the rows.
    Read,
    /// Read, and change the rows.
    Write,
    /// Write, and make tables.
    Ddl,
    /// Everything in the database.
    All,
}

/// A statement of the server and the database it connects to.
struct Statement {
    database: std::borrow::Cow<'static, str>,
    sql: String,
}

/// The statements that make the logical database `name`.
fn create_database_statements(family: Family, name: &str, owner: &str) -> Vec<Statement> {
    let name = family.quote(name);
    let database = family.maintenance();
    match family {
        // Closed to PUBLIC from the first moment: a user reaches it when it is granted on it.
        Family::Postgres => vec![
            Statement {
                database: database.clone(),
                sql: format!("CREATE DATABASE {name} OWNER {}", family.quote(owner)),
            },
            Statement { database, sql: format!("REVOKE ALL ON DATABASE {name} FROM PUBLIC") },
        ],
        Family::Sql => vec![Statement {
            database,
            sql: format!("CREATE DATABASE {name} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"),
        }],
    }
}

/// The statements that drop the logical database `name`.
fn drop_database_statements(family: Family, name: &str) -> Vec<Statement> {
    let quoted = family.quote(name);
    let database = family.maintenance();
    match family {
        // FORCE ends the sessions on it and drops it in one statement: ending them
        // first and dropping after races the terminations still in flight.
        Family::Postgres => {
            vec![Statement { database, sql: format!("DROP DATABASE {quoted} WITH (FORCE)") }]
        }
        Family::Sql => vec![Statement { database, sql: format!("DROP DATABASE {quoted}") }],
    }
}

/// The statements that make the user `name` with `password`.
fn create_user_statements(family: Family, name: &str, password: &str) -> Statement {
    Statement {
        database: family.maintenance(),
        sql: match family {
            Family::Postgres => {
                format!(
                    "CREATE ROLE {} LOGIN PASSWORD {}",
                    family.quote(name),
                    literal(family, password)
                )
            }
            Family::Sql => {
                format!(
                    "CREATE USER {} IDENTIFIED BY {}",
                    Family::account(name),
                    literal(family, password)
                )
            }
        },
    }
}

/// The statements that drop the user `name`.
fn drop_user_statements(family: Family, name: &str) -> Statement {
    Statement {
        database: family.maintenance(),
        sql: match family {
            Family::Postgres => format!("DROP ROLE {}", family.quote(name)),
            Family::Sql => format!("DROP USER {}", Family::account(name)),
        },
    }
}

/// The statements that let the user `name` do what `level` says in the database `database`.
fn grants_statements(
    family: Family,
    name: &str,
    database: &str,
    level: PrivilegeLevel,
) -> Vec<Statement> {
    let maintenance = family.maintenance();
    let quoted_database = family.quote(database);
    match family {
        Family::Postgres => {
            let name = family.quote(name);
            // Tables that are made later are granted the same, by the roles that make them.
            let (tables, sequences, schema) = match level {
                PrivilegeLevel::Read => ("SELECT", "SELECT", "USAGE"),
                PrivilegeLevel::Write => ("SELECT, INSERT, UPDATE, DELETE", "USAGE", "USAGE"),
                PrivilegeLevel::Ddl => ("SELECT, INSERT, UPDATE, DELETE", "USAGE", "USAGE, CREATE"),
                PrivilegeLevel::All => ("ALL", "ALL", "ALL"),
            };
            let mut in_database = format!(
                "BEGIN;\nGRANT {schema} ON SCHEMA public TO {name};\nGRANT {tables} ON ALL TABLES IN \
                 SCHEMA public TO {name};\nGRANT {sequences} ON ALL SEQUENCES IN SCHEMA public TO \
                 {name};\nALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT {tables} ON TABLES TO \
                 {name};\nALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT {sequences} ON SEQUENCES \
                 TO {name};\n"
            );
            if level == PrivilegeLevel::All {
                // What a user with everything may do to the functions as well.
                in_database.push_str(
                    format!(
                        "GRANT ALL ON ALL FUNCTIONS IN SCHEMA public TO {name};\nALTER DEFAULT \
                         PRIVILEGES IN SCHEMA public GRANT ALL ON FUNCTIONS TO {name};\n"
                    )
                    .as_str(),
                );
            }
            in_database.push_str("COMMIT;");
            vec![
                Statement {
                    database: maintenance,
                    sql: format!(
                        "GRANT {} ON DATABASE {quoted_database} TO {name}",
                        if level == PrivilegeLevel::All { "ALL PRIVILEGES" } else { "CONNECT" }
                    ),
                },
                Statement { database: database.to_owned().into(), sql: in_database },
            ]
        }
        Family::Sql => {
            let privileges = match level {
                PrivilegeLevel::Read => "SELECT",
                PrivilegeLevel::Write => "SELECT, INSERT, UPDATE, DELETE",
                PrivilegeLevel::Ddl => {
                    "SELECT, INSERT, UPDATE, DELETE, CREATE, DROP, ALTER, INDEX, REFERENCES, \
                     CREATE VIEW, CREATE TEMPORARY TABLES, LOCK TABLES, TRIGGER"
                }
                PrivilegeLevel::All => "ALL PRIVILEGES",
            };
            vec![Statement {
                database: maintenance,
                sql: format!(
                    "GRANT {privileges} ON {quoted_database}.* TO {}",
                    Family::account(name)
                ),
            }]
        }
    }
}

/// The statements that close every database of `others` to `PUBLIC`, so that a role reaches
/// what it was granted on alone. MySQL and MariaDB need none: a user with privileges on one
/// database sees that one.
fn close_to_public(family: Family, others: &[String]) -> Vec<Statement> {
    if family != Family::Postgres {
        return Vec::new();
    }
    others
        .iter()
        .map(|other| Statement {
            database: family.maintenance(),
            sql: format!("REVOKE ALL ON DATABASE {} FROM PUBLIC", family.quote(other)),
        })
        .collect()
}

/// The running container of a database, as its statements are run in it.
struct Admin {
    ctx: ServerContext,
    container: String,
    family: Family,
    client: &'static str,
    user: String,
    password: String,
    root_password: String,
}

impl Admin {
    /// The container of `item`, with the credentials of its row read here.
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
            ctx: ServerContext::resolve(&state.db, item.server_id.as_deref()).await?,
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

    /// The environment the client reads its password from, so that it is on no command line.
    fn env(&self) -> [(&'static str, &str); 1] {
        match self.family {
            Family::Postgres => [("PGPASSWORD", self.password.as_str())],
            Family::Sql => [("MYSQL_PWD", self.root_password.as_str())],
        }
    }

    /// The client of the family, as the superuser of the row, connected to `database`.
    fn argv(&self, database: &str) -> Vec<String> {
        match self.family {
            Family::Postgres => vec![
                "psql".to_owned(),
                "-X".to_owned(),
                "-v".to_owned(),
                "ON_ERROR_STOP=1".to_owned(),
                "-U".to_owned(),
                self.user.clone(),
                "-d".to_owned(),
                database.to_owned(),
            ],
            Family::Sql => {
                let mut argv = vec![self.client.to_owned(), "-u".to_owned(), "root".to_owned()];
                // MySQL's client does not find the server's socket in the image's container
                // (reached over TCP, as `change-password` does): root over TCP. MariaDB's
                // socket answers.
                if self.client == "mysql" {
                    argv.extend(["-h".to_owned(), "127.0.0.1".to_owned()]);
                }
                argv.extend(["-N".to_owned(), "-B".to_owned(), format!("--database={database}")]);
                argv
            }
        }
    }

    /// Ask a query that prints one row a line. The queries carry no password, so what the server
    /// answers is repeated when they fail.
    async fn lines(&self, database: &str, query: &str) -> Result<Vec<String>, ApiError> {
        let mut argv = self.argv(database);
        match self.family {
            Family::Postgres => argv.extend(["-At".to_owned(), "-c".to_owned()]),
            Family::Sql => argv.push("-e".to_owned()),
        }
        argv.push(query.to_owned());
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let output: ExecOutput =
            self.ctx.docker().exec_output(&self.container, &refs, &self.env()).await?;
        if output.exit_code != 0 {
            return Err(ApiError::Upstream(format!(
                "the server of container '{}' could not be asked (exit code {}): {}",
                self.container,
                output.exit_code,
                output.stderr.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect())
    }

    /// Run the statements, each in the database it names. The client reads them from its
    /// standard input and stops at its first error.
    async fn run(&self, statements: &[Statement]) -> Result<(), ApiError> {
        for statement in statements {
            let argv = self.argv(&statement.database);
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let output = self
                .ctx
                .docker()
                .exec_with_stdin(&self.container, &refs, &self.env(), statement.sql.as_bytes())
                .await?;
            if output.exit_code != 0 {
                // What the server said is not logged and not repeated: it can hold a password.
                tracing::warn!(
                    container = %self.container,
                    family = ?self.family,
                    exit_code = output.exit_code,
                    "a statement of database administration failed in the server"
                );
                return Err(ApiError::Upstream(format!(
                    "a statement failed in the server of container '{}' (exit code {})",
                    self.container, output.exit_code
                )));
            }
        }
        Ok(())
    }

    /// Every logical database of the server, with the name of its owner where it has one.
    async fn databases(&self) -> Result<Vec<LogicalDatabase>, ApiError> {
        let (query, owned) = match self.family {
            Family::Postgres => (
                "SELECT datname || '|' || pg_get_userbyid(datdba) FROM pg_database WHERE NOT \
                 datistemplate ORDER BY datname",
                true,
            ),
            Family::Sql => (
                "SELECT schema_name FROM information_schema.schemata WHERE schema_name NOT IN \
                 ('information_schema', 'performance_schema', 'mysql', 'sys') ORDER BY \
                 schema_name",
                false,
            ),
        };
        Ok(self
            .lines(&self.family.maintenance(), query)
            .await?
            .into_iter()
            .map(|line| {
                let (name, owner) = line.split_once('|').unwrap_or((&line, ""));
                LogicalDatabase {
                    name: name.to_owned(),
                    owner: owned.then(|| owner.to_owned()).filter(|owner| !owner.is_empty()),
                }
            })
            .collect())
    }

    /// The names of the logical databases of the server.
    async fn database_names(&self) -> Result<Vec<String>, ApiError> {
        Ok(self.databases().await?.into_iter().map(|database| database.name).collect())
    }

    /// Every user of the server outside the ones the image made for itself.
    async fn users(&self) -> Result<Vec<LogicalUser>, ApiError> {
        let query = match self.family {
            Family::Postgres => {
                "SELECT rolname FROM pg_roles WHERE rolname NOT LIKE 'pg\\_%' ORDER BY rolname"
            }
            Family::Sql => {
                "SELECT user FROM mysql.user WHERE user NOT IN ('root', 'mysql', 'mariadb.sys', \
                 'mysql.sys', 'mysql.session', 'mysql.infoschema', 'healthcheck') ORDER BY user"
            }
        };
        // MySQL and MariaDB list a user once for each host it may come from.
        let mut seen = BTreeSet::new();
        Ok(self
            .lines(&self.family.maintenance(), query)
            .await?
            .into_iter()
            .filter(|name| seen.insert(name.clone()))
            .map(|name| LogicalUser { name })
            .collect())
    }
}

/// A logical database of the server.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LogicalDatabase {
    pub name: String,
    /// The user that owns it, where the server has owners.
    pub owner: Option<String>,
}

/// A user of the server.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LogicalUser {
    pub name: String,
}

/// The body of `POST /{engine}/{id}/databases`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateDatabaseRequest {
    #[garde(length(min = 1, max = 32))]
    pub name: String,
}

/// The body of `POST /{engine}/{id}/users`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateUserRequest {
    #[garde(length(min = 1, max = 32))]
    pub username: String,
    #[garde(length(min = 1, max = 256))]
    pub password: String,
    /// The one database the user is let into, which has to be there already.
    #[garde(length(min = 1, max = 32))]
    pub database: Option<String>,
    /// What the user may do there; `read` when nothing is sent.
    #[garde(skip)]
    #[serde(default)]
    pub privileges: Vec<PrivilegeLevel>,
}

/// The body of `POST /{engine}/{id}/users/{name}/privileges`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct GrantRequest {
    #[garde(length(min = 1, max = 32))]
    pub database: String,
    /// What the user may do there, from the highest of these down.
    #[garde(skip)]
    pub privileges: Vec<PrivilegeLevel>,
}

/// The body of a drop. It cannot be undone, so the request has to say it means it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DropRequest {
    #[serde(default)]
    pub confirm_drop: bool,
}

/// The right a drop takes, as a delete takes it.
fn confirm(body: DropRequest, what: &str) -> Result<(), ApiError> {
    if body.confirm_drop {
        return Ok(());
    }
    Err(super::field_validation_error(
        "confirm_drop",
        format!(
            "dropping a {what} removes what it holds and cannot be undone; send confirm_drop: true \
             to say you mean it"
        ),
    ))
}

/// The highest of the levels a request sent.
fn highest(privileges: &[PrivilegeLevel]) -> PrivilegeLevel {
    privileges.iter().max().copied().unwrap_or(PrivilegeLevel::Read)
}

/// `GET /{engine}/{id}/databases`: the logical databases of the server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/databases",
    operation_id = "database_admin_list_databases",
    tag = "database_admin",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<LogicalDatabase>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_databases<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<LogicalDatabase>>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    Admin::open(&state, S::ENGINE, &item).await?.databases().await.map(Json)
}

/// `POST /{engine}/{id}/databases`: make a logical database, owned by the user of the row.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/databases",
    operation_id = "database_admin_create_database",
    tag = "database_admin",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = LogicalDatabase)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_database<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateDatabaseRequest>,
) -> Result<Json<LogicalDatabase>, ApiError> {
    auth.require_permission(Action::Create, resource_type(S::ENGINE))?;
    body.validate()?;
    check_identifier("name", &body.name)?;
    let engine = S::ENGINE;
    let family = Family::of(engine)?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Create).await?;
    let admin = Admin::open(&state, engine, &item).await?;
    if admin.database_names().await?.contains(&body.name) {
        return Err(ApiError::Conflict(format!(
            "the database {} is already in this server",
            body.name
        )));
    }
    admin
        .run(&create_database_statements(
            family,
            &body.name,
            item.database_user.as_deref().unwrap_or("postgres"),
        ))
        .await?;
    Ok(Json(LogicalDatabase {
        name: body.name,
        owner: (family == Family::Postgres)
            .then(|| item.database_user.clone().unwrap_or_else(|| "postgres".to_owned())),
    }))
}

/// `POST /{engine}/{id}/databases/{name}/drop`: drop a logical database, once the request says
/// it means it. The database of the row is not dropped here: it goes with the service.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/databases/{name}/drop",
    operation_id = "database_admin_drop_database",
    tag = "database_admin",
    params(("id" = String, Path), ("name" = String, Path)),
    request_body = DropRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn drop_database<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, name)): Path<(String, String)>,
    Json(body): Json<DropRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, resource_type(S::ENGINE))?;
    confirm(body, "database")?;
    check_identifier("name", &name)?;
    let engine = S::ENGINE;
    let family = Family::of(engine)?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Delete).await?;
    let admin = Admin::open(&state, engine, &item).await?;
    let names = admin.database_names().await?;
    if !names.contains(&name) {
        return Err(ApiError::NotFound(format!("the database {name} is not in this server")));
    }
    if item.database_name.as_deref() == Some(name.as_str()) {
        return Err(ApiError::BadRequest(format!(
            "{name} is the database of this service: it goes when the service is deleted"
        )));
    }
    admin.run(&drop_database_statements(family, &name)).await?;
    tracing::info!(container = %item.app_name, engine = engine.slug(), "a logical database was dropped");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// `GET /{engine}/{id}/users`: the users of the server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/users",
    operation_id = "database_admin_list_users",
    tag = "database_admin",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<LogicalUser>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_users<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<LogicalUser>>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    Admin::open(&state, S::ENGINE, &item).await?.users().await.map(Json)
}

/// The user `name`, or the 404 of one the server does not have.
async fn user_exists(admin: &Admin, name: &str) -> Result<(), ApiError> {
    if admin.users().await?.iter().any(|user| user.name == name) {
        return Ok(());
    }
    Err(ApiError::NotFound(format!("the user {name} is not in this server")))
}

/// `POST /{engine}/{id}/users`: make a user, and let it into one database when the request
/// names one. Nothing else in the server is open to it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/users",
    operation_id = "database_admin_create_user",
    tag = "database_admin",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = LogicalUser)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_user<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateUserRequest>,
) -> Result<Json<LogicalUser>, ApiError> {
    auth.require_permission(Action::Create, resource_type(S::ENGINE))?;
    body.validate()?;
    if body.password.chars().any(char::is_control) {
        return Err(super::field_validation_error(
            "password",
            "a password holds no control characters".to_owned(),
        ));
    }
    check_identifier("username", &body.username)?;
    if let Some(database) = body.database.as_deref() {
        check_identifier("database", database)?;
    }
    let engine = S::ENGINE;
    let family = Family::of(engine)?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Create).await?;
    let admin = Admin::open(&state, engine, &item).await?;
    let databases = admin.database_names().await?;
    if admin.users().await?.iter().any(|user| user.name == body.username) {
        return Err(ApiError::Conflict(format!(
            "the user {} is already in this server",
            body.username
        )));
    }
    if let Some(database) = body.database.as_deref()
        && !databases.contains(&database.to_owned())
    {
        return Err(ApiError::NotFound(format!("the database {database} is not in this server")));
    }
    let mut statements = vec![create_user_statements(family, &body.username, &body.password)];
    // Every database but the one the user is let into is closed to PUBLIC, which is all of them
    // when the request names none.
    let others: Vec<String> = databases
        .into_iter()
        .filter(|other| body.database.as_deref().is_none_or(|database| other != database))
        .collect();
    if let Some(database) = body.database.as_deref() {
        statements.extend(grants_statements(
            family,
            &body.username,
            database,
            highest(&body.privileges),
        ));
    }
    statements.extend(close_to_public(family, &others));
    admin.run(&statements).await?;
    Ok(Json(LogicalUser { name: body.username }))
}

/// `POST /{engine}/{id}/users/{name}/privileges`: let the user into the database, with what the
/// request says it may do there. No other database of the server is open to it afterwards.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/users/{name}/privileges",
    operation_id = "database_admin_grant",
    tag = "database_admin",
    params(("id" = String, Path), ("name" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn grant<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, name)): Path<(String, String)>,
    Json(body): Json<GrantRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, resource_type(S::ENGINE))?;
    body.validate()?;
    check_identifier("name", &name)?;
    check_identifier("database", &body.database)?;
    let level = body.privileges.iter().max().copied().ok_or_else(|| {
        super::field_validation_error(
            "privileges",
            "send at least one of read, write, ddl and all".to_owned(),
        )
    })?;
    let engine = S::ENGINE;
    let family = Family::of(engine)?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Update).await?;
    let admin = Admin::open(&state, engine, &item).await?;
    user_exists(&admin, &name).await?;
    let databases = admin.database_names().await?;
    if !databases.contains(&body.database) {
        return Err(ApiError::NotFound(format!(
            "the database {} is not in this server",
            body.database
        )));
    }
    let others: Vec<String> =
        databases.into_iter().filter(|other| other != &body.database).collect();
    let mut statements = grants_statements(family, &name, &body.database, level);
    statements.extend(close_to_public(family, &others));
    admin.run(&statements).await?;
    Ok(Json(serde_json::json!({"ok": true, "database": body.database})))
}

/// `POST /{engine}/{id}/users/{name}/drop`: drop a user, once the request says it means it. The
/// user of the row is not dropped here.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/users/{name}/drop",
    operation_id = "database_admin_drop_user",
    tag = "database_admin",
    params(("id" = String, Path), ("name" = String, Path)),
    request_body = DropRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn drop_user<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, name)): Path<(String, String)>,
    Json(body): Json<DropRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, resource_type(S::ENGINE))?;
    confirm(body, "user")?;
    check_identifier("name", &name)?;
    let engine = S::ENGINE;
    let family = Family::of(engine)?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Delete).await?;
    let admin = Admin::open(&state, engine, &item).await?;
    user_exists(&admin, &name).await?;
    if item.database_user.as_deref() == Some(name.as_str()) {
        return Err(ApiError::BadRequest(format!(
            "{name} is the user of this service: change its password instead"
        )));
    }
    // A role PostgreSQL will not drop while it holds grants or owned objects in any
    // database: DROP OWNED BY removes both, database by database, before the role goes.
    let mut statements = Vec::new();
    if matches!(family, Family::Postgres) {
        for database in admin.database_names().await? {
            statements.push(Statement {
                database: database.into(),
                sql: format!("DROP OWNED BY {}", family.quote(&name)),
            });
        }
    }
    statements.push(drop_user_statements(family, &name));
    admin.run(&statements).await?;
    tracing::info!(container = %item.app_name, engine = engine.slug(), "a user was dropped");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// How many queries the stats list at most, and how many it lists when nothing is sent.
const QUERY_STATS_LIMIT: u32 = 20;

/// The most queries the stats list takes.
const QUERY_STATS_MAX: u32 = 200;

/// What makes a query one of the top.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueryStatsOrder {
    /// The time they all took together.
    #[default]
    TotalTime,
    /// How often it ran.
    Calls,
    /// The time one run took.
    MeanTime,
    /// The rows it gave back.
    Rows,
}

impl QueryStatsOrder {
    /// The column of `pg_stat_statements` the list is ordered by.
    const fn column(self) -> &'static str {
        match self {
            Self::TotalTime => "total_exec_time",
            Self::Calls => "calls",
            Self::MeanTime => "mean_exec_time",
            Self::Rows => "rows",
        }
    }
}

/// The query of `GET /{engine}/{id}/query-stats`.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct QueryStatsParams {
    /// How many queries at most.
    pub limit: Option<u32>,
    /// What makes a query one of the top: `total_time`, the default, `calls`,
    /// `mean_time` or `rows`.
    #[serde(default)]
    #[param(value_type = String)]
    pub order: QueryStatsOrder,
}

/// The answer of `GET /{engine}/{id}/query-stats`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct QueryStats {
    /// Whether `pg_stat_statements` is installed in the database of the row.
    pub enabled: bool,
    /// How to turn it on, when it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The top queries, each with `calls`, `total_exec_time_ms`, `mean_exec_time_ms`, `rows`,
    /// `cache_hit_percent` and `query`.
    pub items: Vec<serde_json::Value>,
}

/// `GET /{engine}/{id}/query-stats`: the top queries of a PostgreSQL database from
/// `pg_stat_statements` (P07.S07, DBS-034), or how to turn that on when it is not.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/query-stats",
    operation_id = "database_admin_query_stats",
    tag = "database_admin",
    params(("id" = String, Path), QueryStatsParams),
    responses((status = OK, body = QueryStats)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn query_stats<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<QueryStatsParams>,
) -> Result<Json<QueryStats>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let engine = S::ENGINE;
    if !engine.is_postgres() {
        return Err(ApiError::BadRequest(format!(
            "{} keeps no pg_stat_statements: only PostgreSQL, PostGIS and TimescaleDB list their \
             top queries",
            engine.label()
        )));
    }
    let limit = params.limit.unwrap_or(QUERY_STATS_LIMIT).clamp(1, QUERY_STATS_MAX);
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let admin = Admin::open(&state, engine, &item).await?;
    let database = item.database_name.clone().unwrap_or_else(|| "postgres".to_owned());
    let installed = admin
        .lines(&database, "SELECT count(*) FROM pg_extension WHERE extname = 'pg_stat_statements'")
        .await?;
    let installed = installed.first().and_then(|count| count.parse::<u64>().ok()).unwrap_or(0);
    if installed == 0 {
        return Ok(Json(QueryStats {
            enabled: false,
            hint: Some(
                "pg_stat_statements is off: put shared_preload_libraries = 'pg_stat_statements' \
                 in the config of the database, redeploy it, and run CREATE EXTENSION \
                 pg_stat_statements in the database"
                    .to_owned(),
            ),
            items: Vec::new(),
        }));
    }
    let query = format!(
        "SELECT coalesce(json_agg(t), '[]'::json) FROM (SELECT calls, round(total_exec_time::numeric, \
         3) AS total_exec_time_ms, round(mean_exec_time::numeric, 3) AS mean_exec_time_ms, rows, \
         round(shared_blks_hit::numeric * 100 / nullif(shared_blks_hit + shared_blks_read, 0), 1) \
         AS cache_hit_percent, query FROM pg_stat_statements ORDER BY {} DESC LIMIT {limit}) t",
        params.order.column()
    );
    let listed = admin.lines(&database, &query).await?;
    // psql wraps a long unaligned line across lines; the JSON is the lines joined back.
    let joined = listed.concat();
    let items = if joined.is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&joined).map_err(|e| {
            ApiError::Upstream(format!("pg_stat_statements answered what is not a list: {e}"))
        })?
    };
    Ok(Json(QueryStats { enabled: true, hint: None, items }))
}

/// The routes of the administration, mounted by the engine router under every engine. An engine
/// outside the two families answers 400, as one without a dump tool answers an import.
pub fn routes<S: EngineStore>() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/{id}/databases", get(list_databases::<S>).post(create_database::<S>))
        .route("/{id}/databases/{name}/drop", post(drop_database::<S>))
        .route("/{id}/users", get(list_users::<S>).post(create_user::<S>))
        .route("/{id}/users/{name}/privileges", post(grant::<S>))
        .route("/{id}/users/{name}/drop", post(drop_user::<S>))
        .route("/{id}/query-stats", get(query_stats::<S>))
}
