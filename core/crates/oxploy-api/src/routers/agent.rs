//! The metrics agent of a server (OBS-006, OBS-007, OBS-008; P12.S01).
//!
//! `oxploy-agent` runs as a container Oxploy manages on a remote server. It
//! reads the host and its containers, keeps what it read on the server until
//! the panel has taken it, and posts it to `POST /agent/servers/{id}/metrics`
//! with a token of its server. It asks for nothing and opens no port.
//!
//! The panel keeps the hash of the token only, so it can never hand an old
//! token to a container again: every install, upgrade and rotation starts
//! the agent with a token made then, and each of those answers it once. A
//! revoke ends a token from the panel, whatever the server answers.
//!
//! The agent is optional. A server without one is deployed to as any other;
//! only its metrics are not there to read.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header::AUTHORIZATION};
use oxploy_domain::agent::{
    ContainerReading, HostSample, Ingested, MAX_CONTAINERS_PER_TICK, MAX_INTERVAL_SECS,
    MAX_TICKS_PER_BATCH, MAX_VERSION_CHARS, MIN_INTERVAL_SECS, MetricsBatch, PROTOCOL_VERSION,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::server;
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::error::InfraError;
use oxploy_infra::server::ServerContext;
use oxploy_infra::server::agent::{self, AgentConfig, AgentContainer, Installed, Removed};
use oxploy_infra::server::is_local_server_id;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The most a batch may weigh: [`MAX_TICKS_PER_BATCH`] ticks, each of a few
/// thousand containers at most.
pub const MAX_BATCH_BYTES: usize = 32 * 1024 * 1024;

/// The agent of a server, and what a request did to it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AgentStatus {
    /// The server.
    pub server_id: String,
    /// A token is issued: an install, an upgrade or a rotation made one, and
    /// no revoke came since.
    pub token_issued: bool,
    /// When the token was issued, in seconds since the epoch.
    pub token_issued_at: Option<i64>,
    /// The panel the agent pushes to, and the seconds between its readings:
    /// what the last install was asked for.
    pub panel_url: Option<String>,
    /// Seconds between two readings of the agent.
    pub interval_secs: u32,
    /// When the agent last pushed a batch the panel took, in seconds since
    /// the epoch.
    pub last_push_at: Option<i64>,
    /// The version the agent named in its last batch.
    pub agent_version: Option<String>,
    /// The agent container as last read: `None` where there is none, or
    /// where the server could not be reached to read it.
    pub container: Option<AgentContainer>,
    /// What did not go as asked.
    pub warning: Option<String>,
    /// Why the agent's last batch did not reach the panel or was refused, as
    /// its log says; `None` once the panel takes batches again.
    pub last_error: Option<String>,
    /// The token the agent pushes with from now on. It is in the answer of
    /// an install, an upgrade or a rotation, this once, and nowhere after.
    pub token: Option<String>,
    /// What a request did.
    pub message: Option<String>,
}

/// Request body of `POST /servers/{id}/agent/install`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct InstallAgentRequest {
    /// Where the server reaches the panel, such as `https://panel.example.com`:
    /// the agent posts to `{panel_url}/api/v1/agent/servers/{id}/metrics`.
    /// `None` keeps what the last install was given, and takes the admin URL
    /// of the panel where there was none.
    pub panel_url: Option<String>,
    /// Seconds between two readings, from 2 to 3600. `None` keeps what the
    /// last install was given, and is 10 where there was none.
    pub interval_secs: Option<u32>,
}

/// Request body of `POST /servers/{id}/agent/token/revoke`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RevokeTokenRequest {
    /// Has to be `true`: the agent of the server pushes nothing from now on.
    pub confirm: bool,
}

/// The query of `DELETE /servers/{id}/agent`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct UninstallQuery {
    /// Has to be `true`: the agent is removed, with what it read that the
    /// panel has not taken.
    pub confirm: Option<bool>,
}

/// What is on a server when a rotation asks.
#[derive(Debug)]
enum There {
    /// An agent container, with what it would be started with.
    Ready {
        /// The panel it pushes to.
        panel_url: String,
        /// Seconds between two readings.
        interval_secs: u32,
    },
    /// No agent container: one installed by hand may still push.
    None,
    /// The server could not be reached, or its agent could not be read; the
    /// message says which.
    Unknown(String),
}

/// The `422` of one field.
fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

/// The server of an agent request.
///
/// The local host reports its metrics itself, without an agent: it has no
/// server row for a token, and the panel reads its daemon directly.
async fn server_of(state: &AppState, id: &str) -> Result<server::Model, ApiError> {
    if is_local_server_id(Some(id)) {
        return Err(refused(
            "server_id",
            "the metrics agent is for a remote server: the local host reports its metrics \
             itself"
                .to_owned(),
        ));
    }
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))
}

/// The panel URL an agent is started with.
///
/// `given` is what the request asked for, `kept` what the last install was
/// given, and the admin URL of the panel is the last resort. A URL that is
/// not one, or one naming the panel's own machine, is refused: the agent
/// would fail from its first tick, and an install that answered `ok` to that
/// would lie.
fn panel_url_of(
    given: Option<&str>,
    kept: Option<&str>,
    admin_url: &str,
) -> Result<String, ApiError> {
    let raw = given.or(kept).unwrap_or(admin_url);
    let hint = if given.is_some() {
        ""
    } else {
        "; send panel_url with the address the server reaches the panel on"
    };
    let say = |reason: String| refused("panel_url", format!("{reason}{hint}"));
    let url = url::Url::parse(raw.trim()).map_err(|_| {
        say(format!(
            "panel_url must be a URL such as https://panel.example.com: {raw:?} is not one"
        ))
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(say(format!("panel_url must start with http:// or https://: {raw:?}")));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(say("panel_url must not carry a user name or a password".to_owned()));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(say(
            "panel_url must be the address of the panel alone, with no query or fragment"
                .to_owned(),
        ));
    }
    let host = url.host_str().unwrap_or_default();
    if host.is_empty() {
        return Err(say(format!("panel_url must name a host: {raw:?}")));
    }
    if names_own_machine(host) {
        return Err(say(format!(
            "panel_url names the machine the agent itself runs on ({host}), which cannot be \
             where it reaches the panel"
        )));
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// Whether `host` is a name for the machine the agent itself runs on.
fn names_own_machine(host: &str) -> bool {
    let bare = host.trim_matches(['[', ']']);
    if bare.eq_ignore_ascii_case("localhost") || bare.to_ascii_lowercase().ends_with(".localhost") {
        return true;
    }
    match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => false,
    }
}

/// The interval an agent is started with: `given`, else `kept`, within what
/// an agent accepts.
fn interval_of(given: Option<u32>, kept: i32) -> Result<u32, ApiError> {
    let kept = u32::try_from(kept).unwrap_or(0);
    let interval = given.unwrap_or(kept);
    if (MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&interval) {
        return Ok(interval);
    }
    Err(refused(
        "interval_secs",
        format!(
            "interval_secs must be from {MIN_INTERVAL_SECS} to {MAX_INTERVAL_SECS}: {interval}"
        ),
    ))
}

/// What the row of `server` says of its agent.
fn response_of(server: &server::Model) -> AgentStatus {
    AgentStatus {
        server_id: server.server_id.clone(),
        token_issued: server.agent_token_hash.is_some(),
        token_issued_at: server.agent_token_issued_at,
        panel_url: server.agent_panel_url.clone(),
        interval_secs: u32::try_from(server.agent_interval_secs).unwrap_or(0),
        last_push_at: server.agent_last_push_at,
        agent_version: server.agent_version.clone(),
        container: None,
        warning: None,
        last_error: None,
        token: None,
        message: None,
    }
}

/// Add `text` to what did not go as asked.
fn warn(response: &mut AgentStatus, text: String) {
    response.warning = Some(match response.warning.take() {
        Some(kept) => format!("{kept}; {text}"),
        None => text,
    });
}

/// Read the agent container of `server` into `response`. A server that
/// cannot be reached, or whose container cannot be read, is said in
/// `warning` and is not an error: the status of an agent that is down is
/// what its status is for.
async fn read_container(state: &AppState, server: &server::Model, response: &mut AgentStatus) {
    let ctx = match state.resolve_server(Some(&server.server_id)).await {
        Ok(ctx) => ctx,
        Err(e) => {
            warn(response, format!("the server could not be reached to read its agent: {e}"));
            return;
        }
    };
    let read = agent::status(&ctx).await;
    if matches!(read, Ok(Some(_))) {
        response.last_error = crate::agent_errors::last_send_error(&ctx).await;
    }
    ctx.close().await;
    match read {
        Ok(found) => response.container = found,
        Err(e) => warn(response, format!("the agent of the server could not be read: {e}")),
    }
}

/// What is on the server for a rotation: an agent container and what it
/// would be started with, none, or why that could not be told.
///
/// The settings are settled here, before any token is made: a rotation that
/// cannot start the container it found refuses the settings and has changed
/// nothing.
async fn what_is_there(state: &AppState, server: &server::Model) -> Result<There, ApiError> {
    let ctx = match state.resolve_server(Some(&server.server_id)).await {
        Ok(ctx) => ctx,
        Err(e) => return Ok(There::Unknown(format!("the server could not be reached: {e}"))),
    };
    let read = agent::status(&ctx).await;
    ctx.close().await;
    Ok(match read {
        Ok(Some(_)) => There::Ready {
            panel_url: panel_url_of(
                None,
                server.agent_panel_url.as_deref(),
                &state.config.admin_url,
            )?,
            interval_secs: interval_of(None, server.agent_interval_secs)?,
        },
        Ok(None) => There::None,
        Err(e) => There::Unknown(format!("the agent of the server could not be read: {e}")),
    })
}

/// Reach `server` and do to the agent on it what `what` does, through the
/// [`ServerContext`] of the server, which is closed after, whatever came of
/// it. `done` names it in the error, as in "could not be `done` on the
/// server".
async fn on_server<T>(
    state: &AppState,
    server: &server::Model,
    done: &str,
    what: impl AsyncFnOnce(&ServerContext) -> Result<T, InfraError>,
) -> Result<T, ApiError> {
    let ctx = state.resolve_server(Some(&server.server_id)).await.map_err(|e| {
        ApiError::Upstream(format!("the server could not be reached to have its agent {done}: {e}"))
    })?;
    let outcome = what(&ctx).await;
    ctx.close().await;
    outcome.map_err(|e| {
        ApiError::Upstream(format!("the agent could not be {done} on the server: {e}"))
    })
}

/// Keep what an install was asked for on the row of `server`, so an upgrade
/// or a rotation starts the agent the same way. Only these two columns are
/// written.
async fn keep_settings(
    state: &AppState,
    server_id: &str,
    panel_url: &str,
    interval_secs: u32,
) -> Result<(), ApiError> {
    server::Entity::update_many()
        .col_expr(
            server::Column::AgentPanelUrl,
            sea_orm::sea_query::Expr::value(panel_url.to_owned()),
        )
        .col_expr(
            server::Column::AgentIntervalSecs,
            sea_orm::sea_query::Expr::value(i64::from(interval_secs)),
        )
        .filter(server::Column::ServerId.eq(server_id))
        .exec(&state.db)
        .await?;
    Ok(())
}

/// What an install, an upgrade or a rotation says of the agent it started.
fn started_message(verb: &str, installed: Installed) -> String {
    let what = match installed {
        Installed::Created => "installed",
        Installed::Replaced => "replaced",
    };
    format!(
        "The metrics agent was {what} {verb}a new token; the one before it, if any, pushes nothing from now on"
    )
}

/// Make a token for `server`, start the agent on it with `panel_url` and
/// `interval_secs` as `start` does, and keep both on its row.
///
/// The row is read again after, so the answer says what the row says now.
async fn start_agent(
    state: &AppState,
    server: &server::Model,
    panel_url: String,
    interval_secs: u32,
) -> Result<(String, Installed), ApiError> {
    let token = agent::issue_token(&state.db, &server.server_id).await?;
    let config = AgentConfig {
        panel_url: panel_url.clone(),
        server_id: server.server_id.clone(),
        token: token.clone(),
        interval_secs,
    };
    let installed =
        on_server(state, server, "started", async |ctx| agent::install(ctx, &config).await).await?;
    keep_settings(state, &server.server_id, &panel_url, interval_secs).await?;
    Ok((token, installed))
}

/// `GET /servers/{id}/agent`: whether a token is issued, what the agent was
/// installed with, when it last pushed, and how its container is.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/agent",
    operation_id = "agent_status",
    tag = "agent",
    params(("id" = String, Path)),
    responses((status = OK, body = AgentStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AgentStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let mut response = response_of(&server);
    read_container(&state, &server, &mut response).await;
    Ok(Json(response))
}

/// `POST /servers/{id}/agent/install`: make a token, and start the agent on
/// the server with it, replacing one that is there.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/agent/install",
    operation_id = "agent_install",
    tag = "agent",
    params(("id" = String, Path)),
    request_body = InstallAgentRequest,
    responses((status = OK, body = AgentStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn install(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<InstallAgentRequest>,
) -> Result<Json<AgentStatus>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let panel_url = panel_url_of(
        body.panel_url.as_deref(),
        server.agent_panel_url.as_deref(),
        &state.config.admin_url,
    )?;
    let interval_secs = interval_of(body.interval_secs, server.agent_interval_secs)?;

    let (token, installed) = start_agent(&state, &server, panel_url, interval_secs).await?;
    let mut response = answered(&state, &server, token).await?;
    response.message = Some(started_message("with ", installed));
    Ok(Json(response))
}

/// `POST /servers/{id}/agent/upgrade`: pull the image again, make a token,
/// and start the agent from it as the last install was asked.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/agent/upgrade",
    operation_id = "agent_upgrade",
    tag = "agent",
    params(("id" = String, Path)),
    responses((status = OK, body = AgentStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn upgrade(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AgentStatus>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let panel_url = panel_url_of(None, server.agent_panel_url.as_deref(), &state.config.admin_url)?;
    let interval_secs = interval_of(None, server.agent_interval_secs)?;

    let (token, installed) = start_agent(&state, &server, panel_url, interval_secs).await?;
    let mut response = answered(&state, &server, token).await?;
    response.message = Some(started_message("from a freshly pulled image, with ", installed));
    Ok(Json(response))
}

/// The answer to what started an agent with `token`: the row of the server
/// as it is now, the container as it is now, and the token, this once.
async fn answered(
    state: &AppState,
    server: &server::Model,
    token: String,
) -> Result<AgentStatus, ApiError> {
    let server = find_server_by_id(&state.db, &server.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {} not found", server.server_id)))?;
    let mut response = response_of(&server);
    read_container(state, &server, &mut response).await;
    response.token = Some(token);
    Ok(response)
}

/// `POST /servers/{id}/agent/token/rotate`: end the token the agent pushes
/// with and make another.
///
/// Where an agent container is on the server, it is replaced with one that
/// has the new token; one installed by hand has to be given it, and this
/// answer is the only place it is.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/agent/token/rotate",
    operation_id = "agent_rotate_token",
    tag = "agent",
    params(("id" = String, Path)),
    responses((status = OK, body = AgentStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn rotate_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AgentStatus>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let there = what_is_there(&state, &server).await?;
    let token = agent::issue_token(&state.db, &server.server_id).await?;
    let mut response = answered(&state, &server, token.clone()).await?;
    match there {
        There::Ready { panel_url, interval_secs } => {
            // The token is on the row already: a container that cannot be
            // replaced is said, and the answer still carries the token.
            let config = AgentConfig {
                panel_url,
                server_id: server.server_id.clone(),
                token,
                interval_secs,
            };
            match on_server(&state, &server, "started", async |ctx| {
                agent::install(ctx, &config).await
            })
            .await
            {
                Ok(installed) => response.message = Some(started_message("with ", installed)),
                Err(e) => warn(
                    &mut response,
                    format!(
                        "the token was made, but the agent on the server was not given it and still has the old one: {}. Install again, or give the new token to the agent by hand",
                        crate::routers::git_provider::detail_of(&e)
                    ),
                ),
            }
        }
        There::None => {
            response.message = Some(
                "A new token was issued; the one before it pushes nothing from now on".to_owned(),
            );
            warn(&mut response, "no agent container is on the server: give the new token to an agent installed by hand".to_owned());
        }
        There::Unknown(reason) => {
            response.message = Some(
                "A new token was issued; the one before it pushes nothing from now on".to_owned(),
            );
            warn(
                &mut response,
                format!(
                    "the agent on the server, if one is there, still has the old token ({reason}): install again, or give the new token to the agent by hand"
                ),
            );
        }
    }
    Ok(Json(response))
}

/// `POST /servers/{id}/agent/token/revoke`: end the token. The server is not
/// asked: a token is ended from the panel, whatever the server answers.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/agent/token/revoke",
    operation_id = "agent_revoke_token",
    tag = "agent",
    params(("id" = String, Path)),
    request_body = RevokeTokenRequest,
    responses((status = OK, body = AgentStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn revoke_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RevokeTokenRequest>,
) -> Result<Json<AgentStatus>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    if !body.confirm {
        return Err(refused(
            "confirm",
            "must be true: the agent of the server pushes nothing from now on".to_owned(),
        ));
    }
    let server = server_of(&state, &id).await?;
    agent::revoke_token(&state.db, &server.server_id).await?;
    let server = find_server_by_id(&state.db, &server.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {} not found", server.server_id)))?;
    let mut response = response_of(&server);
    response.message = Some("The token was revoked: an agent pushing with it gets 401".to_owned());
    Ok(Json(response))
}

/// `DELETE /servers/{id}/agent`: remove the agent from the server with its
/// buffer, then end its token.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    delete,
    path = "/servers/{id}/agent",
    operation_id = "agent_uninstall",
    tag = "agent",
    params(("id" = String, Path), UninstallQuery),
    responses((status = OK, body = AgentStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn uninstall(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<UninstallQuery>,
) -> Result<Json<AgentStatus>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    if params.confirm != Some(true) {
        return Err(refused(
            "confirm",
            "must be true: the agent is removed, with what it read that the panel has not taken"
                .to_owned(),
        ));
    }
    let server = server_of(&state, &id).await?;
    let removed =
        on_server(&state, &server, "removed", async |ctx| agent::remove(ctx).await).await?;
    agent::revoke_token(&state.db, &server.server_id).await?;
    let server = find_server_by_id(&state.db, &server.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {} not found", server.server_id)))?;
    let mut response = response_of(&server);
    response.message = Some(
        match removed {
            Removed::Removed => "The metrics agent and its buffer were removed, and its token revoked",
            Removed::None => "There was no metrics agent on the server; a buffer left by one is gone, and the token is revoked",
        }
        .to_owned(),
    );
    Ok(Json(response))
}

/// Extract the credentials part of an `Authorization` header when it is a
/// bearer token (`Bearer <token>`, scheme matched case-insensitively per
/// RFC 7235 §5.1). `None` for missing or malformed headers.
fn bearer_credentials(authorization: Option<&str>) -> Option<&str> {
    let mut parts = authorization?.splitn(2, ' ');
    let scheme = parts.next()?;
    let token = parts.next()?.trim();
    if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() { Some(token) } else { None }
}

/// `POST /agent/servers/{id}/metrics`: take what the agent of server `id`
/// read. The credential is the token of that server, `Authorization: Bearer`.
///
/// The gate runs before the batch is parsed, and every failure of it is the
/// same `401`: no bearer token, a server that does not exist, a server whose
/// token was revoked, and a token that does not match. The answer says
/// nothing about which it was, and neither does the log.
///
/// What is taken goes to two places: the memory of the panel
/// ([`oxploy_monitoring::agent::AgentMetrics`]), which answers the live
/// view, and the history on its disk
/// ([`oxploy_monitoring::history::ContainerHistory`]), which keeps the
/// readings of the containers. A batch the history cannot take is answered
/// `500`, so that the agent sends it again.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/agent/servers/{id}/metrics",
    operation_id = "agent_ingest",
    tag = "agent",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn ingest(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Ingested>, ApiError> {
    let presented = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| bearer_credentials(Some(value)));
    let authorized = match presented {
        Some(token) => agent::server_for_token(&state.db, &id, token).await?,
        None => None,
    };
    let Some(server) = authorized else {
        tracing::warn!(server_id = %id, "an agent pushed metrics without the token of its server");
        return Err(ApiError::Unauthorized);
    };
    let previous_version = server.agent_version;
    let server_name = if server.name.trim().is_empty() { id.clone() } else { server.name };

    let batch: MetricsBatch = serde_json::from_slice(&body).map_err(|_| {
        ApiError::BadRequest("the body is not a metrics batch of this protocol".to_owned())
    })?;
    if batch.server_id != id {
        return Err(refused(
            "server_id",
            format!("the batch is for server {:?}, but its token is for {id:?}", batch.server_id),
        ));
    }
    if batch.protocol != PROTOCOL_VERSION {
        return Err(ApiError::Unavailable(format!(
            "metrics protocol {} is not one this panel takes ({}): upgrade the panel, or install \
             the agent from an image of its version",
            batch.protocol, PROTOCOL_VERSION
        )));
    }
    if batch.ticks.len() > MAX_TICKS_PER_BATCH {
        return Err(refused(
            "ticks",
            format!("a batch carries at most {MAX_TICKS_PER_BATCH} ticks: {}", batch.ticks.len()),
        ));
    }
    if let Some(too_many) =
        batch.ticks.iter().find(|tick| tick.containers.len() > MAX_CONTAINERS_PER_TICK)
    {
        return Err(refused(
            "ticks",
            format!(
                "a tick reads at most {MAX_CONTAINERS_PER_TICK} containers: {}",
                too_many.containers.len()
            ),
        ));
    }
    let version: String = batch.agent_version.chars().take(MAX_VERSION_CHARS).collect();
    let ingested = state.agent_metrics.ingest(&id, &version, &batch.ticks);
    // The history goes to disk before the batch is answered. Where it
    // cannot, the batch is not taken: the agent keeps what it buffered and
    // sends it again, and what the memory took is not kept twice there.
    if let Err(e) = state.container_history.record_ticks(&id, &batch.ticks) {
        tracing::error!(server_id = %id, error = %e, "the readings of the containers could not be kept");
        return Err(ApiError::Internal(format!(
            "the readings of the containers could not be kept: {e}"
        )));
    }
    agent::note_push(&state.db, &id, &version).await;

    let panel_version = env!("CARGO_PKG_VERSION");
    if !version.is_empty() && version != panel_version {
        let notify_db = state.db.clone();
        let server_id = id.clone();
        let actual = version;
        tokio::spawn(async move {
            let key = oxploy_notifications::AlertKey::server(
                oxploy_notifications::NotificationEvent::VersionMismatch,
                server_id.clone(),
            );
            let message = oxploy_notifications::version_mismatch_message(
                &server_name,
                panel_version,
                &actual,
            )
            .server(server_id);
            oxploy_notifications::notify_firing(
                &notify_db,
                &key,
                message,
                oxploy_notifications::ThrottlePolicy::default(),
            )
            .await;
        });
    } else if !version.is_empty()
        && previous_version.as_deref().is_some_and(|prev| !prev.is_empty() && prev != panel_version)
    {
        let notify_db = state.db.clone();
        let server_id = id.clone();
        let matched = version;
        tokio::spawn(async move {
            let key = oxploy_notifications::AlertKey::server(
                oxploy_notifications::NotificationEvent::VersionMismatch,
                server_id.clone(),
            );
            let message = oxploy_notifications::version_matched_message(&server_name, &matched)
                .server(server_id);
            oxploy_notifications::notify_recovery(&notify_db, &key, message).await;
        });
    }

    Ok(Json(ingested))
}

/// What `GET /servers/{id}/metrics` says of a remote server.
#[derive(Debug, Serialize)]
pub struct AgentMetricsResponse {
    /// `agent`: an agent pushed since the panel started. `none`: none did,
    /// and `message` says what to do.
    pub source: &'static str,
    /// The latest reading of the host, every reading of it the panel keeps,
    /// and the latest reading of each container; `None` where `source` is
    /// `none`.
    pub metrics: Option<AgentMetricsView>,
    /// When the agent last pushed, in seconds since the epoch.
    pub last_push_at: Option<i64>,
    /// The version the agent named in its last batch.
    pub agent_version: Option<String>,
    /// Why there are no metrics, where there are none.
    pub message: Option<String>,
}

/// The readings of one server, as the panel keeps them.
#[derive(Debug, Serialize)]
pub struct AgentMetricsView {
    /// The latest reading of the host.
    pub host: Option<HostSample>,
    /// The readings of the host the panel keeps, oldest first.
    pub history: Vec<HostSample>,
    /// The latest reading of each container, by name.
    pub containers: Vec<ContainerReading>,
}

/// What `GET /servers/{id}/metrics` answers for a remote server: what its
/// agent pushed, as the panel keeps it.
pub fn metrics_of(state: &AppState, server: &server::Model) -> AgentMetricsResponse {
    let kept = state.agent_metrics.server(&server.server_id);
    let message = kept.is_none().then(|| {
        "no metrics agent pushed for this server since the panel started: install one with POST \
         /servers/{id}/agent/install"
            .to_owned()
    });
    AgentMetricsResponse {
        source: if kept.is_some() { "agent" } else { "none" },
        metrics: kept.map(|kept| {
            let containers: Vec<ContainerReading> =
                kept.containers_by_name().into_iter().cloned().collect();
            AgentMetricsView {
                host: kept.latest_host().copied(),
                history: kept.host.into_iter().collect(),
                containers,
            }
        }),
        last_push_at: server.agent_last_push_at,
        agent_version: server.agent_version.clone(),
        message,
    }
}
