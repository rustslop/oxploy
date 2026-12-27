//! The external plugin system (P22.S06, DEV-012). The threat model and the
//! protocol are written first, in docs/plugins.md.
//!
//! A plugin is a separate process: the panel spawns its declared command
//! by argument vector (never a shell), with a cleared environment holding
//! only its loopback port, a per-start callback token and the panel
//! callback address. The supervisor waits for its /health answer, keeps
//! the child outside the panel process, and kills it on stop -- a killed
//! plugin is a 502 on its routes, never a sick panel. Signed-in callers
//! reach a plugin under /x/<name>/... through the panel proxy, which
//! refuses a plugin that did not declare the http:proxy permission.
//! Callbacks check the per-start token and the declared permission.

#![allow(missing_docs)]

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use oxploy_domain::command::parse_command;
use oxploy_domain::devtools::validate_plugin_manifest;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::plugin;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::{AuthUser, MaybeAuthUser};
use crate::state::AppState;

fn now() -> chrono::NaiveDateTime {
    chrono::Utc::now().naive_utc()
}

struct Running {
    child: Child,
    port: u16,
    token: String,
}

fn supervisor() -> &'static Mutex<HashMap<String, Running>> {
    static SUPERVISOR: OnceLock<Mutex<HashMap<String, Running>>> = OnceLock::new();
    SUPERVISOR.get_or_init(|| Mutex::new(HashMap::new()))
}

fn make_token() -> String {
    let mut bytes = [0u8; 32];
    use rand::RngCore;
    rand::rng().fill_bytes(&mut bytes);
    format!("oxplug-{}", hex::encode(bytes))
}

fn allocate_port() -> Result<u16, ApiError> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| ApiError::Internal(format!("no loopback port is free: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| ApiError::Internal(format!("no loopback port is free: {e}")))?
        .port();
    Ok(port)
}

fn panel_port(state: &AppState) -> u16 {
    state
        .config
        .bind_addr
        .rsplit(':')
        .next()
        .and_then(|port| port.parse::<u16>().ok())
        .unwrap_or(3000)
}

fn permissions_of(row: &plugin::Model) -> Vec<String> {
    serde_json::from_str(&row.permissions).unwrap_or_default()
}

fn routes_of(row: &plugin::Model) -> Vec<String> {
    serde_json::from_str(&row.routes).unwrap_or_default()
}

async fn load_plugin(state: &AppState, id: &str) -> Result<plugin::Model, ApiError> {
    plugin::Entity::find_by_id(id.to_owned())
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("plugin {id} not found")))
}

async fn load_plugin_by_name(
    state: &AppState,
    name: &str,
) -> Result<Option<plugin::Model>, ApiError> {
    plugin::Entity::find()
        .filter(plugin::Column::Name.eq(name.to_owned()))
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PluginResponse {
    pub id: String,
    pub name: String,
    pub version: String,
    pub command: String,
    pub working_dir: Option<String>,
    pub port: Option<i32>,
    pub permissions: Vec<String>,
    pub routes: Vec<String>,
    pub enabled: bool,
    pub status: String,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

fn plugin_response(row: plugin::Model) -> PluginResponse {
    let permissions = permissions_of(&row);
    let routes = routes_of(&row);
    PluginResponse {
        id: row.id,
        name: row.name,
        version: row.version,
        command: row.command,
        working_dir: row.working_dir,
        port: row.port,
        permissions,
        routes,
        enabled: row.enabled,
        status: row.status,
        error: row.error,
        created_at: row.created_at.to_string(),
        updated_at: row.updated_at.to_string(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreatePluginRequest {
    pub name: String,
    pub version: String,
    pub command: String,
    pub working_dir: Option<String>,
    pub port: Option<i32>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub routes: Vec<String>,
}

fn checked_working_dir(raw: &Option<String>) -> Result<Option<String>, ApiError> {
    match raw {
        None => Ok(None),
        Some(dir) => {
            let path = std::path::Path::new(dir);
            if !path.is_dir() {
                return Err(ApiError::BadRequest(format!(
                    "working_dir {dir:?} is not a directory on this host"
                )));
            }
            Ok(Some(dir.clone()))
        }
    }
}

/// POST /plugins: register one. Registration is stored state; nothing runs
/// until start.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/plugins",
    operation_id = "plugins_create",
    tag = "settings",
    request_body = Object,
    responses((status = OK, body = PluginResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_plugin(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePluginRequest>,
) -> Result<Json<PluginResponse>, ApiError> {
    auth.require_permission(Action::Admin, ResourceType::Settings)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    validate_plugin_manifest(
        &body.name,
        &body.version,
        &body.command,
        &body.permissions,
        &body.routes,
    )
    .map_err(ApiError::BadRequest)?;
    if let Some(port) = body.port
        && !(1..=65535).contains(&port)
    {
        return Err(ApiError::BadRequest("port is between 1 and 65535".to_owned()));
    }
    if load_plugin_by_name(&state, &body.name).await?.is_some() {
        return Err(ApiError::Conflict(format!(
            "a plugin named {:?} is already registered",
            body.name
        )));
    }
    let row = plugin::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        name: Set(body.name.clone()),
        version: Set(body.version.clone()),
        command: Set(body.command.clone()),
        working_dir: Set(checked_working_dir(&body.working_dir)?),
        port: Set(body.port),
        permissions: Set(serde_json::to_string(&body.permissions).unwrap_or_default()),
        routes: Set(serde_json::to_string(&body.routes).unwrap_or_default()),
        enabled: Set(false),
        status: Set("stopped".to_owned()),
        error: Set(None),
        created_at: Set(now()),
        updated_at: Set(now()),
    }
    .insert(&state.db)
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(plugin_response(row)))
}

/// GET /plugins
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/plugins",
    operation_id = "plugins_list",
    tag = "settings",
    responses((status = OK, body = Vec<PluginResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_plugins(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<PluginResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let rows = plugin::Entity::find()
        .order_by_asc(plugin::Column::Name)
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(rows.into_iter().map(plugin_response).collect()))
}

/// GET /plugins/{id}
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/plugins/{id}",
    params(("id" = String, Path)),
    operation_id = "plugins_get",
    tag = "settings",
    responses((status = OK, body = PluginResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_plugin(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PluginResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    Ok(Json(plugin_response(load_plugin(&state, &id).await?)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdatePluginRequest {
    pub name: Option<String>,
    pub version: Option<String>,
    pub command: Option<String>,
    pub working_dir: Option<String>,
    pub port: Option<i32>,
    pub permissions: Option<Vec<String>>,
    pub routes: Option<Vec<String>>,
}

/// PATCH /plugins/{id}: change the manifest of a stopped plugin.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/plugins/{id}",
    params(("id" = String, Path)),
    operation_id = "plugins_update",
    tag = "settings",
    request_body = Object,
    responses((status = OK, body = PluginResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_plugin(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePluginRequest>,
) -> Result<Json<PluginResponse>, ApiError> {
    auth.require_permission(Action::Admin, ResourceType::Settings)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let row = load_plugin(&state, &id).await?;
    if supervisor().lock().is_ok_and(|map| map.contains_key(&row.name)) {
        return Err(ApiError::Conflict(
            "the plugin is running: stop it before changing its manifest".to_owned(),
        ));
    }
    let name = body.name.clone().unwrap_or_else(|| row.name.clone());
    let version = body.version.clone().unwrap_or_else(|| row.version.clone());
    let command = body.command.clone().unwrap_or_else(|| row.command.clone());
    let permissions = body.permissions.clone().unwrap_or_else(|| permissions_of(&row));
    let routes = body.routes.clone().unwrap_or_else(|| routes_of(&row));
    validate_plugin_manifest(&name, &version, &command, &permissions, &routes)
        .map_err(ApiError::BadRequest)?;
    if let Some(port) = body.port
        && !(1..=65535).contains(&port)
    {
        return Err(ApiError::BadRequest("port is between 1 and 65535".to_owned()));
    }
    let mut active = row.clone().into_active_model();
    active.name = Set(name);
    active.version = Set(version);
    active.command = Set(command);
    if body.working_dir.is_some() {
        active.working_dir = Set(checked_working_dir(&body.working_dir)?);
    }
    if body.port.is_some() {
        active.port = Set(body.port);
    }
    active.permissions = Set(serde_json::to_string(&permissions).unwrap_or_default());
    active.routes = Set(serde_json::to_string(&routes).unwrap_or_default());
    active.error = Set(None);
    active.updated_at = Set(now());
    let updated = active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(plugin_response(updated)))
}

fn stop_running(name: &str) -> Option<Running> {
    let mut map = supervisor().lock().ok()?;
    let mut running = map.remove(name)?;
    drop(map);
    let _ = running.child.kill();
    let _ = running.child.wait();
    Some(running)
}

/// DELETE /plugins/{id}: stop it if it runs, then remove it.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/plugins/{id}",
    params(("id" = String, Path)),
    operation_id = "plugins_delete",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_plugin(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Admin, ResourceType::Settings)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let row = load_plugin(&state, &id).await?;
    let _ = stop_running(&row.name);
    plugin::Entity::delete_by_id(row.id)
        .exec(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

async fn set_status(
    state: &AppState,
    row: plugin::Model,
    status: &str,
    error: Option<String>,
    port: Option<i32>,
) -> Result<plugin::Model, ApiError> {
    let mut active = row.into_active_model();
    active.status = Set(status.to_owned());
    active.enabled = Set(status == "running");
    active.error = Set(error);
    if port.is_some() {
        active.port = Set(port);
    }
    active.updated_at = Set(now());
    active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))
}

/// POST /plugins/{id}/start: spawn the process and wait for its health.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/plugins/{id}/start",
    params(("id" = String, Path)),
    operation_id = "plugins_start",
    tag = "settings",
    responses((status = OK, body = PluginResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn start_plugin(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PluginResponse>, ApiError> {
    auth.require_permission(Action::Admin, ResourceType::Settings)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let row = load_plugin(&state, &id).await?;
    if supervisor().lock().is_ok_and(|map| map.contains_key(&row.name)) {
        return Ok(Json(plugin_response(row)));
    }
    let words = parse_command(&row.command)
        .map_err(|e| ApiError::BadRequest(format!("the command could not be read: {e}")))?;
    let Some((program, args)) = words.split_first() else {
        return Err(ApiError::BadRequest("the plugin command is empty".to_owned()));
    };
    let port = match row.port {
        Some(port) if (1..=65535).contains(&port) => u16::try_from(port).unwrap_or(0),
        _ => allocate_port()?,
    };
    let token = make_token();
    let panel_url = format!("http://127.0.0.1:{}", panel_port(&state));
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("OXPLOY_PLUGIN_PORT", port.to_string())
        .env("OXPLOY_PLUGIN_TOKEN", &token)
        .env("OXPLOY_PANEL_URL", &panel_url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(path) = std::env::var("PATH") {
        command.env("PATH", path);
    }
    if let Some(dir) = &row.working_dir {
        command.current_dir(dir);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let failed = set_status(
                &state,
                row,
                "error",
                Some(format!("the plugin could not be started: {error}")),
                Some(i32::from(port)),
            )
            .await?;
            return Err(ApiError::Upstream(format!(
                "the plugin could not be started: {} ({})",
                error,
                plugin_response(failed).error.unwrap_or_default()
            )));
        }
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let health_url = format!("http://127.0.0.1:{port}/health");
    let mut healthy = false;
    for _ in 0..40 {
        if let Ok(Some(_status)) = child.try_wait() {
            break;
        }
        if let Ok(response) = client.get(&health_url).send().await
            && response.status().is_success()
        {
            healthy = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    if !healthy {
        let _ = child.kill();
        let _ = child.wait();
        let detail = match child.try_wait() {
            Ok(Some(status)) => format!("the plugin exited before answering /health ({status})"),
            _ => "the plugin did not answer /health within ten seconds".to_owned(),
        };
        let failed = set_status(&state, row, "error", Some(detail), Some(i32::from(port))).await?;
        return Err(ApiError::Upstream(plugin_response(failed).error.unwrap_or_default()));
    }
    let running = Running { child, port, token };
    match supervisor().lock() {
        Ok(mut map) => {
            map.insert(row.name.clone(), running);
        }
        Err(_) => {
            return Err(ApiError::Internal("the plugin supervisor is locked".to_owned()));
        }
    }
    let started = set_status(&state, row, "running", None, Some(i32::from(port))).await?;
    Ok(Json(plugin_response(started)))
}

/// POST /plugins/{id}/stop: kill the process. The panel carries on.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/plugins/{id}/stop",
    params(("id" = String, Path)),
    operation_id = "plugins_stop",
    tag = "settings",
    responses((status = OK, body = PluginResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn stop_plugin(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PluginResponse>, ApiError> {
    auth.require_permission(Action::Admin, ResourceType::Settings)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let row = load_plugin(&state, &id).await?;
    let _ = stop_running(&row.name);
    let stopped = set_status(&state, row, "stopped", None, None).await?;
    Ok(Json(plugin_response(stopped)))
}

// --------------------------------------------------------------------- Proxy

fn json_error(status: axum::http::StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

/// Forward one panel request to the plugin process behind /x/<name>.
#[allow(clippy::too_many_arguments)]
async fn proxy_handler_inner(
    state: AppState,
    session: MaybeAuthUser,
    name: String,
    rest: String,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(auth) = session.0 else {
        return json_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized");
    };
    if let Err(error) = crate::tenancy::require_operator(&auth, &state.db).await {
        return axum::response::IntoResponse::into_response(error);
    }
    let row = match load_plugin_by_name(&state, &name).await {
        Ok(Some(row)) => row,
        Ok(None) => return json_error(axum::http::StatusCode::NOT_FOUND, "no such plugin"),
        Err(error) => {
            return json_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                &format!("{error:?}"),
            );
        }
    };
    if !row.enabled {
        return json_error(axum::http::StatusCode::BAD_GATEWAY, "the plugin is not running");
    }
    if !permissions_of(&row).iter().any(|permission| permission == "http:proxy") {
        return json_error(
            axum::http::StatusCode::FORBIDDEN,
            "the plugin did not declare the http:proxy permission",
        );
    }
    let port = {
        let map = match supervisor().lock() {
            Ok(map) => map,
            Err(_) => {
                return json_error(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "the plugin supervisor is locked",
                );
            }
        };
        match map.get(&name) {
            Some(running) => running.port,
            None => {
                return json_error(
                    axum::http::StatusCode::BAD_GATEWAY,
                    "the plugin process is not running",
                );
            }
        }
    };
    let mut target = format!("http://127.0.0.1:{port}/{rest}");
    if let Some(query) = uri.query()
        && !query.is_empty()
    {
        target.push('?');
        target.push_str(query);
    }
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return json_error(
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                &format!("the proxy client could not be made: {error}"),
            );
        }
    };
    let reqwest_method =
        reqwest::Method::from_bytes(method.as_str().as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut request = client.request(reqwest_method, &target);
    for (key, value) in headers.iter() {
        let lowered = key.as_str().to_ascii_lowercase();
        if matches!(lowered.as_str(), "host" | "authorization" | "cookie" | "content-length") {
            continue;
        }
        request = request.header(key.as_str(), value.as_bytes());
    }
    request =
        request.header("X-Oxploy-Plugin-Name", &name).header("X-Oxploy-User-Id", auth.user_id());
    if !body.is_empty() {
        request = request.body(body.to_vec());
    }
    match request.send().await {
        Ok(response) => {
            let status = axum::http::StatusCode::from_u16(response.status().as_u16())
                .unwrap_or(axum::http::StatusCode::BAD_GATEWAY);
            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("application/octet-stream")
                .to_owned();
            match response.bytes().await {
                Ok(bytes) => {
                    (status, [(axum::http::header::CONTENT_TYPE, content_type)], bytes.to_vec())
                        .into_response()
                }
                Err(_) => json_error(
                    axum::http::StatusCode::BAD_GATEWAY,
                    "the plugin answer could not be read",
                ),
            }
        }
        Err(_) => json_error(
            axum::http::StatusCode::BAD_GATEWAY,
            "the plugin process could not be reached",
        ),
    }
}

/// Forward one panel request to the plugin process behind /x/<name>.
async fn proxy_handler(
    State(state): State<AppState>,
    session: MaybeAuthUser,
    Path((name, rest)): Path<(String, String)>,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    proxy_handler_inner(state, session, name, rest, uri, method, headers, body).await
}

/// Forward one panel request to /x/<name> with no trailing path.
async fn proxy_handler_root(
    State(state): State<AppState>,
    session: MaybeAuthUser,
    Path(name): Path<String>,
    uri: Uri,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    proxy_handler_inner(state, session, name, String::new(), uri, method, headers, body).await
}

// ----------------------------------------------------------------- Callbacks

async fn callback_running(
    state: &AppState,
    headers: &HeaderMap,
    name: &str,
    permission: &str,
) -> Result<(plugin::Model, String), Response> {
    let token = headers
        .get("x-oxploy-plugin-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let expected = {
        let map = match supervisor().lock() {
            Ok(map) => map,
            Err(_) => {
                return Err(json_error(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    "the plugin supervisor is locked",
                ));
            }
        };
        map.get(name).map(|running| running.token.clone())
    };
    let Some(expected) = expected else {
        return Err(json_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized"));
    };
    if !constant_time_eq(&token, &expected) {
        return Err(json_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    let row = match load_plugin_by_name(state, name).await {
        Ok(Some(row)) => row,
        _ => return Err(json_error(axum::http::StatusCode::NOT_FOUND, "no such plugin")),
    };
    if !permissions_of(&row).iter().any(|declared| declared == permission) {
        return Err(json_error(
            axum::http::StatusCode::FORBIDDEN,
            &format!("the plugin did not declare the {permission} permission"),
        ));
    }
    Ok((row, token))
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let a = left.as_bytes();
    let b = right.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for index in 0..a.len() {
        diff |= a[index] ^ b[index];
    }
    diff == 0
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallbackMessage {
    pub message: String,
}

/// POST /plugins/callback/{name}/log
#[utoipa::path(
    post,
    path = "/plugins/callback/{name}/log",
    operation_id = "plugins_callback_log",
    tag = "settings",
    params(("name" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
async fn callback_log(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<CallbackMessage>,
) -> Response {
    if let Err(response) = callback_running(&state, &headers, &name, "log:write").await {
        return response;
    }
    tracing::info!(plugin = %name, message = %body.message, "plugin log callback");
    Json(serde_json::json!({ "ok": true })).into_response()
}

/// POST /plugins/callback/{name}/notify
#[utoipa::path(
    post,
    path = "/plugins/callback/{name}/notify",
    operation_id = "plugins_callback_notify",
    tag = "settings",
    params(("name" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
async fn callback_notify(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<CallbackMessage>,
) -> Response {
    if let Err(response) = callback_running(&state, &headers, &name, "notify").await {
        return response;
    }
    tracing::warn!(plugin = %name, message = %body.message, "plugin notify callback (log sink in this build)");
    Json(serde_json::json!({ "ok": true, "delivered": "log" })).into_response()
}

/// GET /plugins/callback/{name}/config
#[utoipa::path(
    get,
    path = "/plugins/callback/{name}/config",
    operation_id = "plugins_callback_config",
    tag = "settings",
    params(("name" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
async fn callback_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    match callback_running(&state, &headers, &name, "config:read").await {
        Ok((row, _)) => Json(serde_json::json!({
            "name": row.name,
            "version": row.version,
            "routes": routes_of(&row),
            "permissions": permissions_of(&row),
        }))
        .into_response(),
        Err(response) => response,
    }
}

/// POST /plugins/callback/{name}/db: declared permissions exist here, but
/// the database callback is not built in this build and says so.
#[utoipa::path(
    post,
    path = "/plugins/callback/{name}/db",
    operation_id = "plugins_callback_db",
    tag = "settings",
    params(("name" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
async fn callback_db(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let declared = match callback_running(&state, &headers, &name, "db:read").await {
        Ok(_) => true,
        Err(response) => {
            if response.status() == axum::http::StatusCode::FORBIDDEN {
                match callback_running(&state, &headers, &name, "db:write").await {
                    Ok(_) => true,
                    Err(_) => return response,
                }
            } else {
                return response;
            }
        }
    };
    let _ = declared;
    json_error(
        axum::http::StatusCode::NOT_IMPLEMENTED,
        "the plugin database callback is not enabled in this build",
    )
}

/// The proxy and callback routes, at the top level beside /npm.
pub fn proxy_routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/x/{name}", axum::routing::any(proxy_handler_root))
        .route("/x/{name}/", axum::routing::any(proxy_handler_root))
        .route("/x/{name}/{*rest}", axum::routing::any(proxy_handler))
        .route("/plugins/callback/{name}/log", post(callback_log))
        .route("/plugins/callback/{name}/notify", post(callback_notify))
        .route("/plugins/callback/{name}/config", get(callback_config))
        .route("/plugins/callback/{name}/db", post(callback_db))
        .with_state(state)
}

/// The management routes of plugins, under /api/v1.
pub fn management_routes() -> Router<AppState> {
    Router::new()
        .route("/plugins", post(create_plugin).get(list_plugins))
        .route("/plugins/{id}", get(get_plugin).patch(update_plugin).delete(delete_plugin))
        .route("/plugins/{id}/start", post(start_plugin))
        .route("/plugins/{id}/stop", post(stop_plugin))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_compare_is_exact() {
        assert!(constant_time_eq("oxplug-abc", "oxplug-abc"));
        assert!(!constant_time_eq("oxplug-abc", "oxplug-abd"));
        assert!(!constant_time_eq("oxplug-abc", "oxplug-ab"));
    }
}
