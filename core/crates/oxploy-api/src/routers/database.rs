//! The one router every engine's databases are served through (P07.S02).
//!
//! Each handler is written once and mounted once per engine, bound to that engine's
//! [`EngineStore`]. The engine says which fields a database of its kind has, and the store where
//! its row is. So the six engines the product started with keep their paths, their bodies and
//! their answers, and four more got the same without another router.
//!
//! Every engine also takes what its row holds of the config file, the init scripts and the
//! command, and the Redis family a flush (P07.S04). A dump is imported into a database of an
//! engine that has a dump tool (P07.S05). The logical databases and users of a PostgreSQL,
//! MySQL or MariaDB server are in [`super::database_admin`], and a dump goes into one of them
//! through [`import_logical`] (P07.S07). A database speaks TLS with a certificate the internal CA
//! of its server issues (P07.S03): its row says whether and in which mode, the CA is downloaded
//! from the database's own route, and [`connection`] writes the connection string.

#![allow(missing_docs)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::log_window::{LogRange, read_window};
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::response::IntoResponse as _;
use axum::{
    Json,
    extract::{Multipart, Path, Query, State},
    routing::{get, post},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::service_dependency::{ServiceKind, ServiceRef};
use oxploy_infra::databases::{
    CA_FILE, ConnectionTarget, DatabaseRecord, Engine, EngineActive, EngineStore, FILE_MAX_BYTES,
    IMPORT_MAX_BYTES, InitScript, NewDatabase, SslMode, check_init_scripts, extra_env_pairs,
    parse_init_scripts, probe_password_line, tls_listener_name,
};
use oxploy_infra::db::entities::enums::{ApplicationStatus, SqldNode};
use oxploy_infra::db::entities::server_certificate;
use oxploy_infra::server::ServerContext;
use oxploy_infra::server::ca;
use oxploy_jobs::job::ImportSource;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::database_admin::{Family, literal};

/// The permission an engine's databases are under: the Redis family has its own.
pub(crate) fn resource_type(engine: Engine) -> ResourceType {
    if matches!(engine, Engine::Redis | Engine::Keydb | Engine::Dragonfly | Engine::Valkey) {
        ResourceType::Redis
    } else {
        ResourceType::Database
    }
}

/// The kind a dependency edge names the engine by, which every engine has since P07.S11, so
/// what depends on a database is redeployed once it is healthy.
fn service_kind(engine: Engine) -> Option<ServiceKind> {
    match engine {
        Engine::Postgres => Some(ServiceKind::Postgres),
        Engine::Mysql => Some(ServiceKind::Mysql),
        Engine::Mariadb => Some(ServiceKind::Mariadb),
        Engine::Mongo => Some(ServiceKind::Mongo),
        Engine::Redis => Some(ServiceKind::Redis),
        Engine::Libsql => Some(ServiceKind::Libsql),
        Engine::Keydb
        | Engine::Dragonfly
        | Engine::Clickhouse
        | Engine::Sqlite
        | Engine::Valkey
        | Engine::Postgis
        | Engine::Timescaledb
        | Engine::Rustfs
        | Engine::Cassandra
        | Engine::Scylladb => engine.transfer_kind(),
    }
}

/// One init script of a database, as a request and its row hold it.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[schema(as = InitScript)]
pub struct InitScriptSchema {
    /// The name of the file in the engine's init directory: a plain name with an end the image
    /// runs, such as `01-schema.sql`.
    pub filename: String,
    /// What the file holds.
    pub content: String,
}

/// A database as the API returns it. A field is left out when the engine's row has no room for
/// it, and present, `null` or not, when it has.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DatabaseResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Option<String>>,
    pub docker_image: String,
    pub application_status: String,
    pub environment_id: String,
    pub server_id: Option<String>,
    pub network_id: Option<String>,
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Option<serde_json::Value>>,
    /// The engine's own configuration file, where the engine has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    /// The init scripts the image runs on the first start, where it runs any.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<InitScriptSchema>>)]
    pub init_scripts: Option<serde_json::Value>,
    /// Whether the server speaks TLS (P07.S03).
    pub enable_ssl: bool,
    /// What a client is told to ask of the connection: `require`, `verify-ca` or `verify-full`.
    pub ssl_mode: String,
    pub cpu_limit: Option<String>,
    pub cpu_reservation: Option<String>,
    pub memory_limit: Option<String>,
    pub memory_reservation: Option<String>,
    pub created_at: String,
    /// The deployment that holds the log of the newest deploy, where one was queued.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_deployment_id: Option<String>,
}

/// `row` of `engine` as the API returns it.
fn response(engine: Engine, row: DatabaseRecord) -> DatabaseResponse {
    DatabaseResponse {
        id: row.id,
        name: row.name,
        app_name: row.app_name,
        database_name: row.database_name.filter(|_| engine.has_database_name()),
        database_user: row.database_user.filter(|_| engine.has_database_user()),
        description: (engine != Engine::Libsql).then_some(row.description),
        docker_image: row.docker_image,
        application_status: format!("{:?}", row.application_status).to_lowercase(),
        environment_id: row.environment_id,
        server_id: row.server_id,
        network_id: row.network_id,
        command: row.command,
        args: engine.has_args().then_some(row.args),
        config: row.config.filter(|_| engine.config().is_some()),
        init_scripts: engine.init_directory().and(row.init_scripts),
        enable_ssl: row.enable_ssl && engine.tls().is_some(),
        ssl_mode: row.ssl_mode,
        cpu_limit: row.cpu_limit,
        cpu_reservation: row.cpu_reservation,
        memory_limit: row.memory_limit,
        memory_reservation: row.memory_reservation,
        created_at: row.created_at,
        last_deployment_id: None,
    }
}

async fn last_deployment_id(
    db: &sea_orm::DatabaseConnection,
    engine: Engine,
    id: &str,
) -> Result<Option<String>, ApiError> {
    use oxploy_infra::db::entities::deployment;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

    let latest = deployment::Entity::find()
        .filter(
            deployment::Column::LogPath.like(format!("%/deployments/{}-{id}/%.log", engine.slug())),
        )
        .order_by_desc(deployment::Column::LogPath)
        .one(db)
        .await?;
    Ok(latest.map(|row| row.deployment_id))
}

/// The answer of `GET /{engine}` and `GET /{engine}/search`.
pub(crate) fn missing<S: EngineStore>(id: &str) -> ApiError {
    ApiError::NotFound(format!("{} {id} not found", S::ENGINE.slug()))
}

/// The row `id`, or the 404 of an engine's `GET /{engine}/{id}`.
pub(crate) async fn load<S: EngineStore>(
    db: &sea_orm::DatabaseConnection,
    id: &str,
) -> Result<DatabaseRecord, ApiError> {
    S::find(db, id).await?.ok_or_else(|| missing::<S>(id))
}

pub(crate) async fn load_for<S: EngineStore>(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<DatabaseRecord, ApiError> {
    super::ownership::database(auth, db, S::ENGINE, id, action).await
}

/// The routes every engine has. The router that mounts them is at `/`, under the engine's slug.
pub fn routes<S: EngineStore>() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/", get(list::<S>).post(create::<S>))
        .route("/search", get(search::<S>))
        .route("/{id}", get(get_database::<S>).delete(delete::<S>))
        .route("/{id}/deploy", post(deploy::<S>))
        .route("/{id}/major-upgrade", post(major_upgrade::<S>))
        .route("/{id}/deploy-with-logs", post(deploy::<S>))
        .route("/{id}/stop", post(stop::<S>))
        .route("/{id}/start", post(start::<S>))
        .route("/{id}/rebuild", post(rebuild::<S>))
        .route("/{id}/reload", post(reload::<S>))
        .route("/{id}/change-password", post(change_password::<S>))
        .route("/{id}/change-status", post(change_status::<S>))
        .route("/{id}/save-environment", post(save_environment::<S>))
        .route("/{id}/save-connection", post(save_connection::<S>))
        .route("/{id}/stats", get(stats::<S>))
        .route("/{id}/logs", get(read_logs::<S>))
        .route("/{id}/move", post(move_database::<S>))
        .route("/{id}/update", post(update::<S>))
        .route("/{id}/flush", post(flush::<S>))
        .route("/{id}/ca", get(download_ca::<S>))
        .route("/{id}/connection", get(connection::<S>))
        .merge(super::database_admin::routes::<S>())
        .merge(super::db_browser::routes::<S>())
        .merge(super::db_nosql::routes::<S>())
}

/// `GET /{engine}`: the databases of one engine, a page at a time.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres",
    operation_id = "database_list",
    tag = "database",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<DatabaseResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list<S: EngineStore>(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<DatabaseResponse>>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    let (items, total) = if visible.unrestricted() {
        let (rows, total) = S::load_page(&state.db, params.page as u64, params.limit()).await?;
        (rows.iter().map(|row| response(S::ENGINE, S::to_record(row))).collect(), total as usize)
    } else {
        let all: Vec<DatabaseRecord> = S::load_all(&state.db)
            .await?
            .iter()
            .map(S::to_record)
            .filter(|row| visible.service(&row.id))
            .collect();
        let total = all.len();
        let offset = params.page.saturating_sub(1).saturating_mul(params.limit() as usize);
        let items = all
            .into_iter()
            .skip(offset)
            .take(params.limit() as usize)
            .map(|row| response(S::ENGINE, row))
            .collect();
        (items, total)
    };
    Ok(Json(PaginatedResponse::new(items, &params, total)))
}

/// The body of `POST /{engine}`. Each engine takes the fields its row has room for, and the
/// request is refused when one is missing or one it has no room for is sent.
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = DatabaseCreateRequest)]
pub struct CreateDatabaseRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub app_name: String,
    #[garde(length(min = 1, max = 255))]
    pub database_password: String,
    #[garde(length(max = 1000))]
    pub description: Option<String>,
    #[garde(skip)]
    pub docker_image: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub environment_id: String,
    #[garde(skip)]
    #[serde(default)]
    pub server_id: Option<String>,
    #[garde(skip)]
    #[serde(default)]
    pub network_id: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub database_name: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub database_user: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub database_root_password: Option<String>,
    /// The node `sqld` runs as: `primary` (the start) or `replica`.
    #[garde(skip)]
    pub sqld_node: Option<String>,
    /// The gRPC address of the primary a replica follows.
    #[garde(skip)]
    pub sqld_primary_url: Option<String>,
    #[garde(skip)]
    pub external_grpc_port: Option<i32>,
    #[garde(skip)]
    pub external_admin_port: Option<i32>,
    /// The engine's own configuration file, which the deploy mounts into the container. Blank
    /// leaves the engine's own.
    #[garde(skip)]
    pub config: Option<String>,
    /// `[{ "filename": ..., "content": ... }]`, which the image runs on the first start alone.
    #[garde(skip)]
    #[schema(value_type = Option<Vec<InitScriptSchema>>)]
    pub init_scripts: Option<serde_json::Value>,
    /// Whether the server speaks TLS, with a certificate the internal CA of its server issues
    /// (P07.S03). Off where absent.
    #[garde(skip)]
    #[serde(default)]
    pub enable_ssl: Option<bool>,
    /// What a client is told to ask of the connection: `require`, `verify-ca` or `verify-full`
    /// (P07.S03). `verify-full` where absent.
    #[garde(skip)]
    pub ssl_mode: Option<String>,
}

/// The config a request stores, or why it is not stored: blank is none, and a file over
/// [`FILE_MAX_BYTES`] is refused.
fn checked_config(engine: Engine, raw: &str) -> Result<Option<String>, ApiError> {
    let config = raw.trim();
    if config.is_empty() {
        return Ok(None);
    }
    if engine.config().is_none() {
        return Err(super::field_validation_error(
            "config",
            format!("unknown field `config`: a {} database has no config file", engine.label()),
        ));
    }
    if config.len() > FILE_MAX_BYTES {
        return Err(super::field_validation_error(
            "config",
            format!("the config holds more than {FILE_MAX_BYTES} bytes"),
        ));
    }
    Ok(Some(config.to_owned()))
}

/// Refuse TLS for an engine that is not made to speak it, a mode that is not one of the three,
/// and TLS where no data key is configured, as the certificate of the database could not be
/// issued (P07.S03).
fn checked_tls(
    state: &AppState,
    engine: Engine,
    enable_ssl: Option<bool>,
    ssl_mode: Option<&str>,
) -> Result<(), ApiError> {
    if enable_ssl == Some(true) && engine.tls().is_none() {
        return Err(super::field_validation_error(
            "enable_ssl",
            format!(
                "a {} database is not made to speak TLS: its server takes no certificate here",
                engine.label()
            ),
        ));
    }
    if let Some(raw) = ssl_mode
        && let Err(e) = SslMode::parse(raw.trim())
    {
        return Err(super::field_validation_error("ssl_mode", e));
    }
    if enable_ssl == Some(true) {
        super::server_ca::data_key(state)?;
    }
    Ok(())
}

/// The init scripts a request stores, checked against what the engine's image runs.
fn checked_init_scripts(
    engine: Engine,
    raw: &serde_json::Value,
) -> Result<Option<serde_json::Value>, ApiError> {
    let scripts: Vec<InitScript> =
        parse_init_scripts(raw).map_err(|e| super::field_validation_error("init_scripts", e))?;
    check_init_scripts(engine, &scripts)
        .map_err(|e| super::field_validation_error("init_scripts", e))?;
    // An empty list is no scripts, which is what a row with none holds.
    Ok((!scripts.is_empty()).then(|| serde_json::json!(scripts)))
}

/// Refuse a replica that could not run: it needs the gRPC address of its primary, and it has no
/// gRPC listener of its own, so there is no gRPC port to publish for it.
fn check_replica(
    replica: bool,
    primary_url: Option<&str>,
    grpc_port: Option<i32>,
) -> Result<(), ApiError> {
    if !replica {
        return Ok(());
    }
    if primary_url.map_or_default(str::trim).is_empty() {
        return Err(ApiError::BadRequest(
            "a replica needs sqld_primary_url: the gRPC address of its primary, such as \
             http://primary:5001"
                .to_owned(),
        ));
    }
    if grpc_port.is_some() {
        return Err(ApiError::BadRequest(
            "a replica has no gRPC listener, so it takes no external_grpc_port: publish that port \
             on its primary"
                .to_owned(),
        ));
    }
    Ok(())
}

/// The node a request names `sqld` by.
fn sqld_node(raw: &str) -> Result<SqldNode, ApiError> {
    match raw {
        "primary" => Ok(SqldNode::Primary),
        "replica" => Ok(SqldNode::Replica),
        other => Err(ApiError::BadRequest(format!(
            "unknown sqld_node '{other}' (expected primary or replica)"
        ))),
    }
}

/// Whether a name is a plain file or identifier: a letter or a digit, then letters, digits, a
/// dot, an underscore or a dash. It goes into a path or a statement unquoted, so nothing else
/// may be in it.
fn is_plain_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Whether `c` may start the name of an XML element as the parser of the ClickHouse image reads
/// it: `NameStartChar` of XML 1.0, without the colon, which that parser (Expat, with namespaces
/// on) reads as the separator of a namespace prefix, and it refuses an element whose prefix is
/// not declared.
fn is_xml_name_start_char(c: char) -> bool {
    matches!(
        c,
        'A'..='Z' | '_' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}'
            | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}'
            | '\u{200C}'..='\u{200D}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
            | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}'
    )
}

/// Whether `c` may follow the first character of the name of an XML element: `NameChar` of XML
/// 1.0, without the colon, for the reason [`is_xml_name_start_char`] gives.
fn is_xml_name_char(c: char) -> bool {
    is_xml_name_start_char(c)
        || matches!(
            c,
            '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}'
        )
}

/// Whether `name` is a name an XML element can hold: `Name` of XML 1.0, as the parser of the
/// ClickHouse image reads it.
fn is_xml_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(is_xml_name_start_char) && chars.all(is_xml_name_char)
}

/// Refuse a ClickHouse user's name that is not a name an XML element can hold. The image writes
/// the name as an XML element (`<${CLICKHOUSE_USER}>` in its entrypoint), so it cannot make such
/// a user: the server refuses that config (DBS-044, DBS-047).
fn check_clickhouse_user(engine: Engine, database_user: Option<&str>) -> Result<(), ApiError> {
    if engine == Engine::Clickhouse && database_user.is_some_and(|user| !is_xml_name(user)) {
        return Err(super::field_validation_error(
            "database_user",
            "a ClickHouse user's name must be a name an XML element can hold, as its image \
             writes it as one: a letter or '_' first, then letters, digits, '_', '-' and '.'; a \
             space, a colon, a quote or '@' is refused"
                .to_owned(),
        ));
    }
    Ok(())
}

/// Whether the four `sqld` fields are in a request.
fn names_sqld(body: &CreateDatabaseRequest) -> bool {
    body.sqld_node.is_some()
        || body.sqld_primary_url.is_some()
        || body.external_grpc_port.is_some()
        || body.external_admin_port.is_some()
}

/// Refuse the fields of a create request that the engine's row has no room for, and ask for the
/// ones it needs.
fn check_create_fields(engine: Engine, body: &CreateDatabaseRequest) -> Result<(), ApiError> {
    for (field, has, sent) in [
        ("database_name", engine.has_database_name(), body.database_name.is_some()),
        ("database_user", engine.has_database_user(), body.database_user.is_some()),
        (
            "database_root_password",
            engine.has_root_password(),
            body.database_root_password.is_some(),
        ),
    ] {
        if has && !sent {
            return Err(super::field_validation_error(
                field,
                format!("a {} database needs {field}", engine.label()),
            ));
        }
        if !has && sent {
            return Err(super::field_validation_error(
                field,
                format!("unknown field `{field}`: a {} database has none", engine.label()),
            ));
        }
    }
    if engine != Engine::Libsql && names_sqld(body) {
        return Err(super::field_validation_error(
            "sqld_node",
            "unknown field: only a LibSQL database has sqld_node, sqld_primary_url, \
             external_grpc_port or external_admin_port"
                .to_owned(),
        ));
    }
    check_clickhouse_user(engine, body.database_user.as_deref())?;
    if matches!(engine, Engine::Clickhouse | Engine::Sqlite)
        && let Some(name) = body.database_name.as_deref()
        && !is_plain_name(name)
    {
        return Err(super::field_validation_error(
            "database_name",
            "a ClickHouse or SQLite database is named by a letter or a digit, then letters, \
             digits, '.', '_' or '-'"
                .to_owned(),
        ));
    }
    if engine.config().is_none()
        && body.config.as_deref().is_some_and(|config| !config.trim().is_empty())
    {
        return Err(super::field_validation_error(
            "config",
            format!("unknown field `config`: a {} database has no config file", engine.label()),
        ));
    }
    if engine.init_directory().is_none()
        && !parse_init_scripts(body.init_scripts.as_ref().unwrap_or(&serde_json::Value::Null))
            .unwrap_or_default()
            .is_empty()
    {
        return Err(super::field_validation_error(
            "init_scripts",
            format!(
                "unknown field `init_scripts`: a {} database runs no init scripts",
                engine.label()
            ),
        ));
    }
    Ok(())
}

/// `POST /{engine}`: make a database.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres",
    operation_id = "database_create",
    tag = "database",
    request_body = CreateDatabaseRequest,
    responses((status = OK, body = DatabaseResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateDatabaseRequest>,
) -> Result<Json<DatabaseResponse>, ApiError> {
    auth.require_permission(Action::Create, resource_type(S::ENGINE))?;
    super::require_attach_to_server(&auth, body.server_id.as_deref(), None)?;
    body.validate()?;
    let engine = S::ENGINE;
    check_create_fields(engine, &body)?;
    super::ownership::environment(&auth, &state.db, &body.environment_id, Action::Create).await?;
    checked_tls(&state, engine, body.enable_ssl, body.ssl_mode.as_deref())?;
    let (resolved_server_id, resolved_network_id) =
        super::network::resolve_and_validate_target_network(
            &state.db,
            body.server_id.as_deref(),
            None,
            body.network_id.as_deref(),
        )
        .await?;
    if let Some(server_id) = resolved_server_id.as_deref() {
        super::ownership::server(&auth, &state.db, server_id).await?;
    }
    let encrypt = |secret: &str| crypto::encrypt_value(state.encryption_key.as_deref(), secret);
    let (node, replica) = match body.sqld_node.as_deref() {
        Some(raw) => {
            let node = sqld_node(raw)?;
            (Some(node), node == SqldNode::Replica)
        }
        None => (None, false),
    };
    check_replica(replica, body.sqld_primary_url.as_deref(), body.external_grpc_port)?;
    let config =
        body.config.as_deref().map(|raw| checked_config(engine, raw)).transpose()?.flatten();
    let init_scripts = body
        .init_scripts
        .as_ref()
        .map(|raw| checked_init_scripts(engine, raw))
        .transpose()?
        .flatten();

    if oxploy_domain::validate::is_panel_container(&body.app_name) {
        return Err(super::field_validation_error(
            "app_name",
            format!("{} is a container of Oxploy itself: choose another name", body.app_name),
        ));
    }
    let password =
        encrypt(&body.database_password).map_err(|e| ApiError::Internal(e.to_string()))?;
    let root_password = match body.database_root_password.as_deref() {
        Some(secret) => Some(encrypt(secret).map_err(|e| ApiError::Internal(e.to_string()))?),
        None => None,
    };
    let created = S::insert(
        &state.db,
        NewDatabase {
            name: body.name.clone(),
            app_name: body.app_name.clone(),
            database_name: body.database_name.clone(),
            database_user: body.database_user.clone(),
            password,
            root_password,
            docker_image: body
                .docker_image
                .clone()
                .unwrap_or_else(|| engine.default_image().to_owned()),
            environment_id: body.environment_id.clone(),
        },
    )
    .await?;
    let id = S::to_record(&created).id;

    // The columns the engine's table has besides the ones every new row starts with.
    let extras = body.description.is_some()
        || resolved_server_id.is_some()
        || resolved_network_id.is_some()
        || node.is_some()
        || body.sqld_primary_url.is_some()
        || body.external_grpc_port.is_some()
        || body.external_admin_port.is_some()
        || config.is_some()
        || init_scripts.is_some()
        || body.enable_ssl.is_some()
        || body.ssl_mode.is_some();
    let item = if extras {
        S::edit(&state.db, &id, |row| {
            if let Some(enabled) = body.enable_ssl {
                row.set_enable_ssl(enabled && engine.tls().is_some());
            }
            if let Some(mode) = &body.ssl_mode {
                row.set_ssl_mode(mode.trim().to_owned());
            }
            if let Some(description) = body.description {
                row.set_description(Some(description));
            }
            if config.is_some() {
                row.set_config(config.clone());
            }
            if init_scripts.is_some() {
                row.set_init_scripts(init_scripts.clone());
            }
            if let Some(node) = node {
                row.set_sqld_node(node);
            }
            if let Some(url) = body.sqld_primary_url {
                row.set_sqld_primary_url(Some(url));
            }
            if let Some(port) = body.external_grpc_port {
                row.set_external_grpc_port(Some(port));
            }
            if let Some(port) = body.external_admin_port {
                row.set_external_admin_port(Some(port));
            }
            if resolved_server_id.is_some() {
                row.set_server_id(resolved_server_id.clone());
            }
            if resolved_network_id.is_some() {
                row.set_network_id(resolved_network_id.clone());
            }
        })
        .await?
        .ok_or_else(|| missing::<S>(&id))?
    } else {
        S::to_record(&created)
    };
    Ok(Json(response(engine, item)))
}

/// `GET /{engine}/search`: the databases whose name or container name has `q` in it.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SearchParams {
    pub q: Option<String>,
}

/// `GET /{engine}/search`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/search",
    operation_id = "database_search",
    tag = "database",
    params(SearchParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn search<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    let all = S::load_all(&state.db).await?;
    let records = all.iter().map(S::to_record).filter(|row| visible.service(&row.id));
    let items: Vec<DatabaseResponse> = records
        .filter(|row| {
            params.q.as_deref().is_none_or(|q| row.name.contains(q) || row.app_name.contains(q))
        })
        .map(|row| response(S::ENGINE, row))
        .collect();
    let total = items.len();
    Ok(Json(serde_json::json!({ "items": items, "total": total })))
}

/// `GET /{engine}/{id}`: one database.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}",
    operation_id = "database_get_database",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = DatabaseResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_database<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DatabaseResponse>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let mut database = response(S::ENGINE, item);
    database.last_deployment_id = last_deployment_id(&state.db, S::ENGINE, &database.id).await?;
    Ok(Json(database))
}

/// `DELETE /{engine}/{id}`: remove the container, then the row.
///
/// The deployed engine container is named `{app_name}` and kept running after the row was gone
/// (J-4 fix, run 6). It is torn down first, as well as it can. The imports still queued for the
/// database are cancelled once the row is gone, and the dumps staged for them go with them
/// (DBS-037).
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/postgres/{id}",
    operation_id = "database_delete",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, resource_type(S::ENGINE))?;
    // A missing row is a 404, as every delete of a row is.
    let item = load_for::<S>(&auth, &state.db, &id, Action::Delete).await?;
    crate::routers::remove_engine_container(
        &state,
        S::ENGINE,
        item.server_id.as_deref(),
        &item.app_name,
        &state.config.data_dir,
    )
    .await?;
    S::delete(&state.db, &id).await?;
    if let Err(e) = oxploy_jobs::db_import::cancel_waiting_for(&state.db, &id).await {
        tracing::warn!(
            database_id = %id,
            error = %e,
            "the imports still queued for the deleted database could not be cancelled"
        );
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Put a managed database container deployment on the durable `job` queue (P02.S03).
///
/// The deployment record and the job are one transaction: a job the queue does not take leaves no
/// record behind (JOB-022).
pub(crate) async fn enqueue_deploy(
    state: &AppState,
    engine: Engine,
    item: &DatabaseRecord,
    actor: oxploy_jobs::queue::Actor,
    upgrade_to: Option<String>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    use sea_orm::TransactionTrait;

    let slug = engine.slug();
    super::refuse_local_deploy(
        &state.db,
        item.server_id.as_deref(),
        &format!("database {} ({slug})", item.name),
    )
    .await?;
    let log_path = format!(
        "{}/deployments/{slug}-{}/{}.log",
        state.config.data_dir.trim_end_matches('/'),
        item.id,
        ulid::Ulid::new()
    );
    let tx = state.db.begin().await?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &tx,
        format!("{slug}-deploy-{}", item.app_name),
        log_path.clone(),
        None,
        None,
    )
    .await?;

    let payload = oxploy_jobs::job::DatabaseDeployJob {
        deployment_id: deployment.deployment_id.clone(),
        database_type: engine,
        database_id: item.id.clone(),
        server_id: item.server_id.clone(),
        data_dir: state.config.data_dir.clone(),
        log_path,
        upgrade_to,
    };
    // What depends on this database is redeployed once it is healthy.
    let cascade = match service_kind(engine) {
        Some(kind) => oxploy_jobs::dependencies::dependents_of(
            &state.db,
            &ServiceRef::new(kind, item.id.clone()),
        )
        .await
        .map_err(|e| ApiError::Internal(format!("failed to resolve service dependencies: {e}")))?,
        None => Vec::new(),
    };

    let new_job = oxploy_jobs::queue::NewJob::new(
        oxploy_infra::db::entities::enums::JobKind::DatabaseDeploy,
        &payload,
        item.server_id.as_deref(),
        actor,
    )
    .map_err(ApiError::from)?
    .with_cascade(&cascade);
    let queued = oxploy_jobs::queue::enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
    tx.commit().await?;

    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "job_id": queued.id,
            "deploymentId": deployment.deployment_id,
            "status": "queued"
        })),
    ))
}

/// Queue the deploy of the database `id` of one engine, which has to exist.
pub(crate) async fn enqueue_for<S: EngineStore>(
    state: &AppState,
    id: &str,
    actor: oxploy_jobs::queue::Actor,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    let item = load::<S>(&state.db, id).await?;
    enqueue_deploy(state, S::ENGINE, &item, actor, None).await
}

/// `POST /{engine}/{id}/deploy`: queue a deploy.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/deploy",
    operation_id = "database_deploy",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Execute, resource_type(S::ENGINE))?;
    load_for::<S>(&auth, &state.db, &id, Action::Execute).await?;
    enqueue_for::<S>(&state, &id, crate::routers::actor_of(&auth)).await
}

/// The body of `POST /{engine}/{id}/major-upgrade`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MajorUpgradeRequest {
    /// The PostgreSQL major to upgrade the data directory to, as its number: `16`.
    pub target_major: String,
}

/// `POST /{engine}/{id}/major-upgrade`: queue a major version upgrade with a forced backup
/// first (DBS-031).
///
/// PostgreSQL only: its data directory names its major in `PG_VERSION`, and an image of
/// another major refuses it. The job dumps the database, keeps a tar of the data directory,
/// and only then touches the directory: it starts the target major fresh and restores the
/// dump, and a failure after that point puts the tar back and starts the old major again.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/major-upgrade",
    operation_id = "database_major_upgrade",
    tag = "database",
    params(("id" = String, Path)),
    request_body = MajorUpgradeRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn major_upgrade<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MajorUpgradeRequest>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Execute, resource_type(S::ENGINE))?;
    if S::ENGINE != Engine::Postgres {
        return Err(ApiError::BadRequest(format!(
            "a major version upgrade is decided from `PG_VERSION`: only a PostgreSQL database \
             has one, not a {} database",
            S::ENGINE.label()
        )));
    }
    let target = body.target_major.trim();
    let major: u32 = target.parse().map_err(|_| {
        super::field_validation_error(
            "target_major",
            format!("{target:?} is not a PostgreSQL major version number"),
        )
    })?;
    if !(10..=99).contains(&major) {
        return Err(super::field_validation_error(
            "target_major",
            format!(
                "{major} is not a PostgreSQL major version this product upgrades to (10 to 99)"
            ),
        ));
    }
    let item = load_for::<S>(&auth, &state.db, &id, Action::Execute).await?;
    enqueue_deploy(
        &state,
        S::ENGINE,
        &item,
        crate::routers::actor_of(&auth),
        Some(major.to_string()),
    )
    .await
}
/// The container of the TLS listener of a database that speaks TLS through one (P07.S22), or
/// `None` where it does not: it goes with the container of the database wherever that is
/// started or stopped by hand.
fn tls_listener(engine: Engine, item: &DatabaseRecord) -> Option<String> {
    (item.enable_ssl && engine.tls_listener().is_some()).then(|| tls_listener_name(&item.app_name))
}

/// Stop the container of the database and, where it has one, its TLS listener, which answers
/// nothing while the database is stopped (P07.S22).
async fn stop_database(
    ctx: &ServerContext,
    engine: Engine,
    item: &DatabaseRecord,
) -> Result<(), ApiError> {
    ctx.docker().stop_container(&item.app_name, Some(30)).await?;
    if let Some(listener) = tls_listener(engine, item)
        && let Err(e) = ctx.docker().stop_container(&listener, Some(30)).await
    {
        tracing::debug!(container = %listener, error = %e, "the TLS listener of the database was not stopped");
    }
    Ok(())
}

/// Start the container of the database again and its TLS listener with it, where it has one
/// (P07.S22).
async fn start_database(
    ctx: &ServerContext,
    engine: Engine,
    item: &DatabaseRecord,
) -> Result<(), ApiError> {
    ctx.docker().start_container_by_name(&item.app_name).await?;
    oxploy_jobs::db_restart::keep_running(ctx.docker(), &item.app_name).await;
    if let Some(listener) = tls_listener(engine, item) {
        match ctx.docker().start_container_by_name(&listener).await {
            Ok(()) => {
                oxploy_jobs::db_restart::keep_running(ctx.docker(), &listener).await;
            }
            Err(e) => {
                tracing::debug!(container = %listener, error = %e, "the TLS listener of the database was not started");
            }
        }
    }
    Ok(())
}

/// `POST /{engine}/{id}/stop`: stop the container and mark the database idle.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/stop",
    operation_id = "database_stop",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn stop<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Execute).await?;
    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    stop_database(&ctx, S::ENGINE, &item).await?;
    S::edit(&state.db, &id, |row| row.set_status(ApplicationStatus::Idle))
        .await?
        .ok_or_else(|| missing::<S>(&id))?;
    Ok(Json(
        serde_json::json!({"status": "ok", "message": format!("{} stopped", S::ENGINE.label())}),
    ))
}

/// `POST /{engine}/{id}/start`: start the container again.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/start",
    operation_id = "database_start",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn start<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Execute).await?;
    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    start_database(&ctx, S::ENGINE, &item).await?;
    S::edit(&state.db, &id, |row| row.set_status(ApplicationStatus::Done))
        .await?
        .ok_or_else(|| missing::<S>(&id))?;
    Ok(Json(
        serde_json::json!({"status": "ok", "message": format!("{} started", S::ENGINE.label())}),
    ))
}

/// The body of `POST /{engine}/{id}/save-environment`.
#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest {
    /// Extra environment lines, `KEY=VALUE` each. A line cannot name a variable of the engine's
    /// own, which [`Engine::env`] gives the container from the database's row, nor one that the
    /// entrypoint of its image reads to make the database and its users on a first start, or to
    /// let a client in.
    pub env: Option<String>,
}

/// Refuse an extra environment that names a variable the deploy gives the container from the
/// database's row (DBS-045), or one that the entrypoint of its image reads to make the database
/// and its users on a first start, or to let a client in (DBS-048). A deploy applies the extra
/// lines after [`Engine::env`], so the first would put another password or user in place of the
/// row's, and the second would set the password a client is asked for from elsewhere, let one in
/// without it, or stop the entrypoint before the users are made. The lines are read as the
/// deploy reads them, in the order they come, and each name is refused once.
fn checked_extra_env(engine: Engine, env: Option<&str>) -> Result<(), ApiError> {
    let Some(env) = env else {
        return Ok(());
    };
    let own = engine.own_env_names();
    let image = engine.first_start_env_names();
    let mut named: Vec<String> = Vec::new();
    let mut read: Vec<String> = Vec::new();
    for (name, _) in extra_env_pairs(env) {
        if own.contains(&name) && !named.contains(&name) {
            named.push(name);
        } else if image.contains(&name.as_str()) && !read.contains(&name) {
            read.push(name);
        }
    }
    if !named.is_empty() {
        let names = named.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
        return Err(super::field_validation_error(
            "env",
            format!(
                "{names}: each is a variable a deploy gives a {} container from its row, so an \
                 extra environment line cannot name it",
                engine.label()
            ),
        ));
    }
    if read.is_empty() {
        return Ok(());
    }
    let names = read.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
    Err(super::field_validation_error(
        "env",
        format!(
            "{names}: each is a variable the entrypoint of a {} image reads to make the database \
             and its users on a first start, or to let a client in, so an extra environment line \
             cannot name it",
            engine.label()
        ),
    ))
}

/// `POST /{engine}/{id}/save-environment`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/save-environment",
    operation_id = "database_save_environment",
    tag = "database",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_environment<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveEnvironmentRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Update).await?;
    checked_extra_env(S::ENGINE, body.env.as_deref())?;
    // Every extra value is sealed before the store writes it (P15.S03); the
    // deploy opens them again (`oxploy_jobs::db_deploy`). With no data key
    // configured the text is stored as it is.
    let env_key = state.encryption_key.as_deref().map(Vec::as_slice);
    let env = body
        .env
        .as_deref()
        .map(|env| {
            oxploy_infra::db::services::env_var::seal_extra_env_text(env_key, env).map(|sealed| {
                oxploy_infra::db::services::env_var::keep_masked_lines(
                    &sealed,
                    env,
                    item.env.as_deref(),
                )
            })
        })
        .transpose()?;
    S::edit(&state.db, &id, |row| row.set_env(env)).await?.ok_or_else(|| missing::<S>(&id))?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Environment variables saved"})))
}

/// The body of `POST /{engine}/{id}/save-connection`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct SaveConnectionRequest {
    /// The host port the engine's port is published on; absent means none.
    pub external_port: Option<i32>,
}

/// `POST /{engine}/{id}/save-connection`: publish the engine's port on a host port, then deploy
/// so that it takes effect.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/save-connection",
    operation_id = "database_save_connection",
    tag = "database",
    params(("id" = String, Path)),
    request_body = SaveConnectionRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_connection<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveConnectionRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, resource_type(S::ENGINE))?;
    load_for::<S>(&auth, &state.db, &id, Action::Update).await?;
    // The port has to be in range and free of every application's published ports (upstream
    // postgres.ts:195-227).
    if let Some(port) = body.external_port
        && !(1..=65535).contains(&port)
    {
        return Err(ApiError::BadRequest(format!(
            "external port {port} must be between 1 and 65535"
        )));
    }
    if body.external_port.is_some() && S::ENGINE.internal_port().is_none() {
        return Err(ApiError::BadRequest(format!(
            "{} is a file: there is no port to publish",
            S::ENGINE.label()
        )));
    }
    if let Some(port) = body.external_port {
        use oxploy_infra::db::entities::port;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
        let in_use = port::Entity::find()
            .filter(port::Column::PublishedPort.eq(port))
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("port conflict check failed: {e}")))?;
        if in_use.is_some() {
            return Err(ApiError::BadRequest(format!("port {port} is already in use")));
        }
    }
    let published = load::<S>(&state.db, &id).await?.external_port;
    S::edit(&state.db, &id, |row| row.set_external_port(body.external_port))
        .await?
        .ok_or_else(|| missing::<S>(&id))?;
    if body.external_port.is_some() || published.is_some() {
        let _ = enqueue_for::<S>(&state, &id, crate::routers::actor_of(&auth)).await?;
    }
    Ok(Json(serde_json::json!({"status": "ok", "message": "Connection settings saved"})))
}

/// What an import queues: the job and the deployment whose log it writes.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct QueuedImportResponse {
    /// The id of the queued import job.
    pub job_id: String,
    /// The id of the deployment whose log the job writes.
    #[serde(rename = "deploymentId")]
    pub deployment_id: String,
    /// The status of the job: `queued`.
    pub status: String,
    /// Whether the import may replace what the database holds.
    pub overwrite: bool,
}

/// The JSON body of `POST /{engine}/{id}/import`, when the dump is an object of an S3
/// destination. A `multipart/form-data` body carries the dump itself instead.
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = DatabaseImportRequest)]
pub struct ImportRequest {
    /// The S3 destination whose bucket holds the dump.
    #[garde(length(min = 1, max = 255))]
    pub destination_id: String,
    /// The key of the object in that bucket.
    #[garde(length(min = 1, max = 1024))]
    pub s3_key: String,
    /// Says the import may replace what the database holds. Without it a database that holds
    /// anything is left as it is, and the job ends.
    #[garde(skip)]
    #[serde(default)]
    pub overwrite: bool,
}

/// Where the staged dump of an import waits for its job, under the data directory.
fn imports_dir(state: &AppState) -> Result<std::path::PathBuf, ApiError> {
    oxploy_domain::path::OxployPath::new(&state.config.data_dir)
        .and_then(|base| base.resolve("imports"))
        .map_err(|e| {
            ApiError::Internal(format!(
                "the imports directory is not a path under the data directory: {e}"
            ))
        })
}

/// What an import request says besides the dump.
struct StagedImport {
    source: ImportSource,
    overwrite: bool,
}

/// The value of the `overwrite` field of a multipart import body.
fn overwrite_field(text: &str) -> Result<bool, ApiError> {
    match text.trim() {
        "true" | "1" => Ok(true),
        "false" | "0" | "" => Ok(false),
        other => Err(ApiError::BadRequest(format!("overwrite is {other:?}: send true or false"))),
    }
}

/// Stream the dump of a multipart import body to a staged file, and read its other fields.
///
/// The dump is in a file field named `file`, and more than [`IMPORT_MAX_BYTES`] of it is refused
/// as it arrives, not after it was stored. Nothing is kept when the body is refused or holds no
/// dump at all. What is staged goes once the job has read it, and when the job ends without
/// reading it ([`oxploy_jobs::db_import`] and [`oxploy_jobs::recovery`], DBS-037). It goes as
/// well when this request dies before the job is queued, once an hour has gone without a write
/// to it ([`oxploy_jobs::recovery::STAGED_STALE_AFTER`], DBS-040), so an upload that stops
/// receiving for that long loses its file.
#[instrument(skip_all)]
async fn stage_import(
    state: &AppState,
    multipart: &mut Multipart,
) -> Result<StagedImport, ApiError> {
    use tokio::io::AsyncWriteExt;

    let dir = imports_dir(state)?;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to create the imports dir: {e}")))?;
    // Spooled under a name of its own, with the dump readable by the Oxploy user alone.
    let staged = dir.join(format!("{}.dump", ulid::Ulid::new()));
    let mut overwrite = false;
    let mut written: u64 = 0;

    let outcome = async {
        while let Some(field) =
            multipart.next_field().await.map_err(crate::routers::application::multipart_error)?
        {
            match field.name().unwrap_or_default() {
                "file" => {
                    if written > 0 {
                        return Err(ApiError::BadRequest(
                            "the multipart body carries two file fields: one dump".to_owned(),
                        ));
                    }
                    let mut spool = tokio::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&staged)
                        .await
                        .map_err(|e| {
                            ApiError::Internal(format!("failed to spool the dump: {e}"))
                        })?;
                    let mut field = field;
                    while let Some(chunk) = match field.chunk().await {
                        Ok(chunk) => chunk,
                        Err(error) => {
                            return Err(crate::routers::application::multipart_error(error));
                        }
                    } {
                        written += chunk.len() as u64;
                        if written > IMPORT_MAX_BYTES {
                            return Err(ApiError::PayloadTooLarge(format!(
                                "the dump is larger than the {IMPORT_MAX_BYTES} bytes an import \
                                 takes"
                            )));
                        }
                        spool.write_all(&chunk).await.map_err(|e| {
                            ApiError::Internal(format!("failed to spool the dump: {e}"))
                        })?;
                    }
                    spool.flush().await.map_err(|e| {
                        ApiError::Internal(format!("failed to spool the dump: {e}"))
                    })?;
                    drop(spool);
                }
                "overwrite" => {
                    overwrite = overwrite_field(
                        &field
                            .text()
                            .await
                            .map_err(crate::routers::application::multipart_error)?,
                    )?;
                }
                other => {
                    return Err(ApiError::BadRequest(format!(
                        "unknown multipart field {other:?}: send the dump as `file`, and \
                         `overwrite` to replace what the database holds"
                    )));
                }
            }
        }
        Ok::<_, ApiError>(())
    }
    .await;

    if outcome.is_err() || written == 0 {
        let _ = tokio::fs::remove_file(&staged).await;
    }
    outcome?;
    if written == 0 {
        return Err(ApiError::BadRequest(
            "the multipart body carries no dump: send the file in a field named `file`".to_owned(),
        ));
    }
    Ok(StagedImport {
        source: ImportSource::Upload { path: staged.display().to_string(), size_bytes: written },
        overwrite,
    })
}

async fn require_visible_key(
    auth: &AuthUser,
    state: &AppState,
    destination_id: &str,
    s3_key: &str,
) -> Result<(), ApiError> {
    if crate::tenancy::is_operator(auth, &state.db).await? {
        return Ok(());
    }
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let visible = super::ownership::Visible::load(auth, &state.db).await?;
    let rows = oxploy_infra::db::entities::backup::Entity::find()
        .filter(oxploy_infra::db::entities::backup::Column::DestinationId.eq(destination_id))
        .all(&state.db)
        .await?;
    let of_the_instance = rows.iter().any(|row| {
        row.database_type == oxploy_infra::db::entities::enums::DatabaseType::WebServer
            && super::backup::confined_key(row, s3_key.to_owned()).is_ok()
    });
    if of_the_instance {
        return Err(ApiError::NotFound(format!("the object {s3_key} is not a database dump")));
    }
    if crate::tenancy::is_unrestricted(auth) {
        return Ok(());
    }
    let named = rows.iter().any(|row| {
        super::ownership::backup_owner(row).visible(auth, &visible)
            && super::backup::confined_key(row, s3_key.to_owned()).is_ok()
    });
    if named {
        return Ok(());
    }
    Err(ApiError::NotFound(format!("the object {s3_key} is not a file of a backup you can see")))
}

/// Refuse an S3 source the import could not read: a destination that is gone, an object that is
/// not there, or one larger than [`IMPORT_MAX_BYTES`].
async fn check_s3_object(
    state: &AppState,
    destination_id: &str,
    s3_key: &str,
) -> Result<(), ApiError> {
    let destination =
        oxploy_infra::db::services::infra::find_destination_by_id(&state.db, destination_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("destination {destination_id} not found")))?;
    let decrypt = |stored: &str| {
        crypto::decrypt_value(state.encryption_key.as_deref(), stored).map_err(|e| {
            ApiError::Internal(format!("failed to decrypt the destination's keys: {e}"))
        })
    };
    let s3 = oxploy_infra::s3::S3Service::for_destination(
        &destination,
        &decrypt(&destination.access_key)?,
        &decrypt(&destination.secret_access_key)?,
    )
    .await
    .map_err(|e| ApiError::Upstream(format!("the S3 destination could not be reached: {e}")))?;
    let size = s3
        .object_size(s3_key)
        .await
        .map_err(|e| ApiError::Upstream(format!("the S3 object could not be read: {e}")))?
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "the object {s3_key} is not in bucket {}",
                destination.bucket
            ))
        })?;
    if size > IMPORT_MAX_BYTES {
        return Err(ApiError::PayloadTooLarge(format!(
            "the dump is larger than the {IMPORT_MAX_BYTES} bytes an import takes"
        )));
    }
    Ok(())
}

/// Put the import of a dump into the database `item` on the durable `job` queue (P07.S05), and
/// return the id of the job and of the deployment whose log the job writes.
///
/// The deployment record and the job are one transaction, as for a deploy (JOB-022).
async fn enqueue_import(
    state: &AppState,
    engine: Engine,
    item: &DatabaseRecord,
    source: ImportSource,
    overwrite: bool,
    database: Option<String>,
    actor: oxploy_jobs::queue::Actor,
) -> Result<(String, String), ApiError> {
    use sea_orm::TransactionTrait;

    let slug = engine.slug();
    let log_path = format!(
        "{}/deployments/{slug}-import-{}/log",
        state.config.data_dir.trim_end_matches('/'),
        item.id
    );
    let tx = state.db.begin().await?;
    let deployment = oxploy_infra::db::services::core::create_deployment(
        &tx,
        format!("{slug}-import-{}", item.app_name),
        log_path.clone(),
        None,
        None,
    )
    .await?;
    let payload = oxploy_jobs::job::DatabaseImportJob {
        deployment_id: deployment.deployment_id.clone(),
        database_type: engine,
        database_id: item.id.clone(),
        server_id: item.server_id.clone(),
        source,
        overwrite,
        database,
        log_path,
    };
    let new_job = oxploy_jobs::queue::NewJob::new(
        oxploy_infra::db::entities::enums::JobKind::DatabaseImport,
        &payload,
        item.server_id.as_deref(),
        actor,
    )
    .map_err(ApiError::from)?;
    let queued = oxploy_jobs::queue::enqueue_in(&tx, new_job).await.map_err(ApiError::from)?;
    tx.commit().await?;
    Ok((queued.id, deployment.deployment_id))
}

/// `POST /{engine}/{id}/import`: import a dump into the database (P07.S05).
///
/// The body is `multipart/form-data`, with the dump in a file field named `file` and an optional
/// `overwrite` field, or JSON naming an object of an S3 destination ([`ImportRequest`]). An
/// upload is streamed to a staged file under the data directory and refused past
/// [`IMPORT_MAX_BYTES`]; an S3 object is never staged. The import itself is a queued job, whose
/// log the deployment routes serve while it runs, and which ends before it writes anything when
/// the database holds something and the request did not say `overwrite`.
///
/// It takes the right a restore takes: an import with `overwrite` replaces what the database
/// holds, as a restore does.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/import",
    operation_id = "database_import",
    tag = "database",
    params(("id" = String, Path)),
    request_body = ImportRequest,
    responses((status = OK, body = QueuedImportResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: axum::extract::Request,
) -> Result<(axum::http::StatusCode, Json<QueuedImportResponse>), ApiError> {
    auth.require_permission(Action::Execute, resource_type(S::ENGINE))?;
    let engine = S::ENGINE;
    refuse_without_dump_tool(engine)?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Execute).await?;
    let (source, overwrite) = import_body(&auth, &state, request).await?;
    import_into(&state, engine, item, source, overwrite, None, crate::routers::actor_of(&auth))
        .await
}

/// `POST /{engine}/{id}/databases/{database}/import`: import a dump into one logical database
/// of the server (P07.S07), as [`import`] does into the database of the row.
///
/// The body is the same, and the job the same: the dump goes into the database the path names,
/// which holds nothing unless the request said `overwrite`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/databases/{database}/import",
    operation_id = "database_import_logical",
    tag = "database",
    params(("id" = String, Path), ("database" = String, Path)),
    request_body = ImportRequest,
    responses((status = OK, body = QueuedImportResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_logical<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, database)): Path<(String, String)>,
    request: axum::extract::Request,
) -> Result<(axum::http::StatusCode, Json<QueuedImportResponse>), ApiError> {
    auth.require_permission(Action::Execute, resource_type(S::ENGINE))?;
    let engine = S::ENGINE;
    refuse_without_dump_tool(engine)?;
    super::database_admin::Family::of(engine)?;
    super::database_admin::check_identifier("database", &database)?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Execute).await?;
    let (source, overwrite) = import_body(&auth, &state, request).await?;
    import_into(
        &state,
        engine,
        item,
        source,
        overwrite,
        Some(database),
        crate::routers::actor_of(&auth),
    )
    .await
}

/// An engine without a dump tool takes no dump back.
fn refuse_without_dump_tool(engine: Engine) -> Result<(), ApiError> {
    if engine.dump().is_none() {
        return Err(ApiError::BadRequest(format!(
            "{} has no dump tool, so there is no dump of it to import",
            engine.label()
        )));
    }
    Ok(())
}

/// Read the body of an import: the multipart upload, staged under the data directory, or the
/// JSON that names an S3 object, which is checked to be there.
async fn import_body(
    auth: &AuthUser,
    state: &AppState,
    request: axum::extract::Request,
) -> Result<(ImportSource, bool), ApiError> {
    use axum::extract::FromRequest;

    let is_multipart = request
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("multipart/form-data"));
    if is_multipart {
        let mut multipart = Multipart::from_request(request, state).await.map_err(|rejection| {
            ApiError::BadRequest(format!("invalid multipart body: {rejection}"))
        })?;
        let staged = stage_import(state, &mut multipart).await?;
        return Ok((staged.source, staged.overwrite));
    }
    let Json(body) = Json::<ImportRequest>::from_request(request, state)
        .await
        .map_err(|rejection| ApiError::BadRequest(format!("invalid JSON body: {rejection}")))?;
    body.validate()?;
    super::ownership::destination(auth, &state.db, &body.destination_id).await?;
    require_visible_key(auth, state, &body.destination_id, &body.s3_key).await?;
    check_s3_object(state, &body.destination_id, &body.s3_key).await?;
    Ok((
        ImportSource::S3 { destination_id: body.destination_id, s3_key: body.s3_key },
        body.overwrite,
    ))
}

/// Put the import of a dump on the queue ([`enqueue_import`]), into the database of the row or
/// into the logical database `database`, and remove a staged upload nothing will read.
#[allow(clippy::too_many_arguments)]
async fn import_into(
    state: &AppState,
    engine: Engine,
    item: DatabaseRecord,
    source: ImportSource,
    overwrite: bool,
    database: Option<String>,
    actor: oxploy_jobs::queue::Actor,
) -> Result<(axum::http::StatusCode, Json<QueuedImportResponse>), ApiError> {
    let staged = match &source {
        ImportSource::Upload { path, .. } => Some(path.clone()),
        ImportSource::S3 { .. } => None,
    };
    let queued = enqueue_import(state, engine, &item, source, overwrite, database, actor).await;
    let (job_id, deployment_id) = match queued {
        Ok(queued) => queued,
        Err(error) => {
            // Nothing reads the staged dump any more.
            if let Some(path) = staged {
                let _ = tokio::fs::remove_file(path).await;
            }
            return Err(error);
        }
    };
    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(QueuedImportResponse {
            job_id,
            deployment_id,
            status: "queued".to_owned(),
            overwrite,
        }),
    ))
}

/// The body of `POST /{engine}/{id}/flush`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct FlushRequest {
    /// Says that the flush is meant. It removes every key of the database, so a request that
    /// asks for it without this is refused and removes nothing.
    #[serde(default)]
    pub confirm_flush: bool,
}

/// The line run in the container of an engine of the Redis family, which removes every key
/// without blocking the server. The password is read from the container's environment, so it is
/// on no command line.
fn flush_command(engine: Engine) -> Result<&'static str, ApiError> {
    match engine {
        Engine::Redis | Engine::Dragonfly => {
            Ok(r#"REDISCLI_AUTH="$REDIS_PASSWORD" redis-cli FLUSHALL ASYNC"#)
        }
        Engine::Keydb => Ok(r#"REDISCLI_AUTH="$REDIS_PASSWORD" keydb-cli FLUSHALL ASYNC"#),
        Engine::Valkey => Ok(r#"REDISCLI_AUTH="$VALKEY_PASSWORD" valkey-cli FLUSHALL ASYNC"#),
        other => Err(ApiError::BadRequest(format!(
            "{} is not flushed: a flush removes the keys of Redis, KeyDB, Dragonfly and Valkey",
            other.label()
        ))),
    }
}

/// `POST /{engine}/{id}/flush`: remove every key of a database of the Redis family, once the
/// request says it means it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/flush",
    operation_id = "database_flush",
    tag = "database",
    params(("id" = String, Path)),
    request_body = FlushRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn flush<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<FlushRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // It removes the data alone, as a delete removes the row with it, so it takes that right.
    auth.require_permission(Action::Delete, resource_type(S::ENGINE))?;
    let engine = S::ENGINE;
    let line = flush_command(engine)?;
    if !body.confirm_flush {
        return Err(super::field_validation_error(
            "confirm_flush",
            "a flush removes every key of the database and cannot be undone; send \
             confirm_flush: true to say you mean it"
                .to_owned(),
        ));
    }
    let item = load_for::<S>(&auth, &state.db, &id, Action::Delete).await?;
    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    let result = ctx.docker().exec_in_container(&item.app_name, "sh", line).await?;
    // The client ends with 0 on an error too, such as a refused password, so its word counts.
    if result.exit_code != 0 || result.stdout.trim() != "OK" {
        // What the client printed is not logged: a server can echo the command with its env.
        tracing::warn!(
            container = %item.app_name,
            engine = engine.slug(),
            exit_code = result.exit_code,
            "the flush failed in the running container"
        );
        return Err(ApiError::Upstream(format!(
            "the flush of container '{}' failed (exit code {})",
            item.app_name, result.exit_code
        )));
    }
    tracing::info!(container = %item.app_name, engine = engine.slug(), "database flushed");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// The body of `POST /{engine}/{id}/change-status`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ChangeStatusRequest {
    /// `idle`, `running`, `done` or `error`.
    pub application_status: String,
}

/// `POST /{engine}/{id}/change-status`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/change-status",
    operation_id = "database_change_status",
    tag = "database",
    params(("id" = String, Path)),
    request_body = ChangeStatusRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn change_status<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangeStatusRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, resource_type(S::ENGINE))?;
    load_for::<S>(&auth, &state.db, &id, Action::Update).await?;
    let status = match body.application_status.as_str() {
        "idle" => ApplicationStatus::Idle,
        "running" => ApplicationStatus::Running,
        "done" => ApplicationStatus::Done,
        "error" => ApplicationStatus::Error,
        other => {
            return Err(ApiError::BadRequest(format!(
                "Invalid status '{other}'. Must be one of: idle, running, done, error"
            )));
        }
    };
    S::edit(&state.db, &id, |row| row.set_status(status))
        .await?
        .ok_or_else(|| missing::<S>(&id))?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Status updated"})))
}

/// `GET /{engine}/{id}/stats`: one snapshot of the container's resource usage.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/stats",
    operation_id = "database_stats",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn stats<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    use futures::StreamExt;
    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    let mut stream = ctx.docker().stats(&item.app_name);
    if let Some(result) = stream.next().await {
        let stats = result.map_err(|e| ApiError::Upstream(format!("Failed to get stats: {e}")))?;
        let json = serde_json::to_value(&stats)
            .map_err(|e| ApiError::Internal(format!("Failed to serialize stats: {e}")))?;
        Ok(Json(json))
    } else {
        Ok(Json(serde_json::json!({"status": "ok", "message": "No stats available"})))
    }
}

/// The body of `POST /{engine}/{id}/change-password`.
#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    /// The application user's new password.
    pub new_password: String,
}

/// What a password change does in the running container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PasswordChange {
    /// Change it in the server first. A failure is the request's, and the stored password stays.
    InServer,
    /// Change it in the server, and store the new one whether or not that took: a restart reads
    /// the stored one.
    InServerBestEffort,
    /// Store it alone: the engine reads its password where it starts, and nothing can be changed
    /// while it runs.
    OnNextStart,
    /// The engine has no password.
    None,
}

fn password_change(engine: Engine) -> PasswordChange {
    match engine {
        Engine::Postgres
        | Engine::Mysql
        | Engine::Mariadb
        | Engine::Mongo
        | Engine::Clickhouse
        | Engine::Postgis
        | Engine::Timescaledb
        | Engine::Cassandra
        | Engine::Scylladb => PasswordChange::InServer,
        Engine::Redis | Engine::Keydb | Engine::Dragonfly | Engine::Valkey => {
            PasswordChange::InServerBestEffort
        }
        // RustFS reads its keys where it starts, and offers nothing to change them while it runs.
        Engine::Libsql | Engine::Rustfs => PasswordChange::OnNextStart,
        Engine::Sqlite => PasswordChange::None,
    }
}

/// Build the `ALTER USER` statement that changes a database superuser's
/// password (J-19, run 6).
///
/// Targets the container's actual configured user (never a hardcoded
/// `postgres`) and SQL-escapes both values: the role is a `"`-quoted
/// identifier with `""` doubling, the password a `'`-quoted literal with `''`
/// doubling. Pure so the escaping stays unit-testable without a container.
fn build_alter_password_sql(database_user: &str, new_password: &str) -> String {
    let quoted_role = format!("\"{}\"", database_user.replace('"', "\"\""));
    format!("ALTER USER {quoted_role} WITH PASSWORD '{}';", super::sql_quote(new_password))
}

/// A shell line run in the container to change a password. Every value that comes from a
/// request or a row is quoted for what reads it, so no password can end the argument it is
/// in.
#[derive(Debug)]
enum PasswordCommand {
    /// `sh -c` with the line.
    Shell(String),
}

/// The command that changes the password in the running container of `existing`, which has to be
/// of an engine whose change runs in the server.
fn password_command(
    engine: Engine,
    existing: &DatabaseRecord,
    current: &str,
    root: Option<&str>,
    new_password: &str,
) -> Result<PasswordCommand, ApiError> {
    let user = || existing.database_user.clone().unwrap_or_default();
    let shell = |line: String| Ok(PasswordCommand::Shell(line));
    match engine {
        Engine::Postgres | Engine::Postgis | Engine::Timescaledb => {
            // `-U` is quoted because the user name is client-controlled, and `-d postgres` pins
            // the maintenance database that is always there: without it psql would look for a
            // database named after the user.
            let sql = build_alter_password_sql(&user(), new_password);
            shell(format!(
                "psql -U {} -d postgres -c {}",
                super::sh_quote(&user()),
                super::sh_quote(&sql)
            ))
        }
        Engine::Mysql | Engine::Mariadb => {
            // The application user's password, changed as root over the Unix socket. The password
            // is the administration statements' literal, which doubles a backslash (DBS-038).
            let client = if engine == Engine::Mysql { "mysql" } else { "mariadb" };
            let sql = format!(
                "ALTER USER '{}'@'%' IDENTIFIED BY {}; FLUSH PRIVILEGES;",
                super::sql_quote(&user()),
                literal(Family::Sql, new_password)
            );
            // Over TCP, as the first-start statements run: the socket's path is the image's,
            // and the account it authenticates is the same `root'@'localhost'` either way.
            let host = if engine == Engine::Mysql { "-h 127.0.0.1 " } else { "" };
            shell(format!(
                "{client} {host}-u root -p{} -e {}",
                super::sh_quote(root.unwrap_or_default()),
                super::sh_quote(&sql)
            ))
        }
        Engine::Mongo => {
            // `db.changeUserPassword()` only an authenticated client may run: here the root user
            // the image made, on the admin database.
            let js = format!(
                "db.changeUserPassword(\"{}\", \"{}\")",
                super::js_quote(&user()),
                super::js_quote(new_password)
            );
            shell(format!(
                "mongosh --quiet -u {} -p {} --authenticationDatabase admin admin --eval {} </dev/null",
                super::sh_quote(&user()),
                super::sh_quote(current),
                super::sh_quote(&js)
            ))
        }
        // The server enforces its password, so the change authenticates with the current one.
        Engine::Redis | Engine::Dragonfly => shell(format!(
            "REDISCLI_AUTH={} redis-cli CONFIG SET requirepass {}",
            super::sh_quote(current),
            super::sh_quote(new_password)
        )),
        Engine::Keydb => shell(format!(
            "REDISCLI_AUTH={} keydb-cli CONFIG SET requirepass {}",
            super::sh_quote(current),
            super::sh_quote(new_password)
        )),
        Engine::Valkey => shell(format!(
            "REDISCLI_AUTH={} valkey-cli CONFIG SET requirepass {}",
            super::sh_quote(current),
            super::sh_quote(new_password)
        )),
        // The image makes the user in `users.d` XML, whose storage is read-only for
        // `ALTER USER` (Code 495): the password lives in that file, so the change rewrites
        // it in the running container and reloads the server's configuration with SIGHUP,
        // which is how the entrypoint's own file is re-read. The heredoc is quoted, so the
        // password reaches the file as written, and a `]]>` in it is split across CDATA
        // sections, which read back as one string.
        Engine::Clickhouse => {
            let password = new_password.replace("]]>", "]]]]><![CDATA[>");
            let xml = format!(
                "<clickhouse>\n  <users>\n    <default remove=\"remove\">\n    </default>\n    \
                 <{user}>\n      <profile>default</profile>\n      <networks>\n        \
                 <ip>::/0</ip>\n      </networks>\n      <password><![CDATA[{password}]]></password>\n      \
                 <quota>default</quota>\n      <access_management>0</access_management>\n    \
                 </{user}>\n  </users>\n</clickhouse>\n",
                user = user(),
            );
            let client = format!("<config><password><![CDATA[{password}]]></password></config>\n");
            // Reload, then prove the new password is the one the server now takes: a reload
            // asked for while the server is busy can be coalesced away, and the change would
            // otherwise report success for a password nobody can log in with.
            shell(format!(
                "cat > /etc/clickhouse-server/users.d/default-user.xml <<'OXEOF'\n{xml}OXEOF\n\
                 for i in 1 2 3 4 5 6 7 8 9 10; do \
                 kill -HUP 1; \
                 clickhouse-client --user {} --password {} --query 'SELECT 1' >/dev/null 2>&1 && {{ i=done; break; }}; \
                 sleep 1; done; [ $i = done ] || exit 1\n\
                 umask 077; mkdir -p /etc/clickhouse-client/config.d\n\
                 cat > /etc/clickhouse-client/config.d/oxploy-probe.xml <<'OXEOF'\n{client}OXEOF\nexit 0",
                super::sh_quote(&user()),
                super::sh_quote(new_password)
            ))
        } // Cassandra and ScyllaDB take the change as CQL, as the superuser the image made.
        Engine::Cassandra | Engine::Scylladb => {
            let alter = format!(
                "ALTER USER cassandra WITH PASSWORD {}",
                oxploy_infra::databases::cql_literal(new_password)
            );
            let host =
                if engine == Engine::Scylladb { " \"$(hostname -i | cut -d' ' -f1)\"" } else { "" };
            // The ALTER lands at once but the credentials cache answers with the old
            // password for a moment after it (Cassandra's validity window is seconds):
            // prove the new password authenticates before reporting the change done, or
            // the row is rewritten for a password no client can yet use.
            shell(format!(
                "cqlsh -u cassandra -p {} {} -e {} && \
                 for i in 1 2 3 4 5 6 7 8 9 10; do \
                 cqlsh -u cassandra -p {} {} -e 'DESCRIBE KEYSPACES' >/dev/null 2>&1 && exit 0; \
                 sleep 1; done; exit 1",
                super::sh_quote(current),
                host,
                super::sh_quote(&alter),
                super::sh_quote(new_password),
                host
            ))
        }
        Engine::Libsql | Engine::Rustfs | Engine::Sqlite => Err(ApiError::BadRequest(format!(
            "{} reads its password where it starts: there is nothing to change while it runs",
            engine.label()
        ))),
    }
}

/// Run a password change in the container, and return how it ended.
async fn run_password_command(
    ctx: &ServerContext,
    container: &str,
    command: &PasswordCommand,
) -> Result<oxploy_infra::docker::ExecResult, ApiError> {
    let run = match command {
        PasswordCommand::Shell(line) => ctx.docker().exec_in_container(container, "sh", line).await,
    };
    run.map_err(|e| {
        ApiError::Upstream(format!(
            "could not exec into container '{container}' to change the password: {e}"
        ))
    })
}

/// Write `password` into the running container where its health probe reads it, and say whether
/// that took.
///
/// The line is shell builtins alone, so that it wants no program of the image, and the password
/// comes in the environment of the exec: it is on no command line.
async fn probe_password_written(ctx: &ServerContext, container: &str, password: &str) -> bool {
    let line = probe_password_line();
    match ctx
        .docker()
        .exec_output(container, &["sh", "-c", line.as_str()], &[("OXPLOY_PASSWORD", password)])
        .await
    {
        Ok(output) if output.exit_code == 0 => true,
        // What the exec printed is not logged: it can hold the password.
        Ok(output) => {
            tracing::warn!(
                container,
                exit_code = output.exit_code,
                "the probe password file was not written in the container"
            );
            false
        }
        Err(error) => {
            tracing::warn!(
                container,
                error = %error,
                "the probe password file could not be written in the container"
            );
            false
        }
    }
}

/// `POST /{engine}/{id}/change-password`: change the application user's password.
///
/// The change reaches the running server first and then the row. A change that fails in the
/// server leaves the row as it was, so the row keeps describing the credentials the server has.
///
/// Where the engine's health probe logs in, the new password is also written into the container,
/// to [`oxploy_infra::databases::PROBE_PASSWORD_FILE`], which the probe reads before the
/// environment a change cannot reach: the container stays healthy with no deploy (P07.S08).
/// When that write fails the answer says so in `warning`, and a deploy brings the probe back
/// in line.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/change-password",
    operation_id = "database_change_password",
    tag = "database",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn change_password<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, resource_type(S::ENGINE))?;
    let existing = load_for::<S>(&auth, &state.db, &id, Action::Update).await?;
    unaffected_by_disconnect(apply_password::<S>(state, id, existing, body)).await
}

/// Run `work` to its end even when the client that asked for it goes away: a handler's future
/// is dropped with its connection, and work half done must not be left there.
async fn unaffected_by_disconnect<T: Send + 'static>(
    work: impl Future<Output = Result<T, ApiError>> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::spawn(tracing::Instrument::in_current_span(work))
        .await
        .map_err(|e| ApiError::Internal(format!("the work of the request did not finish: {e}")))?
}

async fn apply_password<S: EngineStore>(
    state: AppState,
    id: String,
    existing: DatabaseRecord,
    body: ChangePasswordRequest,
) -> Result<Json<serde_json::Value>, ApiError> {
    let engine = S::ENGINE;
    let container = existing.app_name.clone();
    let decrypt = |secret: &str| {
        crypto::decrypt_value(state.encryption_key.as_deref(), secret)
            .map_err(|e| ApiError::Internal(e.to_string()))
    };

    // Set when the server took the new password and the probe was not told of it.
    let mut probe_stale = false;
    match password_change(engine) {
        PasswordChange::None => {
            return Err(ApiError::BadRequest(format!(
                "{} has no users or passwords: there is nothing to change",
                engine.label()
            )));
        }
        PasswordChange::OnNextStart => {
            tracing::info!(
                container,
                engine = engine.slug(),
                "password updated in the row; it applies on the next rebuild"
            );
        }
        PasswordChange::InServer | PasswordChange::InServerBestEffort => {
            let current = decrypt(&existing.database_password)?;
            let root = existing.database_root_password.as_deref().map(decrypt).transpose()?;
            let command =
                password_command(engine, &existing, &current, root.as_deref(), &body.new_password)?;
            let ctx = ServerContext::resolve(&state.db, existing.server_id.as_deref()).await?;
            let outcome = run_password_command(&ctx, &container, &command).await;
            let best_effort = password_change(engine) == PasswordChange::InServerBestEffort;
            match outcome {
                // What the client printed is not logged: it can hold the statement, password
                // included.
                Ok(result) if result.exit_code == 0 => {
                    tracing::info!(
                        container,
                        engine = engine.slug(),
                        "password changed in the running container"
                    );
                    // The server now refuses the password the probe reads from the environment.
                    if engine.probe_reads_password() {
                        probe_stale =
                            !probe_password_written(&ctx, &container, &body.new_password).await;
                    }
                }
                Ok(result) if best_effort => {
                    tracing::warn!(
                        container,
                        engine = engine.slug(),
                        exit_code = result.exit_code,
                        "the password change failed in the server; the stored one applies on the next rebuild"
                    );
                }
                Ok(result) => {
                    tracing::warn!(
                        container,
                        engine = engine.slug(),
                        exit_code = result.exit_code,
                        "the password change failed in the server"
                    );
                    return Err(ApiError::Upstream(format!(
                        "the password change failed in container '{container}' (exit code {})",
                        result.exit_code
                    )));
                }
                Err(e) if best_effort => {
                    tracing::warn!(container, engine = engine.slug(), error = ?e, "the password could not be changed in the server; the stored one applies on the next rebuild");
                }
                Err(e) => return Err(e),
            }
        }
    }

    // The row gets the new password, so that a rebuild starts the server with it.
    let encrypted = crypto::encrypt_value(state.encryption_key.as_deref(), &body.new_password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    S::edit(&state.db, &id, |row| row.set_password(encrypted))
        .await?
        .ok_or_else(|| missing::<S>(&id))?;
    let mut answer = serde_json::json!({ "ok": true });
    if probe_stale {
        answer["warning"] = serde_json::json!(
            "the password changed in the server, but its health probe was not told and still \
             reads the old one: the container reads unhealthy until the database is deployed"
        );
    }
    Ok(Json(answer))
}

/// `POST /{engine}/{id}/rebuild`: remove the container and queue a deploy that makes it again.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/rebuild",
    operation_id = "database_rebuild",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn rebuild<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Execute, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Execute).await?;
    let actor = crate::routers::actor_of(&auth);
    unaffected_by_disconnect(async move {
        let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
        let _ = ctx.docker().stop_container(&item.app_name, Some(5)).await;
        crate::routers::remove_container_if_present(ctx.docker(), &item.app_name).await?;
        enqueue_for::<S>(&state, &id, actor).await
    })
    .await
}

/// `POST /{engine}/{id}/reload`: stop the container and start it again.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/reload",
    operation_id = "database_reload",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn reload<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Execute).await?;
    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    stop_database(&ctx, S::ENGINE, &item).await?;
    start_database(&ctx, S::ENGINE, &item).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// The query of `GET /{engine}/{id}/logs`.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReadLogsParams {
    /// How many lines at most.
    #[serde(default = "default_tail")]
    pub tail: u64,
    /// Only lines at or after this time: RFC 3339, Unix time or a duration ago such as `2h`.
    pub since: Option<String>,
    /// Only lines at or before this time, in the same forms as `since`.
    pub until: Option<String>,
    /// A case-insensitive substring only matching lines have.
    pub search: Option<String>,
}

fn default_tail() -> u64 {
    100
}

/// `GET /{engine}/{id}/logs`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/logs",
    operation_id = "database_read_logs",
    tag = "database",
    params(("id" = String, Path), ReadLogsParams),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_logs<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<ReadLogsParams>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let range = LogRange::parse(params.tail, params.since.as_deref(), params.until.as_deref())?;
    let ctx = ServerContext::resolve(&state.db, item.server_id.as_deref()).await?;
    let stream = ctx.docker().container_logs_window(
        &item.app_name,
        range.docker_tail(),
        range.since_secs(),
        range.until_secs(),
    );
    let (window, _) = read_window(stream, range).await;
    ctx.close().await;
    let mut logs = window.lines.join("");
    if let Some(term) = params.search.as_deref().filter(|t| !t.is_empty()) {
        let lower = term.to_lowercase();
        logs = logs
            .lines()
            .filter(|l| l.to_lowercase().contains(&lower))
            .collect::<Vec<_>>()
            .join("\n");
    }
    Ok(Json(serde_json::json!({
        "logs": logs,
        "truncated": window.truncated,
        "first_timestamp": window.first_timestamp,
        "last_timestamp": window.last_timestamp,
    })))
}

/// The body of `POST /{engine}/{id}/move`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct MoveDatabaseRequest {
    /// The environment the database moves to.
    pub target_environment_id: String,
}

/// `POST /{engine}/{id}/move`: move the database to another environment.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/move",
    operation_id = "database_move_database",
    tag = "database",
    params(("id" = String, Path)),
    request_body = MoveDatabaseRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn move_database<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MoveDatabaseRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, resource_type(S::ENGINE))?;
    load_for::<S>(&auth, &state.db, &id, Action::Update).await?;
    super::ownership::environment(&auth, &state.db, &body.target_environment_id, Action::Create)
        .await?;
    S::edit(&state.db, &id, |row| row.set_environment_id(body.target_environment_id))
        .await?
        .ok_or_else(|| missing::<S>(&id))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// The body of `POST /{engine}/{id}/update`. Each engine takes the fields its row has room for.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = DatabaseUpdateRequest)]
pub struct UpdateDatabaseRequest {
    /// The service's own name, for the engines that have no database of their own.
    pub name: Option<String>,
    /// The database of its own, for the engines that have one.
    pub database_name: Option<String>,
    /// The application user, for the engines that have one.
    pub database_user: Option<String>,
    /// Docker image to run.
    pub docker_image: Option<String>,
    /// Free-form description.
    pub description: Option<String>,
    /// Container entrypoint override.
    pub command: Option<String>,
    /// Extra container arguments, where the engine keeps them.
    pub args: Option<serde_json::Value>,
    /// The engine's own configuration file; blank puts the engine's own back.
    pub config: Option<String>,
    /// The init scripts; `[]` removes them.
    #[schema(value_type = Option<Vec<InitScriptSchema>>)]
    pub init_scripts: Option<serde_json::Value>,
    /// Whether the server speaks TLS (P07.S03). Takes effect on the next deploy.
    pub enable_ssl: Option<bool>,
    /// What a client is told to ask of the connection (P07.S03).
    pub ssl_mode: Option<String>,
    /// Soft memory reservation (Docker format, e.g. "256m").
    pub memory_reservation: Option<String>,
    /// Hard memory limit (Docker format, e.g. "512m").
    pub memory_limit: Option<String>,
    /// Soft CPU reservation (e.g. "0.25").
    pub cpu_reservation: Option<String>,
    /// Hard CPU limit (e.g. "0.50").
    pub cpu_limit: Option<String>,
    /// The node `sqld` runs as.
    pub sqld_node: Option<String>,
    /// The gRPC address of the primary a replica follows.
    pub sqld_primary_url: Option<String>,
    pub external_grpc_port: Option<i32>,
    pub external_admin_port: Option<i32>,
    /// Target server ID.
    pub server_id: Option<String>,
    /// Target managed Docker network ID (null resets it to the default).
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub network_id: Option<Option<String>>,
    /// Redeploy after persisting the changes.
    #[serde(default)]
    pub redeploy: bool,
}

/// Refuse the fields of an update request that the engine's row has no room for.
fn check_update_fields(engine: Engine, body: &UpdateDatabaseRequest) -> Result<(), ApiError> {
    let unknown = |field: &str| {
        super::field_validation_error(
            field,
            format!("unknown field `{field}`: a {} database has none", engine.label()),
        )
    };
    let init_scripts_sent = body.init_scripts.as_ref().is_some_and(|raw| {
        parse_init_scripts(raw).map_or(true, |scripts: Vec<InitScript>| !scripts.is_empty())
    });
    for (field, has, sent) in [
        ("name", !engine.has_database_name(), body.name.is_some()),
        ("database_name", engine.has_database_name(), body.database_name.is_some()),
        ("database_user", engine.has_database_user(), body.database_user.is_some()),
        ("args", engine.has_args(), body.args.is_some()),
        (
            "config",
            engine.config().is_some(),
            body.config.as_deref().is_some_and(|config| !config.trim().is_empty()),
        ),
        ("init_scripts", engine.init_directory().is_some(), init_scripts_sent),
    ] {
        if !has && sent {
            return Err(unknown(field));
        }
    }
    if engine != Engine::Libsql
        && (body.sqld_node.is_some()
            || body.sqld_primary_url.is_some()
            || body.external_grpc_port.is_some()
            || body.external_admin_port.is_some())
    {
        return Err(unknown("sqld_node"));
    }
    check_clickhouse_user(engine, body.database_user.as_deref())?;
    if matches!(engine, Engine::Clickhouse | Engine::Sqlite)
        && let Some(name) = body.database_name.as_deref()
        && !is_plain_name(name)
    {
        return Err(super::field_validation_error(
            "database_name",
            "a ClickHouse or SQLite database is named by a letter or a digit, then letters, \
             digits, '.', '_' or '-'"
                .to_owned(),
        ));
    }
    Ok(())
}

/// `POST /{engine}/{id}/update`: change the image, the names, the resources or the target, and
/// redeploy when asked so that the changes take effect.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/update",
    operation_id = "database_update",
    tag = "database",
    params(("id" = String, Path)),
    request_body = UpdateDatabaseRequest,
    responses((status = OK, body = DatabaseResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateDatabaseRequest>,
) -> Result<Json<DatabaseResponse>, ApiError> {
    auth.require_permission(Action::Update, resource_type(S::ENGINE))?;
    let engine = S::ENGINE;
    check_update_fields(engine, &body)?;
    checked_tls(&state, engine, body.enable_ssl, body.ssl_mode.as_deref())?;
    let existing = load_for::<S>(&auth, &state.db, &id, Action::Update).await?;
    super::require_attach_to_server(
        &auth,
        body.server_id.as_deref(),
        existing.server_id.as_deref(),
    )?;

    let requested_network_id = match body.network_id.as_ref() {
        Some(opt) => opt.as_deref(),
        None => existing.network_id.as_deref(),
    };
    if let Some(server_id) = body.server_id.as_deref().map(str::trim).filter(|id| !id.is_empty())
        && existing.server_id.as_deref() != Some(server_id)
    {
        super::ownership::server(&auth, &state.db, server_id).await?;
    }
    let (resolved_server_id, resolved_network_id) =
        super::network::resolve_and_validate_target_network(
            &state.db,
            body.server_id.as_deref(),
            existing.server_id.as_deref(),
            requested_network_id,
        )
        .await?;

    let node = body.sqld_node.as_deref().map(sqld_node).transpose()?;
    if engine == Engine::Libsql {
        let replica = match body.sqld_node.as_deref() {
            Some(raw) => raw == "replica",
            None => matches!(existing.sqld_node, SqldNode::Replica),
        };
        check_replica(
            replica,
            body.sqld_primary_url.as_deref().or(existing.sqld_primary_url.as_deref()),
            body.external_grpc_port.or(existing.external_grpc_port),
        )?;
    }

    // The values that have to be valid before anything is written.
    let command =
        body.command.clone().map(|raw| super::validate_command("command", raw)).transpose()?;
    let args = body.args.clone().map(|raw| super::validate_args("args", raw)).transpose()?;
    let config =
        body.config.as_deref().map(|raw| checked_config(engine, raw)).transpose()?.flatten();
    let init_scripts = body
        .init_scripts
        .as_ref()
        .map(|raw| checked_init_scripts(engine, raw))
        .transpose()?
        .flatten();
    let memory_reservation = body
        .memory_reservation
        .clone()
        .map(|raw| super::validate_memory_limit("memory_reservation", raw))
        .transpose()?;
    let memory_limit = body
        .memory_limit
        .clone()
        .map(|raw| super::validate_memory_limit("memory_limit", raw))
        .transpose()?;
    let cpu_reservation = body
        .cpu_reservation
        .clone()
        .map(|raw| super::validate_cpu_limit("cpu_reservation", raw))
        .transpose()?;
    let cpu_limit = body
        .cpu_limit
        .clone()
        .map(|raw| super::validate_cpu_limit("cpu_limit", raw))
        .transpose()?;

    let existing_server_id = existing.server_id.clone();
    let redeploy = body.redeploy;
    let updated = S::edit(&state.db, &id, |row| {
        if body.server_id.is_some() || resolved_server_id != existing_server_id {
            row.set_server_id(resolved_server_id.clone());
        }
        if body.network_id.is_some() {
            row.set_network_id(resolved_network_id.clone());
        }
        if let Some(value) = body.name {
            row.set_name(value);
        }
        if let Some(value) = body.database_name {
            row.set_database_name(value);
        }
        if let Some(value) = body.database_user {
            row.set_database_user(value);
        }
        if let Some(value) = body.docker_image {
            row.set_docker_image(value);
        }
        if let Some(value) = body.description {
            row.set_description(Some(value));
        }
        if let Some(value) = command {
            row.set_command(value);
        }
        if let Some(value) = args {
            row.set_args(value);
        }
        if body.config.is_some() {
            row.set_config(config.clone());
        }
        if body.init_scripts.is_some() {
            row.set_init_scripts(init_scripts.clone());
        }
        if let Some(enabled) = body.enable_ssl {
            row.set_enable_ssl(enabled && engine.tls().is_some());
        }
        if let Some(mode) = body.ssl_mode {
            row.set_ssl_mode(mode.trim().to_owned());
        }
        if let Some(value) = memory_reservation {
            row.set_memory_reservation(value);
        }
        if let Some(value) = memory_limit {
            row.set_memory_limit(value);
        }
        if let Some(value) = cpu_reservation {
            row.set_cpu_reservation(value);
        }
        if let Some(value) = cpu_limit {
            row.set_cpu_limit(value);
        }
        if let Some(value) = node {
            row.set_sqld_node(value);
        }
        if let Some(value) = body.sqld_primary_url {
            row.set_sqld_primary_url(Some(value));
        }
        if let Some(value) = body.external_grpc_port {
            row.set_external_grpc_port(Some(value));
        }
        if let Some(value) = body.external_admin_port {
            row.set_external_admin_port(Some(value));
        }
    })
    .await?
    .ok_or_else(|| missing::<S>(&id))?;

    if redeploy {
        let _ = enqueue_for::<S>(&state, &id, crate::routers::actor_of(&auth)).await?;
    }
    Ok(Json(response(engine, updated)))
}

/// The CA of the server the database is on, or why there is none to give (P07.S03).
///
/// A database on the local host takes the CA kept under [`ca::LOCAL_SERVER_ID`], which its
/// first TLS deploy makes: the local host has no `server` row to hang one on, but needs one
/// all the same on a single-server install.
async fn database_ca(
    state: &AppState,
    item: &DatabaseRecord,
) -> Result<server_certificate::Model, ApiError> {
    let server_id = ca::ca_server_id(item.server_id.as_deref());
    ca::find_ca(&state.db, &server_id).await?.ok_or_else(|| {
        if server_id == ca::LOCAL_SERVER_ID {
            ApiError::NotFound(format!(
                "{} has no CA certificate yet: deploying it with TLS on makes one for the \
                 local host",
                item.app_name
            ))
        } else {
            ApiError::NotFound(format!(
                "the server of {} has no CA certificate; \
                 POST /servers/{server_id}/ca/generate makes one",
                item.app_name
            ))
        }
    })
}

/// `GET /{engine}/{id}/ca`: the certificate of the CA of the database's server, as a file, for a
/// client to trust when it checks the certificate of the database (P07.S03).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/ca",
    operation_id = "database_download_ca",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn download_ca<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<axum::response::Response, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let ca = database_ca(&state, &item).await?;

    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/x-pem-file"),
    );
    let attachment =
        format!("attachment; filename=\"{}\"", super::server_ca::file_name(ca.server_id.as_str()));
    headers.insert(
        axum::http::header::CONTENT_DISPOSITION,
        axum::http::HeaderValue::from_str(&attachment)
            .map_err(|e| ApiError::Internal(e.to_string()))?,
    );
    headers.insert(
        axum::http::header::X_CONTENT_TYPE_OPTIONS,
        axum::http::HeaderValue::from_static("nosniff"),
    );
    Ok((axum::http::StatusCode::OK, headers, axum::body::Body::from(ca.certificate))
        .into_response())
}

/// The CA of the database's server as the connection answer says where to find it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DatabaseConnectionCa {
    /// Where the CA is downloaded from.
    pub url: String,
    /// The file name a client keeps it under.
    pub file: String,
    /// The certificate itself, in PEM.
    pub certificate: String,
}

/// The certificate a database was issued, as the connection answer shows it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DatabaseConnectionCertificate {
    /// The name the certificate answers to.
    pub common_name: String,
    /// The names it answers to, its common name first.
    pub subject_alternative_names: Vec<String>,
    /// When it stops being valid, as RFC 3339.
    pub valid_until: String,
    /// When it was issued, as RFC 3339.
    pub issued_at: String,
}

/// `GET /{engine}/{id}/connection`: how to reach the database and where its CA is.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DatabaseConnectionResponse {
    /// The engine, as its slug names it.
    pub engine: String,
    /// Whether the server speaks TLS.
    pub enable_ssl: bool,
    /// What a client is told to ask of the connection.
    pub ssl_mode: String,
    /// The URL that reaches the container by its name on the shared network.
    pub internal_url: Option<String>,
    /// The URL that reaches the address of its server through the published port.
    pub external_url: Option<String>,
    /// Whether the password in the URLs is masked.
    pub masked: bool,
    /// Where the CA of the server is downloaded from, and the certificate itself.
    pub ca: Option<DatabaseConnectionCa>,
    /// The certificate the database was issued.
    pub certificate: Option<DatabaseConnectionCertificate>,
}

/// `GET /{engine}/{id}/connection`: how to reach the database (P07.S03).
///
/// `internal_url` goes to the container by its name on the shared network, and `external_url` to
/// the address of its server through the published port, where there is one. Where the server
/// speaks TLS each says which mode to ask for, and `ca` says where the CA of the server is
/// downloaded from, where the string says to keep it, and the certificate itself. A database
/// that speaks TLS through a listener is reached inside by the listener's name (P07.S22).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/connection",
    operation_id = "database_connection",
    tag = "database",
    params(("id" = String, Path)),
    responses((status = OK, body = DatabaseConnectionResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn connection<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DatabaseConnectionResponse>, ApiError> {
    auth.require_permission(Action::Read, resource_type(S::ENGINE))?;
    let engine = S::ENGINE;
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let sensitive = auth.can_read_sensitive();
    let password = if sensitive {
        crate::crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_password)
            .map_err(|e| {
                ApiError::Internal(format!("failed to decrypt the database password: {e}"))
            })?
    } else {
        oxploy_domain::permissions::URL_SECRET_MASK.to_owned()
    };
    let mode = SslMode::parse(item.ssl_mode.trim()).unwrap_or(SslMode::VerifyFull);
    let tls = (item.enable_ssl && engine.tls().is_some()).then_some(mode);
    let slug = engine.slug();
    let ca_url = format!("/{slug}/{id}/ca");

    // The listener speaks TLS for the database, so it is the one reached on the shared network,
    // and where TLS is on the port is the one that speaks it; where it is off, the engine's own.
    let internal_host = tls_listener(engine, &item).unwrap_or_else(|| item.app_name.clone());
    let internal_port =
        if tls.is_some() { engine.tls_port() } else { engine.internal_port().unwrap_or_default() };
    let internal = engine.connection_url(&ConnectionTarget {
        host: &internal_host,
        port: internal_port,
        user: item.database_user.as_deref().filter(|_| engine.has_database_user()),
        password: &password,
        database: item.database_name.as_deref().filter(|_| engine.has_database_name()),
        tls,
    });
    let mut external = None;
    let published_port = item
        .external_port
        .filter(|port| (1..=65535).contains(port))
        .and_then(|port| u16::try_from(port).ok());
    if let (Some(port), Some(server_id)) = (published_port, item.server_id.as_deref())
        && let Some(server) =
            oxploy_infra::db::services::core::find_server_by_id(&state.db, server_id).await?
    {
        external = engine.connection_url(&ConnectionTarget {
            host: &server.ip_address,
            port,
            user: item.database_user.as_deref().filter(|_| engine.has_database_user()),
            password: &password,
            database: item.database_name.as_deref().filter(|_| engine.has_database_name()),
            tls,
        });
    }

    let ca = match database_ca(&state, &item).await {
        Ok(ca) => Some(DatabaseConnectionCa {
            url: ca_url,
            file: CA_FILE.to_owned(),
            certificate: ca.certificate,
        }),
        // No CA to offer: a database on the local host has none by
        // construction (`database_ca` answers BadRequest for it), and a
        // server whose CA was not made yet answers NotFound. Neither stops
        // the read answering its URLs; only the download does.
        Err(ApiError::NotFound(_) | ApiError::BadRequest(_)) => None,
        Err(e) => return Err(e),
    };
    let certificate = ca::find_issued(
        &state.db,
        &ca::ca_server_id(item.server_id.as_deref()),
        "database",
        &item.id,
    )
    .await?;
    let certificate =
        certificate.map(super::server_ca::IssuedCertificate::of).transpose()?.map(|issued| {
            DatabaseConnectionCertificate {
                common_name: issued.common_name,
                subject_alternative_names: issued.subject_alternative_names,
                valid_until: issued.valid_until,
                issued_at: issued.issued_at,
            }
        });
    Ok(Json(DatabaseConnectionResponse {
        engine: slug.to_owned(),
        enable_ssl: tls.is_some(),
        ssl_mode: mode.as_str().to_owned(),
        internal_url: internal,
        external_url: external,
        masked: !sensitive,
        ca,
        certificate,
    }))
}

/// What the one page of a database needs to know about its engine (P17.S05). Every engine has
/// an entry, so a database of an engine added since is served by the same page.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EngineDescription {
    /// The name of the engine on the wire: its route is `/{slug}/{id}`.
    pub slug: String,
    /// The engine as its name is written for people.
    pub label: String,
    /// The image a database of the engine runs when none was chosen.
    pub default_image: String,
    /// The port the engine listens on inside its container, which a published port is
    /// forwarded to. Left out where the engine is a file and has none.
    pub internal_port: Option<u16>,
    /// Whether a database of the engine has a database of its own.
    pub has_database_name: bool,
    /// Whether a database of the engine has an application user.
    pub has_database_user: bool,
    /// Whether the image makes a superuser beside the application user.
    pub has_root_password: bool,
    /// Whether the engine keeps extra arguments for its container.
    pub has_args: bool,
    /// Where the engine mounts its configuration file, where it has one.
    pub config_path: Option<&'static str>,
    /// The file ends the image runs as init scripts on its first start, where it runs any.
    pub init_script_extensions: Option<Vec<&'static str>>,
    /// Whether the server can be made to speak TLS.
    pub tls: bool,
    /// Whether every key of the database can be flushed.
    pub flush: bool,
    /// Whether a dump is imported into a database of the engine.
    pub import: bool,
    /// Whether `POST /backups` takes the engine as its `service_type`.
    pub backup: bool,
    /// Whether the server has logical databases and users to list, make, grant and drop.
    pub admin: bool,
    /// Whether the top queries of the database can be read.
    pub query_stats: bool,
    /// Whether a backup of the database can keep a continuous archive of WAL.
    pub wal_archiving: bool,
}

/// `engine` as [`EngineDescription`] says it.
fn describe(engine: Engine) -> EngineDescription {
    EngineDescription {
        slug: engine.slug().to_owned(),
        label: engine.label().to_owned(),
        default_image: engine.default_image().to_owned(),
        internal_port: engine.internal_port(),
        has_database_name: engine.has_database_name(),
        has_database_user: engine.has_database_user(),
        has_root_password: engine.has_root_password(),
        has_args: engine.has_args(),
        config_path: engine.config().map(|config| config.path),
        init_script_extensions: engine
            .init_directory()
            .map(|directory| directory.extensions.to_vec()),
        tls: engine.tls().is_some(),
        flush: flush_command(engine).is_ok(),
        import: refuse_without_dump_tool(engine).is_ok(),
        backup: engine.dump().is_some(),
        admin: super::database_admin::Family::of(engine).is_ok(),
        query_stats: engine.is_postgres(),
        wal_archiving: engine == Engine::Postgres,
    }
}

/// `GET /database-engines`: every engine as its databases' one page shows them (P17.S05). The
/// answer holds nothing of any tenant, so it takes a signed-in caller and no right.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/database-engines",
    operation_id = "database_describe_engines",
    tag = "database",
    responses((status = OK, body = Vec<EngineDescription>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn describe_engines(_auth: AuthUser) -> Result<Json<Vec<EngineDescription>>, ApiError> {
    Ok(Json(Engine::ALL.into_iter().map(describe).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn work_goes_on_after_the_request_is_dropped() {
        let (started, has_started) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let (finished, has_finished) = tokio::sync::oneshot::channel();
        let request = tokio::spawn(unaffected_by_disconnect(async move {
            let _ = started.send(());
            let _ = released.await;
            let _ = finished.send(());
            Ok(())
        }));
        has_started.await.expect("the work started");
        request.abort();
        assert!(request.await.is_err_and(|e| e.is_cancelled()));
        let _ = release.send(());
        has_finished.await.expect("the work finished");
    }

    // ---------- J-19: change_password ALTER SQL (user resolution + escaping) ----------

    #[test]
    fn alter_password_sql_targets_the_configured_database_user() {
        let sql = build_alter_password_sql("a2user", "F2c2NewPass123!");
        assert!(
            sql.starts_with(r#"ALTER USER "a2user" WITH PASSWORD '"#),
            "must ALTER the container's real configured user, got: {sql}"
        );
        assert!(!sql.contains(r#""postgres""#));
        assert!(sql.ends_with("';"));
    }

    #[test]
    fn alter_password_sql_escapes_adversarial_password_and_role() {
        // Password metacharacters must stay inside the SQL string literal.
        let sql = build_alter_password_sql("a2user", "p'w\"; touch /tmp/x; #");
        assert!(sql.contains(r#"WITH PASSWORD 'p''w"; touch /tmp/x; #';"#), "got: {sql}");
        // Embedded double quotes in the role must be `""`-doubled.
        let sql2 = build_alter_password_sql("us\"er", "pw");
        assert!(sql2.contains(r#"ALTER USER "us""er" WITH PASSWORD 'pw';"#), "got: {sql2}");
    }
}
