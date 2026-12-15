//! WebSocket handlers for real-time terminal, logs, stats, and deployment streaming.
//!
//! Maps to: dokploy/server/src/utils/ws.ts + dokploy/server/src/services/*.ws.ts
//!
//! Endpoints:
//! - `/ws/terminal` — interactive SSH terminal via russh PTY (bidirectional)
//! - `/ws/docker-container-logs` — container log streaming via bollard (server -> client)
//! - `/ws/compose-service-logs` — log stream of one service of a compose stack (server -> client)
//! - `/ws/docker-container-terminal` — interactive container exec via bollard (bidirectional),
//!   or with `?mode=attach` the main process of the container (DCK-017)
//! - `/ws/terminals/{id}` — a browser attached to a named terminal session: what the session
//!   keeps of its past, then what comes, to every browser attached to it (SRV-028)
//! - `/ws/listen-deployment` — deployment log file streaming (server -> client)
//! - `/ws/listen-docker-stats-monitoring` — container stats via bollard (server -> client)
//! - `/ws/drawer-logs` — arbitrary log file streaming (server -> client)
//!
//! Auth: session cookie or `Sec-WebSocket-Protocol: bearer.{api_key}`.
//! Keep-alive: ping every 45 seconds.
//!
//! The two terminals, `/ws/terminal` and `/ws/docker-container-terminal`,
//! and the sockets of named sessions open only where the server lets them:
//! its terminal must be on and the address of the connection on its
//! allow-list (SRV-020). Each connection goes to the audit log when it
//! opens, when it closes, and when it is refused.
//!
//! Every terminal socket reads the `resize` control message of the admin's
//! terminal, sent as text where typed input goes, and resizes what is behind
//! it; the message is never typed into the shell (SRV-029).

#![allow(
    clippy::match_wildcard_for_single_variants,
    clippy::match_same_arms,
    clippy::collapsible_if,
    clippy::cast_possible_truncation,
    clippy::single_match_else
)]

use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::response::IntoResponse;
use futures_util::StreamExt;
use serde::Deserialize;
use tokio::sync::{RwLock, mpsc};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::middleware::ws_rate_limit::WsConnectionGuard;
use crate::state::AppState;
use crate::terminal::{self, Event, Session};
use oxploy_domain::groups::{Capability, CapabilityResource};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::server::{ServerContext, is_local_server_id};

/// Keep-alive ping interval in seconds.
const PING_INTERVAL_SECS: u64 = 45;

/// Interval for re-validating the credentials of live WS connections.
///
/// A live PTY/exec socket must not outlive its auth: revocation, expiry,
/// the 24h rolling window, or an admin ban (which revokes sessions) all
/// terminate the connection on the next tick.
const REAUTH_INTERVAL_SECS: u64 = 30;

/// Close code sent when a live connection's credentials stop validating.
const CLOSE_AUTH_EXPIRED: u16 = 4001;

/// Close code sent when the server of a terminal does not let it open.
const CLOSE_TERMINAL_REFUSED: u16 = 4003;

/// Credential captured at upgrade time and re-validated periodically.
#[derive(Clone)]
pub(crate) enum WsCredential {
    /// Raw session token (from the `__Host-oxploy_session` cookie).
    Session(String),
    /// Raw API key (from `Sec-WebSocket-Protocol: bearer.{key}`).
    ApiKey(String),
}

impl WsCredential {
    /// Extract the re-validatable credential from the upgrade request
    /// headers (same sources the `AuthUser` extractor accepts).
    #[must_use]
    pub fn from_headers(headers: &axum::http::HeaderMap) -> Option<Self> {
        if let Some(value) =
            headers.get(axum::http::header::SEC_WEBSOCKET_PROTOCOL).and_then(|v| v.to_str().ok())
            && let Some(key) = oxploy_auth::ws_auth::extract_ws_bearer(value)
        {
            return Some(Self::ApiKey(key.to_owned()));
        }
        if let Some(value) = headers.get(axum::http::header::COOKIE).and_then(|v| v.to_str().ok())
            && let Some(token) = oxploy_auth::ws_auth::extract_ws_session_cookie(value)
        {
            return Some(Self::Session(token.to_owned()));
        }
        None
    }
}

/// Re-run the full auth checks (session revocation/expiry/24h window, or
/// API-key validity) against the live store. `false` means the connection
/// must be closed.
pub(crate) async fn ws_credential_still_valid(state: &AppState, cred: &WsCredential) -> bool {
    use oxploy_infra::db::services::auth as auth_service;
    match cred {
        WsCredential::Session(token) => {
            match auth_service::find_session_by_token(
                &state.db,
                &oxploy_auth::hash_session_token(token),
            )
            .await
            {
                Ok(Some(session)) => crate::extractors::session_checks_pass(
                    session.is_revoked,
                    session.expires_at,
                    session.last_active_at,
                ),
                Ok(None) | Err(_) => false,
            }
        }
        WsCredential::ApiKey(key) => crate::extractors::authenticate_api_key(&state.db, key)
            .await
            .is_ok_and(|user| user.is_some()),
    }
}

/// Send a close frame with `code` and `reason`.
async fn close_with(socket: &mut WebSocket, code: u16, reason: &str) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame { code, reason: reason.to_owned().into() })))
        .await;
}

/// Send the auth-expired close frame.
async fn close_auth_expired(socket: &mut WebSocket) {
    close_with(socket, CLOSE_AUTH_EXPIRED, "auth expired or revoked").await;
}

/// What an upgraded terminal carries on from its upgrade: the credential
/// that is checked again while it lives, and what the audit log keeps of it.
struct TerminalConnection {
    reauth: Option<WsCredential>,
    session: Session,
}

/// The address of the TCP connection a request came from, where the server
/// knows it: a router served without connection information gives none.
///
/// Only this address is read. `X-Forwarded-For` says what the client wants
/// it to, so it is no ground to let a connection in by.
#[derive(Clone, Copy, Debug)]
pub struct PeerAddress(pub(crate) Option<std::net::IpAddr>);

impl<S: Send + Sync> FromRequestParts<S> for PeerAddress {
    type Rejection = Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let address =
            parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(peer)| peer.ip());
        std::future::ready(Ok(Self(address)))
    }
}

/// Read the controls of the server of a terminal before its upgrade
/// (SRV-020).
///
/// A refused upgrade goes to the audit log and answers `403`.
async fn check_before_upgrade(state: &AppState, session: &Session) -> Result<(), ApiError> {
    terminal::check_and_audit(&state.db, session).await
}

/// Read the controls of the server of a terminal after its upgrade, for a
/// container whose server was known only once it was found.
///
/// `Ok` gives the context back to open the shell on. `Err` carries what the
/// socket was already told: a refusal goes to the audit log and ends the
/// connection with a close frame, the context closed.
async fn check_after_upgrade(
    socket: &mut WebSocket,
    state: &AppState,
    connection: &mut TerminalConnection,
    ctx: ServerContext,
) -> Result<ServerContext, String> {
    connection.session.on_server(ctx.server_id());
    let session = &connection.session;
    match terminal::check(&state.db, ctx.server_id(), session.address()).await {
        Ok(()) => Ok(ctx),
        Err(refusal) => {
            terminal::note(
                terminal::audit(&state.db, session, Event::Refused(&refusal)).await,
                "terminal.denied",
            );
            close_with(socket, CLOSE_TERMINAL_REFUSED, &refusal.message()).await;
            ctx.close().await;
            Err(refusal.message())
        }
    }
}

/// Write to the audit log that a terminal opened, and say when.
async fn audit_connected(db: &sea_orm::DatabaseConnection, session: &Session) -> Instant {
    terminal::note(terminal::audit(db, session, Event::Connected).await, "terminal.connect");
    Instant::now()
}

/// Write to the audit log that a terminal closed, and why.
async fn audit_disconnected(
    db: &sea_orm::DatabaseConnection,
    session: &Session,
    since: Instant,
    reason: &str,
) {
    terminal::note(
        terminal::audit(
            db,
            session,
            Event::Disconnected { seconds: since.elapsed().as_secs(), reason },
        )
        .await,
        "terminal.disconnect",
    );
}

/// Why a terminal session ended.
const CLOSED_BY_CLIENT: &str = "closed by the client";
/// Why a terminal session ended: the socket stopped carrying.
const CONNECTION_LOST: &str = "the connection was lost";
/// Why a terminal session ended: the shell is no longer there.
const SHELL_GONE: &str = "the shell is gone";
/// Why a terminal session ended: the shell was ended from within.
const SHELL_EXITED: &str = "the shell exited";
/// Why a terminal session ended: the credential stopped validating.
const SIGN_IN_ENDED: &str = "the sign-in ended or was revoked";
/// Why a connection to a named session ended: the process of the session
/// ended while the browser was attached to it.
const SESSION_PROCESS_ENDED: &str = "the process of the terminal ended";

/// What a text frame of a terminal socket is.
#[derive(Debug, PartialEq, Eq)]
enum TerminalInput {
    /// Something typed, which goes to the shell as it is.
    Typed,
    /// The `resize` control message of the admin's terminal, with the size
    /// its terminal has now.
    Resize { cols: u16, rows: u16 },
    /// A control message that asks nothing of the shell: a `resize` with no
    /// size. It is not typed input either.
    Nothing,
}

/// Read a text frame of a terminal socket (SRV-029).
///
/// The admin's terminal sends `{"type":"resize","cols":80,"rows":24}` as
/// text, where what is typed goes too. A JSON object that says it is a
/// resize is never typed into the shell; anything else is typed.
fn read_terminal_input(text: &str) -> TerminalInput {
    let Ok(serde_json::Value::Object(control)) = serde_json::from_str(text) else {
        return TerminalInput::Typed;
    };
    if control.get("type").and_then(serde_json::Value::as_str) != Some("resize") {
        return TerminalInput::Typed;
    }
    let size = |name: &str| {
        control
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .and_then(|size| u16::try_from(size).ok())
            .filter(|size| *size > 0)
    };
    match (size("cols"), size("rows")) {
        (Some(cols), Some(rows)) => TerminalInput::Resize { cols, rows },
        _ => TerminalInput::Nothing,
    }
}

/// Resize what is behind a terminal socket, and say when it could not be.
/// The shell says on its own where it is gone, and the main process of a
/// container without a TTY has nothing to resize, so the socket goes on.
async fn resize_terminal<E: std::fmt::Display>(asked: impl Future<Output = Result<(), E>>) {
    if let Err(e) = asked.await {
        tracing::debug!(error = %e, "the terminal behind a socket was not resized");
    }
}

#[cfg(test)]
mod ws_reauth_tests {
    use super::WsCredential;

    #[test]
    fn credential_from_session_cookie_header() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::COOKIE,
            "__Host-oxploy_session=abc123".parse().expect("valid header value"),
        );
        assert!(matches!(
            WsCredential::from_headers(&headers),
            Some(WsCredential::Session(token)) if token == "abc123"
        ));
    }

    #[test]
    fn credential_from_bearer_subprotocol_header() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::SEC_WEBSOCKET_PROTOCOL,
            "bearer.oxploy_key".parse().expect("valid header value"),
        );
        assert!(matches!(
            WsCredential::from_headers(&headers),
            Some(WsCredential::ApiKey(key)) if key == "oxploy_key"
        ));
    }

    #[test]
    fn credential_missing_when_no_auth_headers() {
        assert!(WsCredential::from_headers(&axum::http::HeaderMap::new()).is_none());
    }

    #[test]
    fn security_drawer_path_stays_under_data_dir() {
        use super::resolve_under_data_dir;
        let base = std::path::Path::new("/var/lib/oxploy");
        for allowed in ["deployments/app/deploy.log", "./a.log", "a/b/c.log"] {
            assert_eq!(
                resolve_under_data_dir(base, allowed),
                Some(base.join(allowed)),
                "{allowed} is inside"
            );
        }
        for refused in ["/etc/passwd", "../secret", "a/../../secret", "..", "a/../b"] {
            assert_eq!(resolve_under_data_dir(base, refused), None, "{refused} climbs out");
        }
    }

    #[cfg(unix)]
    #[test]
    fn security_drawer_symlink_escape_does_not_resolve_inside() {
        use super::path_resolves_inside;
        let root = std::env::temp_dir().join(format!("oxploy-drawer-test-{}", std::process::id()));
        let data = root.join("data");
        let outside = root.join("outside.txt");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&data).expect("data dir");
        std::fs::write(&outside, "secret").expect("outside file");
        std::fs::write(data.join("inside.txt"), "log").expect("inside file");
        std::os::unix::fs::symlink(&outside, data.join("escape.txt")).expect("symlink");
        let base = data.canonicalize().expect("canonical data dir");
        assert!(path_resolves_inside(&base, &data.join("inside.txt")));
        assert!(
            !path_resolves_inside(&base, &data.join("escape.txt")),
            "a symlink to outside the data dir does not resolve inside"
        );
        assert!(!path_resolves_inside(&base, &data.join("not-yet.log")));
        let _ = std::fs::remove_dir_all(&root);
    }
}

// ---------------------------------------------------------------------------
// Query parameter types
// ---------------------------------------------------------------------------

/// Query parameters for `/ws/terminal`.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct TerminalQuery {
    /// Server ID to SSH into.
    pub server_id: String,
    /// Container ID or name (optional, for Docker exec instead of SSH).
    pub container_id: Option<String>,
    /// Columns for PTY (default 80).
    pub cols: Option<u16>,
    /// Rows for PTY (default 24).
    pub rows: Option<u16>,
}

/// Query parameters for `/ws/drawer-logs`.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DrawerLogsQuery {
    /// Path to the log file relative to DATA_DIR.
    pub path: String,
}

/// Query parameters for `/ws/listen-deployment`.
#[derive(Debug, Deserialize)]
pub struct DeploymentLogsQuery {
    /// Application name (used as subdirectory in log path).
    pub app_name: String,
}

/// Query parameters for `/ws/docker-container-logs/{id}`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ContainerLogsQuery {
    /// Target server ID (optional; resolved from the container's owning resource when omitted).
    #[serde(default)]
    pub server_id: Option<String>,
    /// Number of historical lines to tail (default 500).
    pub tail: Option<u64>,
    /// Optional UNIX timestamp lower bound.
    pub since: Option<i64>,
}

/// Query parameters for `/ws/compose-service-logs/{id}`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ComposeServiceLogsQuery {
    /// Service name as Docker knows it: the key in the deployed compose file (CMP-015).
    pub service: String,
    /// Number of historical lines to tail (default 500).
    pub tail: Option<u64>,
    /// Optional UNIX timestamp lower bound.
    pub since: Option<i64>,
}

/// Query parameters for `/ws/docker-container-terminal/{id}`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ContainerTerminalQuery {
    /// Target server ID (optional; resolved from the container's owning resource when omitted).
    #[serde(default)]
    pub server_id: Option<String>,
    /// Initial terminal width in columns.
    pub cols: Option<u16>,
    /// Initial terminal height in rows.
    pub rows: Option<u16>,
    /// `exec`, the default, starts a shell in the container; `attach` joins
    /// the main process of the container (DCK-017).
    #[serde(default)]
    #[param(value_type = Option<String>)]
    pub mode: Option<ContainerTerminalMode>,
}

/// How `/ws/docker-container-terminal/{id}` reaches the container.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerTerminalMode {
    /// A shell started in the container, as `docker exec` does.
    #[default]
    Exec,
    /// The main process of the container, as `docker attach` does (DCK-017).
    Attach,
}

/// Query parameters for `/ws/listen-docker-stats-monitoring/{id}`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ContainerStatsQuery {
    /// Target server ID (optional; resolved from the container's owning resource when omitted).
    #[serde(default)]
    pub server_id: Option<String>,
}

/// Match a Docker container identifier against a managed resource `app_name`.
///
/// Exact matches (plain database/standalone containers) rank ahead of Swarm
/// (`{app_name}.<slot>.<task>`) and Compose (`{app_name}-...` / `{app_name}_...`)
/// prefixes; among prefix matches the longest `app_name` wins.
fn match_app_name(container_id: &str, app_name: &str) -> Option<(bool, usize)> {
    let normalized = container_id.trim_start_matches('/');
    if app_name.is_empty() {
        return None;
    }
    if normalized == app_name {
        return Some((true, app_name.len()));
    }
    let rest = normalized.strip_prefix(app_name)?;
    if rest.starts_with('.') || rest.starts_with('-') || rest.starts_with('_') {
        Some((false, app_name.len()))
    } else {
        None
    }
}

/// A managed resource that a container belongs to: its kind, for the
/// capability checks (IAM-033), and the server it is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContainerOwner {
    /// The kind of the resource, which tells what capability is asked.
    pub resource: CapabilityResource,
    /// The server the resource is on (`None` means the local host).
    pub server_id: Option<String>,
}

/// Look up the managed resource a container name stands for: an
/// application, a preview of one, a compose, a database or a redis service.
///
/// Returns `Ok(Some(owner))` when a resource matched, or `Ok(None)` when
/// `container_id` does not match any stored resource name (for example, a
/// raw Docker container hex ID or a container the panel does not manage).
async fn lookup_container_owner(
    db: &sea_orm::DatabaseConnection,
    container_id: &str,
) -> Result<Option<ContainerOwner>, oxploy_infra::error::InfraError> {
    use oxploy_infra::db::services::{core as core_svc, infra as infra_svc};
    use oxploy_infra::error::InfraError;

    let mut best: Option<((bool, usize), ContainerOwner)> = None;
    let mut consider =
        |app_name: &str, server_id: &Option<String>, resource: CapabilityResource| {
            if let Some(rank) = match_app_name(container_id, app_name)
                && best.as_ref().is_none_or(|(best_rank, _)| rank > *best_rank)
            {
                best = Some((rank, ContainerOwner { resource, server_id: server_id.clone() }));
            }
        };

    let apps = core_svc::find_all_applications(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to list applications: {e}")))?;
    let mut app_servers = std::collections::HashMap::with_capacity(apps.len());
    for app in &apps {
        consider(&app.app_name, &app.server_id, CapabilityResource::Application);
        app_servers.insert(app.application_id.as_str(), app.server_id.clone());
    }

    let previews = infra_svc::find_all_preview_deployments(db).await.map_err(|e| {
        InfraError::OperationFailed(format!("failed to list preview deployments: {e}"))
    })?;
    for preview in &previews {
        let server_id = app_servers.get(preview.application_id.as_str()).cloned().flatten();
        consider(&preview.app_name, &server_id, CapabilityResource::Application);
    }

    let composes = core_svc::find_all_composes(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to list composes: {e}")))?;
    for compose in &composes {
        consider(&compose.app_name, &compose.server_id, CapabilityResource::Compose);
    }

    let postgres_list = infra_svc::find_all_postgres(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to list postgres: {e}")))?;
    for pg in &postgres_list {
        consider(&pg.app_name, &pg.server_id, CapabilityResource::Database);
    }

    let mysql_list = infra_svc::find_all_mysql(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to list mysql: {e}")))?;
    for m in &mysql_list {
        consider(&m.app_name, &m.server_id, CapabilityResource::Database);
    }

    let mariadb_list = infra_svc::find_all_mariadb(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to list mariadb: {e}")))?;
    for m in &mariadb_list {
        consider(&m.app_name, &m.server_id, CapabilityResource::Database);
    }

    let mongo_list = infra_svc::find_all_mongo(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to list mongo: {e}")))?;
    for m in &mongo_list {
        consider(&m.app_name, &m.server_id, CapabilityResource::Database);
    }

    let redis_list = infra_svc::find_all_redis(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to list redis: {e}")))?;
    for r in &redis_list {
        consider(&r.app_name, &r.server_id, CapabilityResource::Redis);
    }

    let libsql_list = infra_svc::find_all_libsql(db)
        .await
        .map_err(|e| InfraError::OperationFailed(format!("failed to list libsql: {e}")))?;
    for l in &libsql_list {
        consider(&l.app_name, &l.server_id, CapabilityResource::Database);
    }

    Ok(best.map(|(_, owner)| owner))
}

/// The kind a capability is asked on for `container_id`: the kind of the
/// managed resource the container belongs to, or the server when the panel
/// manages none by that name. A capability granted on the server covers
/// every container on it.
pub(crate) async fn container_capability_resource(
    db: &sea_orm::DatabaseConnection,
    container_id: &str,
) -> Result<CapabilityResource, ApiError> {
    Ok(lookup_container_owner(db, container_id)
        .await
        .map_err(ApiError::from)?
        .map_or(CapabilityResource::Server, |owner| owner.resource))
}

/// Require `capability` on the resource that owns `container_id` (IAM-033).
pub(crate) async fn require_container_capability(
    db: &sea_orm::DatabaseConnection,
    auth: &AuthUser,
    container_id: &str,
    capability: Capability,
) -> Result<(), ApiError> {
    let resource = container_capability_resource(db, container_id).await?;
    auth.require_capability(resource, capability)
}

/// Require `capability` on what a terminal target opens: the server for a
/// shell on it, or the resource that owns the container.
pub(crate) async fn require_target_capability(
    db: &sea_orm::DatabaseConnection,
    auth: &AuthUser,
    target: &crate::terminal_sessions::Target,
    capability: Capability,
) -> Result<(), ApiError> {
    match target {
        crate::terminal_sessions::Target::Server { .. } => {
            auth.require_capability(CapabilityResource::Server, capability)
        }
        crate::terminal_sessions::Target::Container { container_id, .. } => {
            require_container_capability(db, auth, container_id, capability).await
        }
    }
}

/// Resolve a single [`ServerContext`] (and SSH tunnel, when remote) for a
/// WebSocket container operation.
///
/// 1. When `explicit_server_id` is non-empty, resolves that server directly
///    via [`ServerContext::resolve`] (never falling back to local).
/// 2. Otherwise matches `container_id` against managed resources in Postgres
///    and resolves the owning server.
/// 3. If `container_id` is an opaque Docker ID or unmanaged container name,
///    checks the local daemon and then registered remote servers, closing any
///    probe tunnel that does not own the container and keeping the single
///    matching tunnel for the life of the WebSocket connection.
pub(crate) async fn resolve_container_server(
    db: &sea_orm::DatabaseConnection,
    container_id: &str,
    explicit_server_id: Option<&str>,
) -> Result<ServerContext, oxploy_infra::error::InfraError> {
    if let Some(sid) = explicit_server_id.filter(|s| !s.is_empty()) {
        return ServerContext::resolve(db, Some(sid)).await;
    }

    if let Some(owner) = lookup_container_owner(db, container_id).await? {
        return ServerContext::resolve(db, owner.server_id.as_deref()).await;
    }

    if let Ok(local) = ServerContext::resolve(db, None).await {
        if local.docker().inspect_container(container_id).await.is_ok() {
            return Ok(local);
        }
        local.close().await;
    }

    let servers = oxploy_infra::db::services::core::find_all_servers(db).await.map_err(|e| {
        oxploy_infra::error::InfraError::OperationFailed(format!("failed to list servers: {e}"))
    })?;

    for server in servers {
        if is_local_server_id(Some(&server.server_id)) {
            continue;
        }
        let Ok(ctx) = ServerContext::resolve(db, Some(&server.server_id)).await else {
            continue;
        };
        if ctx.docker().inspect_container(container_id).await.is_ok() {
            return Ok(ctx);
        }
        ctx.close().await;
    }

    Err(oxploy_infra::error::InfraError::OperationFailed(format!(
        "container {container_id} not found on local or any configured server"
    )))
}

// ---------------------------------------------------------------------------
// 1. /ws/terminal — SSH terminal (russh PTY)
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for SSH terminal access.
///
/// If `container_id` is provided, uses Docker exec instead of SSH.
/// If `server_id` is "local", connects to the local machine's shell.
///
/// The server must let the terminal open: its terminal is on, and the
/// address of the connection is on its allow-list. Otherwise the upgrade is
/// refused with a `403` and nothing is opened (SRV-020).
#[instrument(skip(ws, state, auth, headers))]
#[utoipa::path(
    get,
    path = "/ws/terminal",
    operation_id = "ws_terminal_ws",
    tag = "ws",
    servers((url = "/")),
    params(TerminalQuery),
    responses((status = SWITCHING_PROTOCOLS, description = "The connection upgrades to the Oxploy WebSocket protocol.")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn terminal_ws(
    _ws_guard: WsConnectionGuard,
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    PeerAddress(address): PeerAddress,
    Query(query): Query<TerminalQuery>,
) -> Result<impl IntoResponse, ApiError> {
    // Interactive shell on a remote server — mirror the REST server terminal
    // routes (Execute/Server).
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    match query.container_id.as_deref().filter(|id| !id.is_empty()) {
        Some(container_id) => {
            require_container_capability(&state.db, &auth, container_id, Capability::Terminal)
                .await?;
        }
        None => auth.require_capability(CapabilityResource::Server, Capability::Terminal)?,
    }
    let reauth = WsCredential::from_headers(&headers);
    let session =
        Session::new(&auth, Some(query.server_id.clone()), query.container_id.clone(), address);
    check_before_upgrade(&state, &session).await?;
    let connection = TerminalConnection { reauth, session };
    Ok(ws.on_upgrade(move |socket| async move {
        let _ws_guard = _ws_guard;
        handle_terminal(socket, state, query, connection).await
    }))
}

/// Handle interactive SSH/Docker terminal session.
// Complexity is inherent: interactive terminal loop: select over PTY/stdin/reauth/ping arms.
async fn handle_terminal(
    mut socket: WebSocket,
    state: AppState,
    query: TerminalQuery,
    connection: TerminalConnection,
) {
    let cols = query.cols.unwrap_or(80);
    let rows = query.rows.unwrap_or(24);

    // If container_id is provided, delegate to Docker exec terminal
    if let Some(container_id) = query.container_id.as_deref() {
        handle_docker_exec_terminal(
            &mut socket,
            &state,
            container_id,
            Some(query.server_id.as_str()),
            cols,
            rows,
            connection,
        )
        .await;
        return;
    }
    let TerminalConnection { reauth, session } = connection;

    // Look up the server from DB to get SSH connection details
    let server = match oxploy_infra::db::services::core::find_server_by_id(
        &state.db,
        &query.server_id,
    )
    .await
    {
        Ok(Some(s)) => s,
        Ok(None) => {
            let _ = socket.send(Message::Text("Server not found".into())).await;
            return;
        }
        Err(e) => {
            let _ = socket.send(Message::Text(format!("DB error: {e}").into())).await;
            return;
        }
    };

    // Acquire a pooled SSH connection (honoring any configured jump_server_id).
    if server.ssh_key_id.is_none() {
        let _ = socket.send(Message::Text("No SSH key configured for this server".into())).await;
        return;
    }

    let known_hosts_path =
        oxploy_infra::ssh::SshClient::default_known_hosts_path(&state.config.data_dir);
    let ssh_client = match oxploy_infra::ssh::SshPool::global()
        .acquire_for_server(&state.db, &server.server_id, &known_hosts_path)
        .await
    {
        Ok(c) => c,
        Err(e) => {
            let _ = socket.send(Message::Text(format!("SSH connection failed: {e}").into())).await;
            return;
        }
    };

    // Open a PTY shell
    let mut pty = match ssh_client.open_pty_shell(cols, rows).await {
        Ok(p) => p,
        Err(e) => {
            let _ = socket.send(Message::Text(format!("PTY open failed: {e}").into())).await;
            return;
        }
    };

    let opened = audit_connected(&state.db, &session).await;

    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

    let reason = 'session: {
        loop {
            tokio::select! {
                msg = socket.recv() => {
                    match msg {
                        Some(Ok(Message::Text(text))) => match read_terminal_input(&text) {
                            TerminalInput::Typed => {
                                if pty.write_stdin(text.as_bytes()).await.is_err() {
                                    break 'session SHELL_GONE;
                                }
                            }
                            TerminalInput::Resize { cols, rows } => {
                                resize_terminal(pty.resize(cols, rows)).await;
                            }
                            TerminalInput::Nothing => {}
                        },
                        Some(Ok(Message::Binary(data))) => {
                            if pty.write_stdin(&data).await.is_err() {
                                break 'session SHELL_GONE;
                            }
                        }
                        Some(Ok(Message::Close(_)) | Err(_)) | None => break 'session CLOSED_BY_CLIENT,
                        Some(Ok(Message::Ping(data))) => {
                            let _ = socket.send(Message::Pong(data)).await;
                        }
                        _ => {}
                    }
                }
                event = pty.recv() => {
                    match event {
                        Some(oxploy_infra::ssh::PtyEvent::Stdout(data)) => {
                            if socket.send(Message::Binary(data.into())).await.is_err() {
                                break 'session CONNECTION_LOST;
                            }
                        }
                        Some(oxploy_infra::ssh::PtyEvent::Stderr(data)) => {
                            if socket.send(Message::Binary(data.into())).await.is_err() {
                                break 'session CONNECTION_LOST;
                            }
                        }
                        Some(oxploy_infra::ssh::PtyEvent::Exit(_)) => break 'session SHELL_EXITED,
                        Some(oxploy_infra::ssh::PtyEvent::Other) => {}
                        None => break 'session SHELL_GONE,
                    }
                }
                _ = ping_interval.tick() => {
                    if socket.send(Message::Ping(vec![].into())).await.is_err() {
                        break 'session CONNECTION_LOST;
                    }
                }
                _ = reauth_interval.tick() => {
                    if let Some(cred) = &reauth
                        && !ws_credential_still_valid(&state, cred).await
                    {
                        close_auth_expired(&mut socket).await;
                        break 'session SIGN_IN_ENDED;
                    }
                }
            }
        }
    };

    drop(pty);
    drop(ssh_client);
    oxploy_infra::ssh::SshPool::global().touch(&server.server_id).await;
    audit_disconnected(&state.db, &session, opened, reason).await;
}

/// What a terminal socket has behind it in a container, that a `resize`
/// control message resizes.
#[derive(Clone, Copy)]
enum Behind<'a> {
    /// A shell started in the container.
    Exec {
        /// The Docker of the server of the container.
        docker: &'a oxploy_infra::docker::DockerClient,
        /// The exec.
        exec_id: &'a str,
    },
    /// The main process of the container, whose TTY is the container's.
    Container {
        /// The Docker of the server of the container.
        docker: &'a oxploy_infra::docker::DockerClient,
        /// The container.
        container_id: &'a str,
    },
}

impl Behind<'_> {
    async fn resize(self, cols: u16, rows: u16) -> Result<(), oxploy_infra::error::InfraError> {
        match self {
            Self::Exec { docker, exec_id } => docker.resize_exec(exec_id, cols, rows).await,
            Self::Container { docker, container_id } => {
                docker.resize_container_tty(container_id, cols, rows).await
            }
        }
    }
}

/// Relay an attached Docker exec TTY stream over a WebSocket until either
/// side closes or live credential re-validation fails.
///
/// Writes the session to the audit log as it opens and as it ends, and says
/// why it ended. A `resize` control message resizes `behind` (SRV-029).
async fn relay_exec_tty<O, I>(
    socket: &mut WebSocket,
    state: &AppState,
    output: O,
    input: I,
    connection: &TerminalConnection,
    send_close_on_eof: bool,
    behind: Behind<'_>,
) -> &'static str
where
    O: futures_util::Stream<Item = Result<bollard::container::LogOutput, bollard::errors::Error>>,
    I: tokio::io::AsyncWrite,
{
    use tokio::io::AsyncWriteExt;

    let opened = audit_connected(&state.db, &connection.session).await;

    let mut exec_output = std::pin::pin!(output);
    let mut stdin_handle = std::pin::pin!(input);
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

    let reason = 'relay: {
        loop {
            tokio::select! {
                // Cancellation safety: StreamExt::next is cancel-safe.
                chunk = exec_output.next() => {
                    match chunk {
                        Some(Ok(
                            bollard::container::LogOutput::StdOut { message }
                            | bollard::container::LogOutput::StdErr { message }
                            | bollard::container::LogOutput::Console { message },
                        )) => {
                            if !message.is_empty()
                                && socket.send(Message::Binary(message)).await.is_err()
                            {
                                break 'relay CONNECTION_LOST;
                            }
                        }
                        Some(Ok(_)) => {}
                        Some(Err(_)) | None => {
                            if send_close_on_eof {
                                let _ = socket.send(Message::Close(None)).await;
                            }
                            break 'relay SHELL_EXITED;
                        }
                    }
                }
                // Cancellation safety: WebSocket::recv is cancel-safe.
                msg = socket.recv() => {
                    match msg {
                        Some(Ok(Message::Binary(data))) => {
                            if stdin_handle.write_all(&data).await.is_err() {
                                break 'relay SHELL_GONE;
                            }
                        }
                        Some(Ok(Message::Text(text))) => match read_terminal_input(&text) {
                            TerminalInput::Typed => {
                                if stdin_handle.write_all(text.as_bytes()).await.is_err() {
                                    break 'relay SHELL_GONE;
                                }
                            }
                            TerminalInput::Resize { cols, rows } => {
                                resize_terminal(behind.resize(cols, rows)).await;
                            }
                            TerminalInput::Nothing => {}
                        },
                        Some(Ok(Message::Close(_)) | Err(_)) | None => break 'relay CLOSED_BY_CLIENT,
                        Some(Ok(Message::Ping(data))) => {
                            let _ = socket.send(Message::Pong(data)).await;
                        }
                        _ => {}
                    }
                }
                // Cancellation safety: Interval::tick is cancel-safe.
                _ = ping_interval.tick() => {
                    if socket.send(Message::Ping(vec![].into())).await.is_err() {
                        break 'relay CONNECTION_LOST;
                    }
                }
                // Cancellation safety: Interval::tick is cancel-safe.
                _ = reauth_interval.tick() => {
                    if let Some(cred) = connection.reauth.as_ref()
                        && !ws_credential_still_valid(state, cred).await
                    {
                        close_auth_expired(socket).await;
                        break 'relay SIGN_IN_ENDED;
                    }
                }
            }
        }
    };

    audit_disconnected(&state.db, &connection.session, opened, reason).await;
    reason
}

/// Handle Docker exec terminal when container_id is provided.
async fn handle_docker_exec_terminal(
    socket: &mut WebSocket,
    state: &AppState,
    container_id: &str,
    server_id: Option<&str>,
    cols: u16,
    rows: u16,
    mut connection: TerminalConnection,
) {
    use bollard::exec::StartExecResults;

    let ctx = match resolve_container_server(&state.db, container_id, server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("Failed to resolve container server: {e}").into()))
                .await;
            return;
        }
    };

    // The server was read before the upgrade where it was named. One found
    // only now is read here, before a shell opens on it (SRV-020).
    let ctx = if connection.session.named_server().is_none() {
        match check_after_upgrade(socket, state, &mut connection, ctx).await {
            Ok(ctx) => ctx,
            Err(_) => return,
        }
    } else {
        ctx
    };

    {
        let docker = ctx.docker();
        let exec_id = match docker
            .create_exec(
                container_id,
                &[
                    "/bin/sh",
                    "-c",
                    "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi",
                ],
            )
            .await
        {
            Ok(id) => id,
            Err(e) => {
                let _ =
                    socket.send(Message::Text(format!("Failed to create exec: {e}").into())).await;
                ctx.close().await;
                return;
            }
        };

        let _ = docker.resize_exec(&exec_id, cols, rows).await;

        let (output, input) = match docker.start_exec_tty(&exec_id).await {
            Ok(StartExecResults::Attached { output, input }) => (output, input),
            Ok(StartExecResults::Detached) => {
                let _ = socket.send(Message::Text("Exec detached unexpectedly".into())).await;
                ctx.close().await;
                return;
            }
            Err(e) => {
                let _ =
                    socket.send(Message::Text(format!("Failed to start exec: {e}").into())).await;
                ctx.close().await;
                return;
            }
        };

        relay_exec_tty(
            socket,
            state,
            output,
            input,
            &connection,
            false,
            Behind::Exec { docker, exec_id: &exec_id },
        )
        .await;
    }

    ctx.close().await;
}

// ---------------------------------------------------------------------------
// 2. /ws/docker-container-logs — container log streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for container log streaming.
#[instrument(skip(ws, state, auth, headers))]
#[utoipa::path(
    get,
    path = "/ws/docker-container-logs/{id}",
    operation_id = "ws_container_logs_ws",
    tag = "ws",
    servers((url = "/")),
    params(("id" = String, Path), ContainerLogsQuery),
    responses((status = SWITCHING_PROTOCOLS, description = "The connection upgrades to the Oxploy WebSocket protocol.")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn container_logs_ws(
    _ws_guard: WsConnectionGuard,
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(container_id): Path<String>,
    Query(query): Query<ContainerLogsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    require_container_capability(&state.db, &auth, &container_id, Capability::Logs).await?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| async move {
        let _ws_guard = _ws_guard;
        stream_container_logs(socket, state, container_id, query, reauth).await
    }))
}

/// Stream Docker container logs to the connected client.
async fn stream_container_logs(
    mut socket: WebSocket,
    state: AppState,
    container_id: String,
    query: ContainerLogsQuery,
    reauth: Option<WsCredential>,
) {
    let ctx = match resolve_container_server(&state.db, &container_id, query.server_id.as_deref())
        .await
    {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({
                        "error": format!("failed to resolve container server: {e}")
                    })
                    .to_string()
                    .into(),
                ))
                .await;
            return;
        }
    };
    pump_logs(
        socket,
        state,
        ctx,
        LogSource::Container(container_id),
        query.tail,
        query.since,
        reauth,
    )
    .await;
}

/// Where a followed log stream comes from: one container, or a Swarm service,
/// whose logs the manager gathers from every node it runs on.
#[derive(Debug, Clone)]
pub(crate) enum LogSource {
    /// A container's ID.
    Container(String),
    /// A Swarm service's ID.
    Service(String),
}

/// The log stream itself: the logs of `source` on the server `ctx` reaches,
/// which is closed when the stream ends, however it ends.
async fn pump_logs(
    mut socket: WebSocket,
    state: AppState,
    ctx: ServerContext,
    source: LogSource,
    tail: Option<u64>,
    since: Option<i64>,
    reauth: Option<WsCredential>,
) {
    {
        let log_stream = match &source {
            LogSource::Container(id) => {
                StreamExt::left_stream(ctx.docker().container_logs(id, tail.unwrap_or(500), since))
            }
            LogSource::Service(id) => {
                StreamExt::right_stream(ctx.docker().service_logs(id, tail.unwrap_or(500), since))
            }
        };
        let mut stream = std::pin::pin!(log_stream);
        let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
        let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

        loop {
            tokio::select! {
                // Cancellation safety: StreamExt::next is cancel-safe.
                item = stream.next() => {
                    match item {
                        Some(Ok(log_output)) => {
                            let text = match log_output {
                                bollard::container::LogOutput::StdOut { message }
                                | bollard::container::LogOutput::StdErr { message } => {
                                    String::from_utf8_lossy(&message).into_owned()
                                }
                                bollard::container::LogOutput::Console { message } => {
                                    String::from_utf8_lossy(&message).into_owned()
                                }
                                _ => String::new(),
                            };
                            if !text.is_empty()
                                && socket.send(Message::Text(text.into())).await.is_err()
                            {
                                break;
                            }
                        }
                        Some(Err(_)) | None => break,
                    }
                }
                // Cancellation safety: WebSocket::recv is cancel-safe.
                msg = socket.recv() => {
                    match msg {
                        Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                        Some(Ok(Message::Ping(data))) => {
                            let _ = socket.send(Message::Pong(data)).await;
                        }
                        _ => {}
                    }
                }
                // Cancellation safety: Interval::tick is cancel-safe.
                _ = ping_interval.tick() => {
                    if socket.send(Message::Ping(vec![].into())).await.is_err() {
                        break;
                    }
                }
                // Cancellation safety: Interval::tick is cancel-safe.
                _ = reauth_interval.tick() => {
                    if let Some(cred) = &reauth
                        && !ws_credential_still_valid(&state, cred).await
                    {
                        close_auth_expired(&mut socket).await;
                        break;
                    }
                }
            }
        }
    }

    ctx.close().await;
}

/// Upgrade HTTP to WebSocket for the log stream of one service of a compose
/// stack (CMP-015).
///
/// `service` names the service as Docker knows it: the key in the deployed
/// compose file. A compose project streams its first container's logs and a
/// Swarm stack its service's logs, from the compose's own server, with one
/// tunnel for the life of the connection. A service Docker holds nothing of
/// fails the handshake with a `404` that names the services the stack does
/// have.
#[instrument(skip(ws, state, auth, headers))]
#[utoipa::path(
    get,
    path = "/ws/compose-service-logs/{id}",
    operation_id = "ws_compose_service_logs_ws",
    tag = "ws",
    servers((url = "/")),
    params(("id" = String, Path), ComposeServiceLogsQuery),
    responses((status = SWITCHING_PROTOCOLS, description = "The connection upgrades to the Oxploy WebSocket protocol.")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn compose_service_logs_ws(
    _ws_guard: WsConnectionGuard,
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(compose_id): Path<String>,
    Query(query): Query<ComposeServiceLogsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    auth.require_capability(CapabilityResource::Compose, Capability::Logs)?;
    let (ctx, source) =
        crate::routers::compose::service_log_source(&state, &compose_id, &query.service).await?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| async move {
        let _ws_guard = _ws_guard;
        pump_logs(socket, state, ctx, source, query.tail, query.since, reauth).await
    }))
}

// ---------------------------------------------------------------------------
// 3. /ws/docker-container-terminal — interactive Docker exec (bidirectional)
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for interactive container terminal.
///
/// The server of the container must let the terminal open: its terminal is
/// on, and the address of the connection is on its allow-list. The server is
/// the one `server_id` names, else the one of the container among the
/// managed resources; a container that names no server before the upgrade
/// is checked once its server is found, and the connection then ends with a
/// close frame. A refusal before the upgrade answers `403` (SRV-020).
#[instrument(skip(ws, state, auth, headers))]
#[utoipa::path(
    get,
    path = "/ws/docker-container-terminal/{id}",
    operation_id = "ws_container_terminal_ws",
    tag = "ws",
    servers((url = "/")),
    params(("id" = String, Path), ContainerTerminalQuery),
    responses((status = SWITCHING_PROTOCOLS, description = "The connection upgrades to the Oxploy WebSocket protocol.")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn container_terminal_ws(
    _ws_guard: WsConnectionGuard,
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    PeerAddress(address): PeerAddress,
    Path(container_id): Path<String>,
    Query(query): Query<ContainerTerminalQuery>,
) -> Result<impl IntoResponse, ApiError> {
    // Exec shell in a container — mirror the REST docker exec routes
    // (Execute/Docker).
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    require_container_capability(&state.db, &auth, &container_id, Capability::Terminal).await?;
    let reauth = WsCredential::from_headers(&headers);
    let server_id = match query.server_id.as_deref().filter(|s| !s.is_empty()) {
        Some(id) => Some(id.to_owned()),
        None => lookup_container_owner(&state.db, &container_id)
            .await?
            .and_then(|owner| owner.server_id),
    };
    let session = Session::new(&auth, server_id, Some(container_id.clone()), address);
    check_before_upgrade(&state, &session).await?;
    let connection = TerminalConnection { reauth, session };
    Ok(ws.on_upgrade(move |socket| async move {
        let _ws_guard = _ws_guard;
        handle_container_terminal(socket, state, container_id, query, connection).await
    }))
}

/// Bidirectional terminal: create a Docker exec, relay WebSocket input as
/// stdin, stream exec stdout/stderr back as WebSocket messages.
// Complexity is inherent: interactive container loop: select over attach/stdin/reauth/ping arms.
async fn handle_container_terminal(
    mut socket: WebSocket,
    state: AppState,
    container_id: String,
    query: ContainerTerminalQuery,
    mut connection: TerminalConnection,
) {
    let ctx = match resolve_container_server(&state.db, &container_id, query.server_id.as_deref())
        .await
    {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({
                        "error": format!("failed to resolve container server: {e}")
                    })
                    .to_string()
                    .into(),
                ))
                .await;
            return;
        }
    };

    // The server was read before the upgrade where the container named one.
    // One found only now is read here, before a shell opens on it (SRV-020).
    let ctx = if connection.session.named_server().is_none() {
        match check_after_upgrade(&mut socket, &state, &mut connection, ctx).await {
            Ok(ctx) => ctx,
            Err(_) => return,
        }
    } else {
        ctx
    };

    {
        let docker = ctx.docker();
        // `exec`, the default, starts a shell in the container. `attach`
        // joins the main process of the container instead, and runs nothing
        // (DCK-017). `exec_id` says which one a `resize` is for.
        let mut exec_id: Option<String> = None;
        let exec_result = match query.mode.unwrap_or_default() {
            ContainerTerminalMode::Attach => {
                match docker.attach_container_tty(&container_id).await {
                    Ok(attached) => attached,
                    Err(e) => {
                        let _ = socket
                            .send(Message::Text(
                                serde_json::json!({ "error": format!("attach failed: {e}") })
                                    .to_string()
                                    .into(),
                            ))
                            .await;
                        ctx.close().await;
                        return;
                    }
                }
            }
            ContainerTerminalMode::Exec => {
                // Create the exec instance in the container
                let created = match docker
                    .create_exec(
                        &container_id,
                        &["/bin/sh", "-c", "TERM=xterm-256color; export TERM; exec /bin/sh"],
                    )
                    .await
                {
                    Ok(id) => id,
                    Err(e) => {
                        let _ = socket
                            .send(Message::Text(
                                serde_json::json!({ "error": format!("exec create failed: {e}") })
                                    .to_string()
                                    .into(),
                            ))
                            .await;
                        ctx.close().await;
                        return;
                    }
                };

                if query.cols.is_some() || query.rows.is_some() {
                    let _ = docker
                        .resize_exec(&created, query.cols.unwrap_or(80), query.rows.unwrap_or(24))
                        .await;
                }

                // Start the exec with TTY enabled. Returns Attached { output, input }.
                let started = match docker.start_exec_tty(&created).await {
                    Ok(result) => result,
                    Err(e) => {
                        let _ = socket
                            .send(Message::Text(
                                serde_json::json!({ "error": format!("exec start failed: {e}") })
                                    .to_string()
                                    .into(),
                            ))
                            .await;
                        ctx.close().await;
                        return;
                    }
                };
                exec_id = Some(created);
                started
            }
        };

        let behind = match exec_id.as_deref() {
            Some(exec_id) => Behind::Exec { docker, exec_id },
            None => Behind::Container { docker, container_id: &container_id },
        };

        let bollard::exec::StartExecResults::Attached { output, input } = exec_result else {
            let _ = socket
                .send(Message::Text("{\"error\": \"exec detached unexpectedly\"}".into()))
                .await;
            ctx.close().await;
            return;
        };

        relay_exec_tty(&mut socket, &state, output, input, &connection, true, behind).await;
    }

    ctx.close().await;
}

// ---------------------------------------------------------------------------
// 3b. /ws/terminals/{id} — a browser attached to a named terminal session
// ---------------------------------------------------------------------------

/// Close code sent when the process of the session a browser is attached to
/// has ended.
const CLOSE_SESSION_ENDED: u16 = 4004;

/// The past of a session is sent to a browser in pieces of this many bytes.
const REPLAY_PIECE: usize = 64 * 1024;

/// Clears the screen and puts the cursor home: sent before the past of a
/// session is sent again to a browser that fell behind.
const CLEAR_SCREEN: &[u8] = b"\x1b[2J\x1b[H";

/// Send `lead`, then what a session keeps of its past, in pieces. Says
/// whether the socket took all of it.
async fn replay(socket: &mut WebSocket, lead: &[u8], scrollback: &[u8]) -> bool {
    if !lead.is_empty() && socket.send(Message::Binary(lead.to_vec().into())).await.is_err() {
        return false;
    }
    for piece in scrollback.chunks(REPLAY_PIECE) {
        if socket.send(Message::Binary(piece.to_vec().into())).await.is_err() {
            return false;
        }
    }
    true
}

/// Upgrade HTTP to WebSocket for a browser to join a named terminal session
/// (SRV-028).
///
/// The browser first reads what the session keeps of what its process wrote,
/// then what it writes from now on, as every browser attached to it does.
/// What the browser sends goes to the process. The session goes on when the
/// browser leaves. The user needs the terminal permission of the target of
/// the session, and the server must let the terminal open, as for any
/// terminal: a refusal before the upgrade answers `403` (SRV-020).
#[instrument(skip(ws, state, auth, headers))]
#[utoipa::path(
    get,
    path = "/ws/terminals/{id}",
    operation_id = "ws_terminal_session_ws",
    tag = "ws",
    servers((url = "/")),
    params(("id" = String, Path)),
    responses((status = SWITCHING_PROTOCOLS, description = "The connection upgrades to the Oxploy WebSocket protocol.")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn terminal_session_ws(
    _ws_guard: WsConnectionGuard,
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    PeerAddress(address): PeerAddress,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let session = state
        .terminals
        .get(&id)
        .ok_or_else(|| ApiError::NotFound(format!("terminal session {id} is gone")))?;
    session.target().require_terminal(&auth)?;
    require_target_capability(&state.db, &auth, session.target(), Capability::Terminal).await?;
    let audit = Session::new(
        &auth,
        session.server_id().map(str::to_owned),
        session.target().container_id().map(str::to_owned),
        address,
    )
    .named(Some(session.name().to_owned()));
    check_before_upgrade(&state, &audit).await?;
    let reauth = WsCredential::from_headers(&headers);
    let connection = TerminalConnection { reauth, session: audit };
    Ok(ws.on_upgrade(move |socket| async move {
        let _ws_guard = _ws_guard;
        relay_session(socket, state, session, connection).await
    }))
}

/// A browser attached to a named session: its past, then what comes, to the
/// browser; what the browser sends, to the process of the session. A
/// `resize` from a browser gives the session its size. Ends when the browser
/// leaves, its credential stops validating, or the process of the session
/// ends.
async fn relay_session(
    mut socket: WebSocket,
    state: AppState,
    session: Arc<crate::terminal_sessions::TerminalSession>,
    connection: TerminalConnection,
) {
    use crate::terminal_sessions::{Live, State};
    use tokio::sync::broadcast::error::RecvError;

    let (_attachment, caught_up) = session.attach();
    let mut caught_up = caught_up;
    let opened = audit_connected(&state.db, &connection.session).await;

    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));
    let mut resync = false;

    let reason = 'attached: {
        if !replay(&mut socket, &[], &caught_up.scrollback).await {
            break 'attached CONNECTION_LOST;
        }
        if caught_up.state != State::Running {
            close_with(&mut socket, CLOSE_SESSION_ENDED, SESSION_PROCESS_ENDED).await;
            break 'attached SESSION_PROCESS_ENDED;
        }
        loop {
            tokio::select! {
                // Cancellation safety: broadcast::Receiver::recv is cancel-safe.
                live = caught_up.live.recv() => match live {
                    Ok(Live::Output { seq, data }) => {
                        // What was written before the browser read the past is in it already.
                        if seq > caught_up.seq
                            && socket.send(Message::Binary(data.to_vec().into())).await.is_err()
                        {
                            break 'attached CONNECTION_LOST;
                        }
                    }
                    Ok(Live::Exited) => {
                        close_with(&mut socket, CLOSE_SESSION_ENDED, SESSION_PROCESS_ENDED).await;
                        break 'attached SESSION_PROCESS_ENDED;
                    }
                    // The browser fell behind: it is brought up to date from what the session keeps.
                    Err(RecvError::Lagged(_)) => resync = true,
                    Err(RecvError::Closed) => break 'attached SHELL_GONE,
                },
                // Cancellation safety: WebSocket::recv is cancel-safe.
                msg = socket.recv() => match msg {
                    Some(Ok(Message::Binary(data))) => {
                        if session.write(data.to_vec()).await.is_err() {
                            break 'attached SHELL_GONE;
                        }
                    }
                    // The session has one size: the last one a browser
                    // attached to it asked for.
                    Some(Ok(Message::Text(text))) => match read_terminal_input(&text) {
                        TerminalInput::Typed => {
                            if session.write(text.as_bytes().to_vec()).await.is_err() {
                                break 'attached SHELL_GONE;
                            }
                        }
                        TerminalInput::Resize { cols, rows } => {
                            if session.resize(cols, rows).await.is_err() {
                                break 'attached SHELL_GONE;
                            }
                        }
                        TerminalInput::Nothing => {}
                    },
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break 'attached CLOSED_BY_CLIENT,
                    Some(Ok(Message::Ping(data))) => {
                        let _ = socket.send(Message::Pong(data)).await;
                    }
                    _ => {}
                },
                // Cancellation safety: Interval::tick is cancel-safe.
                _ = ping_interval.tick() => {
                    if socket.send(Message::Ping(vec![].into())).await.is_err() {
                        break 'attached CONNECTION_LOST;
                    }
                }
                // Cancellation safety: Interval::tick is cancel-safe.
                _ = reauth_interval.tick() => {
                    if let Some(cred) = connection.reauth.as_ref()
                        && !ws_credential_still_valid(&state, cred).await
                    {
                        close_auth_expired(&mut socket).await;
                        break 'attached SIGN_IN_ENDED;
                    }
                }
            }
            if resync {
                resync = false;
                caught_up = session.catch_up();
                if !replay(&mut socket, CLEAR_SCREEN, &caught_up.scrollback).await {
                    break 'attached CONNECTION_LOST;
                }
                if caught_up.state != State::Running {
                    close_with(&mut socket, CLOSE_SESSION_ENDED, SESSION_PROCESS_ENDED).await;
                    break 'attached SESSION_PROCESS_ENDED;
                }
            }
        }
    };

    audit_disconnected(&state.db, &connection.session, opened, reason).await;
}

// ---------------------------------------------------------------------------
// 4. /ws/listen-deployment — deployment log file streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for deployment log streaming.
#[instrument(skip(ws, state, auth, headers))]
#[utoipa::path(
    get,
    path = "/ws/listen-deployment/{id}",
    operation_id = "ws_deployment_logs_ws",
    tag = "ws",
    servers((url = "/")),
    params(("id" = String, Path)),
    responses((status = SWITCHING_PROTOCOLS, description = "The connection upgrades to the Oxploy WebSocket protocol.")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deployment_logs_ws(
    _ws_guard: WsConnectionGuard,
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(deployment_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    auth.require_capability(CapabilityResource::Deployment, Capability::Logs)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| async move {
        let _ws_guard = _ws_guard;
        stream_deployment_logs(socket, state, deployment_id, reauth).await
    }))
}

/// Stream deployment log lines to the connected client.
///
/// Combines file-tailed logs with real-time events from the
/// [`DeploymentEventBus`]. File polling acts as a reliable fallback;
/// the event bus provides instant status transitions (building, running,
/// done, error).
// Complexity is inherent: live log tail: select over follow stream/reauth/ping arms.
async fn stream_deployment_logs(
    mut socket: WebSocket,
    state: AppState,
    deployment_id: String,
    reauth: Option<WsCredential>,
) {
    // Look up deployment to get the log path
    let deployment =
        oxploy_infra::db::services::core::find_deployment_by_id(&state.db, &deployment_id).await;

    let log_path = match deployment {
        Ok(Some(d)) => d.log_path,
        _ => {
            let _ = socket
                .send(Message::Text(
                    format!("{{\"error\": \"deployment {deployment_id} not found\"}}").into(),
                ))
                .await;
            return;
        }
    };

    let mut event_rx = state.event_bus.subscribe().await;
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));
    let mut offset: u64 = 0;

    loop {
        tokio::select! {
            // Real-time events from the deploy pipeline
            event = event_rx.recv() => {
                if let Some(msg) = event {
                    if socket.send(Message::Text(msg.into())).await.is_err() {
                        break;
                    }
                }
            }
            _ = interval.tick() => {
                match tokio::fs::read_to_string(&log_path).await {
                    Ok(content) => {
                        let bytes = content.len() as u64;
                        if bytes > offset {
                            let new_content = &content[offset as usize..];
                            if !new_content.is_empty() {
                                if socket
                                    .send(Message::Text(new_content.to_owned().into()))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            offset = bytes;
                        }
                    }
                    Err(_) => {
                        // Log file might not exist yet — keep polling
                    }
                }
            }
            _ = ping_interval.tick() => {
                if socket.send(Message::Ping(vec![].into())).await.is_err() {
                    break;
                }
            }
            _ = reauth_interval.tick() => {
                if let Some(cred) = &reauth
                    && !ws_credential_still_valid(&state, cred).await
                {
                    close_auth_expired(&mut socket).await;
                    break;
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(data))) => {
                        let _ = socket.send(Message::Pong(data)).await;
                    }
                    _ => {}
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 5. /ws/listen-docker-stats-monitoring — container stats streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for container stats monitoring.
#[instrument(skip(ws, state, auth, headers))]
#[utoipa::path(
    get,
    path = "/ws/listen-docker-stats-monitoring/{id}",
    operation_id = "ws_container_stats_ws",
    tag = "ws",
    servers((url = "/")),
    params(("id" = String, Path), ContainerStatsQuery),
    responses((status = SWITCHING_PROTOCOLS, description = "The connection upgrades to the Oxploy WebSocket protocol.")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn container_stats_ws(
    _ws_guard: WsConnectionGuard,
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(container_id): Path<String>,
    Query(query): Query<ContainerStatsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| async move {
        let _ws_guard = _ws_guard;
        stream_container_stats(socket, state, container_id, query, reauth).await
    }))
}

/// Stream Docker container stats (CPU, memory, network, block I/O).
async fn stream_container_stats(
    mut socket: WebSocket,
    state: AppState,
    container_id: String,
    query: ContainerStatsQuery,
    reauth: Option<WsCredential>,
) {
    let ctx = match resolve_container_server(&state.db, &container_id, query.server_id.as_deref())
        .await
    {
        Ok(ctx) => ctx,
        Err(e) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({
                        "error": format!("failed to resolve container server: {e}")
                    })
                    .to_string()
                    .into(),
                ))
                .await;
            return;
        }
    };

    {
        let stats_stream = ctx.docker().stats(&container_id);
        let mut stream = std::pin::pin!(stats_stream);
        let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
        let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

        loop {
            tokio::select! {
                // Cancellation safety: StreamExt::next is cancel-safe.
                item = stream.next() => {
                    match item {
                        Some(Ok(stats)) => {
                            let json = serde_json::to_string(&stats).unwrap_or_default();
                            if socket.send(Message::Text(json.into())).await.is_err() {
                                break;
                            }
                        }
                        Some(Err(_)) | None => break,
                    }
                }
                // Cancellation safety: WebSocket::recv is cancel-safe.
                msg = socket.recv() => {
                    match msg {
                        Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                        Some(Ok(Message::Ping(data))) => {
                            let _ = socket.send(Message::Pong(data)).await;
                        }
                        _ => {}
                    }
                }
                // Cancellation safety: Interval::tick is cancel-safe.
                _ = ping_interval.tick() => {
                    if socket.send(Message::Ping(vec![].into())).await.is_err() {
                        break;
                    }
                }
                // Cancellation safety: Interval::tick is cancel-safe.
                _ = reauth_interval.tick() => {
                    if let Some(cred) = &reauth
                        && !ws_credential_still_valid(&state, cred).await
                    {
                        close_auth_expired(&mut socket).await;
                        break;
                    }
                }
            }
        }
    }

    ctx.close().await;
}

// ---------------------------------------------------------------------------
// 6. /ws/drawer-logs — arbitrary log file streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for drawer log file streaming.
///
/// Streams the contents of a log file under the data directory, tracking
/// file offset so only new lines are sent.
#[instrument(skip(ws, state, auth, headers))]
#[utoipa::path(
    get,
    path = "/ws/drawer-logs",
    operation_id = "ws_drawer_logs_ws",
    tag = "ws",
    servers((url = "/")),
    params(DrawerLogsQuery),
    responses((status = SWITCHING_PROTOCOLS, description = "The connection upgrades to the Oxploy WebSocket protocol.")),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn drawer_logs_ws(
    _ws_guard: WsConnectionGuard,
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Query(query): Query<DrawerLogsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    auth.require_capability(CapabilityResource::Deployment, Capability::Logs)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| async move {
        let _ws_guard = _ws_guard;
        stream_drawer_logs(socket, state, query.path, reauth).await
    }))
}

/// `path` joined under `data_dir`, or `None` when it is absolute or
/// climbs out of it lexically (a `..`, root or prefix component).
///
/// Symlinks are not judged here: [`path_resolves_inside`] re-checks the
/// canonical path on every read, so a symlink swapped in after connect
/// cannot escape either.
fn resolve_under_data_dir(data_dir: &std::path::Path, path: &str) -> Option<std::path::PathBuf> {
    let relative = std::path::Path::new(path);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return None;
    }
    Some(data_dir.join(relative))
}

/// Whether `candidate` canonicalizes to `base` or something under it.
///
/// A candidate that does not exist yet does not resolve inside.
fn path_resolves_inside(base: &std::path::Path, candidate: &std::path::Path) -> bool {
    candidate.canonicalize().is_ok_and(|resolved| resolved.starts_with(base))
}

/// Stream a log file to the connected client, tailing for new content.
async fn stream_drawer_logs(
    mut socket: WebSocket,
    state: AppState,
    path: String,
    reauth: Option<WsCredential>,
) {
    // Build the full path, rejecting path traversal attempts. The base is
    // the configured data dir (never a hardcoded /etc root). An absolute
    // path or one with a `..` component never reaches the filesystem.
    let data_dir = std::path::Path::new(&state.config.data_dir);
    let Some(full_path) = resolve_under_data_dir(data_dir, &path) else {
        let _ = socket.send(Message::Text("{\"error\": \"path traversal detected\"}".into())).await;
        return;
    };
    // Re-validated on every tick below: a path that did not exist at
    // connect time, or a symlink swapped in afterwards, is read only
    // while it resolves inside the data dir (P18.S01). The branch this
    // replaced checked once at connect and then read the lexical path
    // unchecked, so a symlink created later escaped the data dir.
    let data_resolved = data_dir.canonicalize().ok();

    let mut interval = tokio::time::interval(Duration::from_secs(1));
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));
    let mut offset: u64 = 0;

    loop {
        tokio::select! {
            _ = interval.tick() => {
                let inside = data_resolved
                    .as_ref()
                    .is_some_and(|base| path_resolves_inside(base, &full_path));
                match inside.then(|| tokio::fs::read_to_string(&full_path)).transpose().await {
                    Ok(Some(Ok(content))) => {
                        let bytes = content.len() as u64;
                        if bytes > offset {
                            let new_content = &content[offset as usize..];
                            if !new_content.is_empty() {
                                if socket
                                    .send(Message::Text(new_content.to_owned().into()))
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            offset = bytes;
                        }
                    }
                    // Outside the data dir, unresolvable, or not created yet:
                    // keep polling, read nothing.
                    Ok(None) | Ok(Some(Err(_))) | Err(_) => {}
                }
            }
            _ = ping_interval.tick() => {
                if socket.send(Message::Ping(vec![].into())).await.is_err() {
                    break;
                }
            }
            _ = reauth_interval.tick() => {
                if let Some(cred) = &reauth
                    && !ws_credential_still_valid(&state, cred).await
                {
                    close_auth_expired(&mut socket).await;
                    break;
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(data))) => {
                        let _ = socket.send(Message::Pong(data)).await;
                    }
                    _ => {}
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Active WebSocket connections registry for deployment events.
// ---------------------------------------------------------------------------

/// Active WebSocket connections registry for deployment events.
///
/// Used by the job system to broadcast deployment status updates to all
/// connected admin clients.
#[derive(Debug, Default)]
pub struct DeploymentEventBus {
    subscribers: Arc<RwLock<Vec<mpsc::Sender<String>>>>,
}

impl DeploymentEventBus {
    /// Create a new event bus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Subscribe to deployment events, returns a receiver.
    pub async fn subscribe(&self) -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::channel(256);
        self.subscribers.write().await.push(tx);
        rx
    }

    /// Broadcast a deployment event to all subscribers.
    pub async fn broadcast(&self, event: String) {
        let subscribers = self.subscribers.read().await;
        for sender in subscribers.iter() {
            // Drop disconnected subscribers silently
            let _ = sender.send(event.clone()).await;
        }
    }
}

#[cfg(test)]
mod resize_tests {
    use super::*;

    #[test]
    fn resize_messages_are_not_typed_input() {
        assert_eq!(
            read_terminal_input(r#"{"type":"resize","cols":120,"rows":40}"#),
            TerminalInput::Resize { cols: 120, rows: 40 }
        );
        // A resize with no usable size asks nothing of the shell either.
        assert_eq!(read_terminal_input(r#"{"type":"resize"}"#), TerminalInput::Nothing);
        assert_eq!(read_terminal_input(r#"{"type":"resize","cols":80}"#), TerminalInput::Nothing);
        assert_eq!(
            read_terminal_input(r#"{"type":"resize","cols":0,"rows":24}"#),
            TerminalInput::Nothing
        );
        assert_eq!(
            read_terminal_input(r#"{"type":"resize","cols":"80","rows":24}"#),
            TerminalInput::Nothing
        );
        assert_eq!(
            read_terminal_input(r#"{"type":"resize","cols":70000,"rows":24}"#),
            TerminalInput::Nothing
        );
        // Anything else is typed, exactly as it arrived.
        assert_eq!(read_terminal_input("ls -la\n"), TerminalInput::Typed);
        assert_eq!(read_terminal_input(r#"{"type":"input","data":"x"}"#), TerminalInput::Typed);
        assert_eq!(read_terminal_input("[1,2,3]"), TerminalInput::Typed);
        assert_eq!(read_terminal_input(""), TerminalInput::Typed);
    }
}
