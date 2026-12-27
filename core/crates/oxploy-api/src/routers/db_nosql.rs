//! The MongoDB and Redis data editors (P22.S02, DEV-003 and DEV-004).
//!
//! MongoDB is reached with mongosh inside its container: a collection and
//! document browser, and a shell runner classifying a script as a read or
//! a write by the methods it names. The Redis family is reached with its
//! CLI inside its container: browsing goes through SCAN -- KEYS is banned
//! outright, in the runner and everywhere else -- values are read by type
//! with their TTL, commands run through the same read/write classification
//! as SQL, and the monitor streams for a bounded number of seconds under
//! editor access, because a command stream can carry secrets.
//!
//! The access rules and the audit log are the SQL editor's (P22.S01):
//! reading needs read access, writing needs update, and every run is
//! logged redacted with its status and duration.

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
use oxploy_domain::command::parse_command;
use oxploy_domain::devtools::{RedisAccess, mongo_writes, redis_access, redis_banned};
use oxploy_domain::permissions::Action;
use oxploy_infra::databases::{DatabaseRecord, Engine, EngineStore};
use oxploy_infra::docker::{ExecChunk, ExecOutput, ExecResult};
use oxploy_infra::server::ServerContext;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::database::{load_for, resource_type};
use super::db_browser::{LogInput, log_query};

/// The outer bound on one editor execution, backing the 15-second rule.
const OUTER_TIMEOUT: Duration = Duration::from_secs(20);

fn duration_ms(started: Instant) -> i32 {
    i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX)
}

#[allow(clippy::too_many_arguments)]
fn log_entry(
    engine: Engine,
    item: &DatabaseRecord,
    database: Option<String>,
    auth: &AuthUser,
    kind: &str,
    command: &str,
    access: &str,
    status: &str,
    started: Instant,
) -> LogInput {
    LogInput {
        engine: engine.slug().to_owned(),
        resource_type: resource_type(engine).to_string(),
        resource_id: item.id.clone(),
        database_name: database,
        user_id: auth.user_id(),
        kind: kind.to_owned(),
        command: command.to_owned(),
        access: access.to_owned(),
        status: status.to_owned(),
        rows_returned: None,
        rows_affected: None,
        duration_ms: duration_ms(started),
    }
}

async fn log_best_effort(state: &AppState, entry: LogInput) {
    if let Err(error) = log_query(state, entry).await {
        tracing::warn!(error = ?error, "the query log could not be written");
    }
}

fn truncate_text(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        text.to_owned()
    } else {
        let kept: String = text.chars().take(cap).collect();
        format!("{kept}…")
    }
}

// -------------------------------------------------------------------- Mongo

struct MongoClient {
    ctx: ServerContext,
    container: String,
    user: String,
    password: String,
}

impl MongoClient {
    pub(crate) async fn open(
        state: &AppState,
        engine: Engine,
        item: &DatabaseRecord,
    ) -> Result<Self, ApiError> {
        if engine != Engine::Mongo {
            return Err(ApiError::BadRequest(format!(
                "{} is not a MongoDB database",
                engine.label()
            )));
        }
        let password =
            crypto::decrypt_value(state.encryption_key.as_deref(), &item.database_password)
                .map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(Self {
            ctx: state.resolve_server(item.server_id.as_deref()).await?,
            container: item.app_name.clone(),
            user: item.database_user.clone().unwrap_or_else(|| "admin".to_owned()),
            password,
        })
    }

    async fn eval(&self, script: &str) -> Result<ExecResult, ApiError> {
        let argv = [
            "mongosh",
            "--quiet",
            "--host",
            "127.0.0.1",
            "--port",
            "27017",
            "-u",
            self.user.as_str(),
            "-p",
            self.password.as_str(),
            "--authenticationDatabase",
            "admin",
        ];
        let run = self.ctx.docker().exec_with_stdin(&self.container, &argv, &[], script.as_bytes());
        match tokio::time::timeout(OUTER_TIMEOUT, run).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(error)) => Err(ApiError::from(error)),
            Err(_) => Err(ApiError::Upstream(
                "the shell run exceeded the 15-second timeout and was stopped".to_owned(),
            )),
        }
    }
}

fn checked_mongo_database(raw: Option<&str>) -> Result<String, ApiError> {
    let name = raw.map(str::trim).filter(|value| !value.is_empty()).unwrap_or("admin");
    if name.len() > 63
        || !name.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
    {
        return Err(ApiError::BadRequest(format!(
            "database {name:?} holds letters, digits, _, - or ."
        )));
    }
    Ok(name.to_owned())
}

fn checked_collection(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if name.is_empty()
        || name.chars().count() > 120
        || name.starts_with("system.")
        || name.chars().any(|ch| ch.is_control() || ch == '$')
    {
        return Err(ApiError::BadRequest(format!(
            "collection {name:?} is not a name a browser page can open"
        )));
    }
    Ok(name.to_owned())
}

fn js_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned())
}

#[derive(Debug, Deserialize)]
pub struct MongoDatabaseParam {
    pub database: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MongoDocumentsParam {
    pub database: Option<String>,
    pub collection: Option<String>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MongoRunRequest {
    pub database: Option<String>,
    pub script: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MongoRunResponse {
    pub access: &'static str,
    pub output: String,
    pub duration_ms: i32,
}

async fn open_mongo<S: EngineStore>(
    auth: &AuthUser,
    state: &AppState,
    id: &str,
    action: Action,
) -> Result<(DatabaseRecord, MongoClient), ApiError> {
    auth.require_permission(action, resource_type(S::ENGINE))?;
    let item = load_for::<S>(auth, &state.db, id, action).await?;
    let client = MongoClient::open(state, S::ENGINE, &item).await?;
    Ok((item, client))
}

/// GET /mongo/{id}/mongo/collections: the collections of one database.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/mongo/collections",
    params(("id" = String, Path)),
    operation_id = "db_nosql_list_collections",
    tag = "database",
    responses((status = OK, body = Vec<String>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_collections<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<MongoDatabaseParam>,
) -> Result<Json<Vec<String>>, ApiError> {
    let (item, client) = open_mongo::<S>(&auth, &state, &id, Action::Read).await?;
    let database = checked_mongo_database(params.database.as_deref())?;
    let started = Instant::now();
    let script = format!(
        "print(db.getSiblingDB({}).getCollectionNames().join(String.fromCharCode(10)))\n",
        js_string(&database)
    );
    let output = client.eval(&script).await?;
    if output.exit_code != 0 {
        log_best_effort(
            &state,
            log_entry(
                S::ENGINE,
                &item,
                Some(database),
                &auth,
                "mongo",
                &script,
                "read",
                "error",
                started,
            ),
        )
        .await;
        return Err(ApiError::Upstream(format!(
            "mongosh could not list the collections (exit code {})",
            output.exit_code
        )));
    }
    let names = output
        .stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    log_best_effort(
        &state,
        log_entry(
            S::ENGINE,
            &item,
            Some(database),
            &auth,
            "mongo",
            &script,
            "read",
            "success",
            started,
        ),
    )
    .await;
    Ok(Json(names))
}

/// GET /mongo/{id}/mongo/documents: one page of a collection and its
/// total count.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/mongo/documents",
    params(("id" = String, Path)),
    operation_id = "db_nosql_list_documents",
    tag = "database",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_documents<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<MongoDocumentsParam>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (item, client) = open_mongo::<S>(&auth, &state, &id, Action::Read).await?;
    let database = checked_mongo_database(params.database.as_deref())?;
    let collection = checked_collection(params.collection.as_deref().unwrap_or_default())?;
    let page = params.page.unwrap_or(1).max(1);
    let page_size = params.page_size.unwrap_or(50).clamp(1, 1_000);
    let skip = (page - 1).saturating_mul(page_size);
    let started = Instant::now();
    let script = format!(
        "const c = db.getSiblingDB({}).getCollection({}); const oxCount = c.countDocuments(); const oxDocs = c.find().skip({skip}).limit({page_size}).toArray(); print(\"OXCOUNT:\" + JSON.stringify(oxCount)); print(\"OXDOCS:\" + JSON.stringify(oxDocs));\n",
        js_string(&database),
        js_string(&collection)
    );
    let output = client.eval(&script).await?;
    if output.exit_code != 0 {
        log_best_effort(
            &state,
            log_entry(
                S::ENGINE,
                &item,
                Some(database),
                &auth,
                "mongo",
                &script,
                "read",
                "error",
                started,
            ),
        )
        .await;
        return Err(ApiError::Upstream(format!(
            "mongosh could not read the documents (exit code {})",
            output.exit_code
        )));
    }
    let text = output.stdout.clone();
    let mut count: Option<i64> = None;
    let mut documents = serde_json::Value::Null;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("OXCOUNT:") {
            count = serde_json::from_str::<i64>(rest.trim())
                .ok()
                .or_else(|| rest.trim().parse::<i64>().ok());
        } else if let Some(rest) = trimmed.strip_prefix("OXDOCS:") {
            documents = serde_json::from_str::<serde_json::Value>(rest.trim())
                .unwrap_or(serde_json::Value::Null);
        }
    }
    if documents.is_null()
        && let (Some(start), Some(end)) = (text.find('['), text.rfind(']'))
        && end >= start
    {
        documents = serde_json::from_str::<serde_json::Value>(&text[start..=end])
            .unwrap_or(serde_json::Value::Null);
    }
    log_best_effort(
        &state,
        log_entry(
            S::ENGINE,
            &item,
            Some(database.clone()),
            &auth,
            "mongo",
            &script,
            "read",
            "success",
            started,
        ),
    )
    .await;
    Ok(Json(serde_json::json!({
        "database": database,
        "collection": collection,
        "count": count,
        "documents": documents,
        "page": page,
        "page_size": page_size,
    })))
}

/// POST /mongo/{id}/mongo/run: run one mongosh script. A script that
/// writes needs update access.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/mongo/run",
    params(("id" = String, Path)),
    operation_id = "db_nosql_run_mongo",
    tag = "database",
    request_body = Object,
    responses((status = OK, body = MongoRunResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_mongo<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MongoRunRequest>,
) -> Result<Json<MongoRunResponse>, ApiError> {
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let database = checked_mongo_database(body.database.as_deref())?;
    let script = body.script.trim();
    if script.is_empty() || script.chars().count() > 100_000 {
        return Err(ApiError::BadRequest("script is between 1 and 100000 characters".to_owned()));
    }
    let writes = mongo_writes(script);
    let needed = if writes { Action::Update } else { Action::Read };
    let started = Instant::now();
    if let Err(error) = auth
        .require_permission(needed, resource_type(S::ENGINE))
        .and_then(|()| auth.require_environment_access(&item.environment_id, needed))
    {
        log_best_effort(
            &state,
            log_entry(
                S::ENGINE,
                &item,
                Some(database),
                &auth,
                "mongo",
                script,
                if writes { "write" } else { "read" },
                "denied",
                started,
            ),
        )
        .await;
        return Err(error);
    }
    let client = MongoClient::open(&state, S::ENGINE, &item).await?;
    let prefixed = format!("db = db.getSiblingDB({});\n{script}\n", js_string(&database));
    let output = client.eval(&prefixed).await?;
    let access: &'static str = if writes { "write" } else { "read" };
    if output.exit_code != 0 {
        log_best_effort(
            &state,
            log_entry(
                S::ENGINE,
                &item,
                Some(database),
                &auth,
                "mongo",
                script,
                access,
                "error",
                started,
            ),
        )
        .await;
        return Err(ApiError::Upstream(format!(
            "mongosh refused the script (exit code {})",
            output.exit_code
        )));
    }
    let text = output.stdout.clone();
    log_best_effort(
        &state,
        log_entry(
            S::ENGINE,
            &item,
            Some(database),
            &auth,
            "mongo",
            script,
            access,
            "success",
            started,
        ),
    )
    .await;
    Ok(Json(MongoRunResponse {
        access,
        output: truncate_text(&text, 65_536),
        duration_ms: duration_ms(started),
    }))
}

// -------------------------------------------------------------------- Redis

pub(crate) struct RedisClient {
    ctx: ServerContext,
    container: String,
    cli: &'static str,
    password: String,
}

impl RedisClient {
    pub(crate) async fn open_for_record(
        state: &AppState,
        engine: Engine,
        server_id: Option<&str>,
        app_name: &str,
        database_password: &str,
    ) -> Result<Self, ApiError> {
        let cli = match engine {
            Engine::Redis | Engine::Keydb | Engine::Dragonfly => "redis-cli",
            Engine::Valkey => "valkey-cli",
            other => {
                return Err(ApiError::BadRequest(format!(
                    "{} is not a Redis-family database",
                    other.label()
                )));
            }
        };
        let password = crypto::decrypt_value(state.encryption_key.as_deref(), database_password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(Self {
            ctx: state.resolve_server(server_id).await?,
            container: app_name.to_owned(),
            cli,
            password,
        })
    }

    pub(crate) async fn open(
        state: &AppState,
        engine: Engine,
        item: &DatabaseRecord,
    ) -> Result<Self, ApiError> {
        Self::open_for_record(
            state,
            engine,
            item.server_id.as_deref(),
            &item.app_name,
            &item.database_password,
        )
        .await
    }

    fn argv(&self, words: &[String], raw: bool) -> Vec<String> {
        let mut argv = vec![
            self.cli.to_owned(),
            "-h".to_owned(),
            "127.0.0.1".to_owned(),
            "-p".to_owned(),
            "6379".to_owned(),
        ];
        if raw {
            argv.push("--raw".to_owned());
        }
        argv.extend(words.iter().cloned());
        argv
    }

    fn env(&self) -> [(&'static str, &str); 1] {
        // The CLI reads its auth from the environment, so the password is
        // on no command line.
        [("REDISCLI_AUTH", self.password.as_str())]
    }

    pub(crate) async fn run(&self, words: &[String]) -> Result<ExecOutput, ApiError> {
        let argv = self.argv(words, true);
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let env = self.env();
        let run = self.ctx.docker().exec_output(&self.container, &refs, &env);
        match tokio::time::timeout(OUTER_TIMEOUT, run).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(error)) => Err(ApiError::from(error)),
            Err(_) => Err(ApiError::Upstream(
                "the command exceeded the 15-second timeout and was stopped".to_owned(),
            )),
        }
    }

    pub(crate) async fn run_text(&self, words: &[String]) -> Result<String, ApiError> {
        let output = self.run(words).await?;
        if output.exit_code != 0 {
            let detail: String = output.stderr.chars().take(300).collect();
            return Err(ApiError::Upstream(format!(
                "the Redis server refused the command (exit code {}): {}",
                output.exit_code,
                detail.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

async fn open_redis<S: EngineStore>(
    auth: &AuthUser,
    state: &AppState,
    id: &str,
    action: Action,
) -> Result<(DatabaseRecord, RedisClient), ApiError> {
    auth.require_permission(action, resource_type(S::ENGINE))?;
    let item = load_for::<S>(auth, &state.db, id, action).await?;
    let client = RedisClient::open(state, S::ENGINE, &item).await?;
    Ok((item, client))
}

#[derive(Debug, Deserialize)]
pub struct RedisKeysParam {
    pub cursor: Option<u64>,
    pub pattern: Option<String>,
    pub count: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct RedisMonitorParam {
    pub seconds: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedisRunRequest {
    pub command: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RedisRunResponse {
    pub access: &'static str,
    pub output: String,
    pub duration_ms: i32,
}

/// GET /{engine}/{id}/redis/keys: one SCAN page of the keyspace. This is
/// the only way the editor lists keys; KEYS never runs (P22.S02).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/redis/keys",
    params(("id" = String, Path)),
    operation_id = "db_nosql_scan_keys",
    tag = "database",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn scan_keys<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<RedisKeysParam>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (item, client) = open_redis::<S>(&auth, &state, &id, Action::Read).await?;
    let cursor = params.cursor.unwrap_or(0);
    let count = params.count.unwrap_or(100).clamp(1, 1_000);
    let pattern = params.pattern.clone().unwrap_or_else(|| "*".to_owned());
    if pattern.chars().count() > 200 || pattern.contains('\n') {
        return Err(ApiError::BadRequest("pattern is at most 200 characters".to_owned()));
    }
    let started = Instant::now();
    let words: Vec<String> = vec![
        "--scan".to_owned(),
        "--cursor".to_owned(),
        cursor.to_string(),
        "--pattern".to_owned(),
        pattern.clone(),
        "--count".to_owned(),
        count.to_string(),
    ];
    // SCAN goes through the argv builder with the scan flags in place of a
    // command: the client prints the next cursor, then one key a line.
    let argv = {
        let mut a = vec![
            client.cli.to_owned(),
            "-h".to_owned(),
            "127.0.0.1".to_owned(),
            "-p".to_owned(),
            "6379".to_owned(),
        ];
        a.extend(words.iter().cloned());
        a
    };
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let env = client.env();
    let run = client.ctx.docker().exec_output(&client.container, &refs, &env);
    let output = match tokio::time::timeout(OUTER_TIMEOUT, run).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => return Err(ApiError::from(error)),
        Err(_) => {
            return Err(ApiError::Upstream(
                "the SCAN exceeded the timeout and was stopped".to_owned(),
            ));
        }
    };
    let command_text = format!("SCAN cursor={cursor} pattern={pattern} count={count}");
    if output.exit_code != 0 {
        log_best_effort(
            &state,
            log_entry(
                S::ENGINE,
                &item,
                None,
                &auth,
                "redis",
                &command_text,
                "read",
                "error",
                started,
            ),
        )
        .await;
        return Err(ApiError::Upstream(format!(
            "the Redis server refused the SCAN (exit code {})",
            output.exit_code
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut lines = text.lines();
    let next_cursor = lines.next().unwrap_or("0").trim().to_owned();
    let keys: Vec<String> = lines.map(str::to_owned).collect();
    log_best_effort(
        &state,
        log_entry(
            S::ENGINE,
            &item,
            None,
            &auth,
            "redis",
            &command_text,
            "read",
            "success",
            started,
        ),
    )
    .await;
    Ok(Json(serde_json::json!({
        "cursor": next_cursor,
        "keys": keys,
        "complete": next_cursor == "0",
    })))
}

fn words_of(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

/// GET /{engine}/{id}/redis/keys/{key}: the type, TTL and value of one
/// key, read the way its type asks.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/redis/keys/{key}",
    params(("id" = String, Path), ("key" = String, Path)),
    operation_id = "db_nosql_key_detail",
    tag = "database",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn key_detail<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, key)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (item, client) = open_redis::<S>(&auth, &state, &id, Action::Read).await?;
    if key.is_empty() || key.chars().count() > 512 {
        return Err(ApiError::BadRequest("key is between 1 and 512 characters".to_owned()));
    }
    let started = Instant::now();
    let key_type = client.run_text(&words_of(&["TYPE", &key])).await?.trim().to_owned();
    let ttl_raw = client.run_text(&words_of(&["TTL", &key])).await?;
    let ttl: Option<i64> = ttl_raw.trim().parse::<i64>().ok();
    let mut truncated = false;
    let value: serde_json::Value = match key_type.as_str() {
        "string" => {
            let got = client.run_text(&words_of(&["GET", &key])).await?;
            let text = got.trim_end_matches('\n');
            if text.chars().count() > 10_000 {
                truncated = true;
            }
            serde_json::Value::String(truncate_text(text, 10_000))
        }
        "hash" => {
            let all = client.run_text(&words_of(&["HGETALL", &key])).await?;
            let lines: Vec<&str> = all.lines().collect();
            let mut map = serde_json::Map::new();
            let mut index = 0;
            while index + 1 < lines.len() {
                map.insert(
                    lines[index].to_owned(),
                    serde_json::Value::String(lines[index + 1].to_owned()),
                );
                index += 2;
            }
            serde_json::Value::Object(map)
        }
        "list" => {
            let range = client.run_text(&words_of(&["LRANGE", &key, "0", "999"])).await?;
            serde_json::json!(range.lines().map(str::to_owned).collect::<Vec<_>>())
        }
        "set" => {
            let members = client.run_text(&words_of(&["SMEMBERS", &key])).await?;
            serde_json::json!(members.lines().map(str::to_owned).collect::<Vec<_>>())
        }
        "zset" => {
            let range =
                client.run_text(&words_of(&["ZRANGE", &key, "0", "999", "WITHSCORES"])).await?;
            let lines: Vec<&str> = range.lines().collect();
            let mut entries = Vec::new();
            let mut index = 0;
            while index + 1 < lines.len() {
                entries.push(serde_json::json!({
                    "member": lines[index],
                    "score": lines[index + 1],
                }));
                index += 2;
            }
            serde_json::Value::Array(entries)
        }
        "stream" => {
            let range =
                client.run_text(&words_of(&["XRANGE", &key, "-", "+", "COUNT", "100"])).await?;
            serde_json::json!(range.lines().map(str::to_owned).collect::<Vec<_>>())
        }
        "none" => serde_json::Value::Null,
        other => {
            serde_json::json!({ "note": format!("values of type {other} are read with the command runner") })
        }
    };
    log_best_effort(
        &state,
        log_entry(
            S::ENGINE,
            &item,
            None,
            &auth,
            "redis",
            &format!("TYPE {key}"),
            "read",
            "success",
            started,
        ),
    )
    .await;
    Ok(Json(serde_json::json!({
        "key": key,
        "type": key_type,
        "ttl": ttl,
        "value": value,
        "truncated": truncated,
    })))
}

/// POST /{engine}/{id}/redis/run: run one command. KEYS is refused
/// outright; a write (and MONITOR, which is directed to the monitor
/// endpoint) needs update access.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/postgres/{id}/redis/run",
    params(("id" = String, Path)),
    operation_id = "db_nosql_run_redis",
    tag = "database",
    request_body = Object,
    responses((status = OK, body = RedisRunResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_redis_command<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RedisRunRequest>,
) -> Result<Json<RedisRunResponse>, ApiError> {
    let item = load_for::<S>(&auth, &state.db, &id, Action::Read).await?;
    let words = parse_command(body.command.trim())
        .map_err(|error| ApiError::BadRequest(format!("the command could not be read: {error}")))?;
    if words.is_empty() {
        return Err(ApiError::BadRequest("command is not empty".to_owned()));
    }
    let started = Instant::now();
    if redis_banned(&words) {
        log_best_effort(
            &state,
            log_entry(
                S::ENGINE,
                &item,
                None,
                &auth,
                "redis",
                &body.command,
                "write",
                "denied",
                started,
            ),
        )
        .await;
        return Err(ApiError::BadRequest(
            "KEYS is not run in the editor: it walks the whole keyspace. Browse keys with the SCAN browser instead"
                .to_owned(),
        ));
    }
    let access_kind = redis_access(&words);
    if access_kind == RedisAccess::Monitor {
        return Err(ApiError::BadRequest(
            "MONITOR runs from the monitor endpoint, for a bounded number of seconds".to_owned(),
        ));
    }
    let writes = access_kind == RedisAccess::Write;
    let needed = if writes { Action::Update } else { Action::Read };
    if let Err(error) = auth
        .require_permission(needed, resource_type(S::ENGINE))
        .and_then(|()| auth.require_environment_access(&item.environment_id, needed))
    {
        log_best_effort(
            &state,
            log_entry(
                S::ENGINE,
                &item,
                None,
                &auth,
                "redis",
                &body.command,
                if writes { "write" } else { "read" },
                "denied",
                started,
            ),
        )
        .await;
        return Err(error);
    }
    let client = RedisClient::open(&state, S::ENGINE, &item).await?;
    let output = client.run(&words).await?;
    let access: &'static str = if writes { "write" } else { "read" };
    if output.exit_code != 0 {
        log_best_effort(
            &state,
            log_entry(
                S::ENGINE,
                &item,
                None,
                &auth,
                "redis",
                &body.command,
                access,
                "error",
                started,
            ),
        )
        .await;
        let detail: String = output.stderr.chars().take(300).collect();
        return Err(ApiError::Upstream(format!(
            "the Redis server refused the command (exit code {}): {}",
            output.exit_code,
            detail.trim()
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    log_best_effort(
        &state,
        log_entry(
            S::ENGINE,
            &item,
            None,
            &auth,
            "redis",
            &body.command,
            access,
            "success",
            started,
        ),
    )
    .await;
    Ok(Json(RedisRunResponse {
        access,
        output: truncate_text(&text, 65_536),
        duration_ms: duration_ms(started),
    }))
}

/// GET /{engine}/{id}/redis/monitor: the live command stream for a bounded
/// number of seconds. Editor access only.
///
/// Cancellation safety: the deadline arm drops the pending next_chunk
/// read, which can lose the chunk being read; the exec itself is then
/// ended with the tagged-exec signal, so nothing keeps running.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/postgres/{id}/redis/monitor",
    params(("id" = String, Path)),
    operation_id = "db_nosql_redis_monitor",
    tag = "database",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn redis_monitor<S: EngineStore>(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<RedisMonitorParam>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (item, client) = open_redis::<S>(&auth, &state, &id, Action::Update).await?;
    let seconds = params.seconds.unwrap_or(10).clamp(1, 30);
    let started = Instant::now();
    let tag = format!("ox-redis-monitor-{}", auth.user_id());
    let argv = client.argv(&words_of(&["MONITOR"]), false);
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let mut exec = client
        .ctx
        .docker()
        .start_exec_tagged(&client.container, &refs, &tag)
        .await
        .map_err(ApiError::from)?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut buffer = String::new();
    let mut lines: Vec<String> = Vec::new();
    let mut truncated = false;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, exec.next_chunk()).await {
            Ok(Ok(Some(ExecChunk::Stdout(bytes)))) => {
                buffer.push_str(&String::from_utf8_lossy(&bytes));
                while let Some(at) = buffer.find('\n') {
                    let line: String = buffer.drain(..=at).collect();
                    if lines.len() >= 1_000 {
                        truncated = true;
                    } else {
                        lines.push(line.trim().to_owned());
                    }
                }
                if buffer.chars().count() > 65_536 {
                    truncated = true;
                    buffer.clear();
                }
            }
            Ok(Ok(Some(ExecChunk::Stderr(_)))) => {}
            Ok(Ok(None)) | Err(_) => break,
            Ok(Err(error)) => {
                client.ctx.docker().stop_tagged_exec(&client.container, exec.id(), &tag).await;
                return Err(ApiError::from(error));
            }
        }
    }
    if !buffer.trim().is_empty() && lines.len() < 1_000 {
        lines.push(buffer.trim().to_owned());
    }
    client.ctx.docker().stop_tagged_exec(&client.container, exec.id(), &tag).await;
    log_best_effort(
        &state,
        log_entry(S::ENGINE, &item, None, &auth, "redis", "MONITOR", "monitor", "success", started),
    )
    .await;
    Ok(Json(serde_json::json!({
        "seconds": seconds,
        "lines": lines,
        "truncated": truncated,
    })))
}

/// The routes of the NoSQL editors, beside every engine's own.
pub fn routes<S: EngineStore>() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/{id}/mongo/collections", get(list_collections::<S>))
        .route("/{id}/mongo/documents", get(list_documents::<S>))
        .route("/{id}/mongo/run", post(run_mongo::<S>))
        .route("/{id}/redis/keys", get(scan_keys::<S>))
        .route("/{id}/redis/keys/{key}", get(key_detail::<S>))
        .route("/{id}/redis/run", post(run_redis_command::<S>))
        .route("/{id}/redis/monitor", get(redis_monitor::<S>))
}
