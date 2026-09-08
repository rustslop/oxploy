//! WebSocket handlers for real-time terminal, logs, stats, and deployment streaming.
//!
//! Maps to: dokploy/server/src/utils/ws.ts + dokploy/server/src/services/*.ws.ts
//!
//! Endpoints:
//! - `/ws/terminal` — interactive SSH terminal via russh PTY (bidirectional)
//! - `/ws/docker-container-logs` — container log streaming via bollard (server -> client)
//! - `/ws/docker-container-terminal` — interactive container exec via bollard (bidirectional)
//! - `/ws/listen-deployment` — deployment log file streaming (server -> client)
//! - `/ws/listen-docker-stats-monitoring` — container stats via bollard (server -> client)
//! - `/ws/drawer-logs` — arbitrary log file streaming (server -> client)
//!
//! Auth: session cookie or `Sec-WebSocket-Protocol: bearer.{api_key}`.
//! Keep-alive: ping every 45 seconds.

#![allow(
    clippy::match_wildcard_for_single_variants,
    clippy::match_same_arms,
    clippy::cast_sign_loss,
    clippy::collapsible_if,
    clippy::useless_conversion,
    clippy::cast_possible_truncation,
    clippy::single_match_else,
    clippy::module_name_repetitions
)]

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use futures_util::StreamExt;
use serde::Deserialize;
use tokio::sync::{RwLock, mpsc};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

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
            .map(|user| user.is_some())
            .unwrap_or(false),
    }
}

/// Send the auth-expired close frame and signal the loop to break.
async fn close_auth_expired(socket: &mut WebSocket) {
    use axum::extract::ws::CloseFrame;
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code: CLOSE_AUTH_EXPIRED,
            reason: "auth expired or revoked".into(),
        })))
        .await;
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
}

// ---------------------------------------------------------------------------
// Query parameter types
// ---------------------------------------------------------------------------

/// Query parameters for `/ws/terminal`.
#[derive(Debug, Deserialize)]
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
#[derive(Debug, Deserialize)]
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

// ---------------------------------------------------------------------------
// 1. /ws/terminal — SSH terminal (russh PTY)
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for SSH terminal access.
///
/// If `container_id` is provided, uses Docker exec instead of SSH.
/// If `server_id` is "local", connects to the local machine's shell.
#[instrument(skip(ws, state, auth, headers))]
pub async fn terminal_ws(
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Query(query): Query<TerminalQuery>,
) -> Result<impl IntoResponse, ApiError> {
    // Interactive shell on a remote server — mirror the REST server terminal
    // routes (Execute/Server).
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| handle_terminal(socket, state, query, reauth)))
}

/// Handle interactive SSH/Docker terminal session.
// Complexity is inherent: interactive terminal loop: select over PTY/stdin/reauth/ping arms.
#[allow(clippy::cognitive_complexity)]
async fn handle_terminal(
    mut socket: WebSocket,
    state: AppState,
    query: TerminalQuery,
    reauth: Option<WsCredential>,
) {
    let cols = query.cols.unwrap_or(80);
    let rows = query.rows.unwrap_or(24);

    // If container_id is provided, delegate to Docker exec terminal
    if let Some(container_id) = &query.container_id {
        handle_docker_exec_terminal(&mut socket, &state, container_id, cols, rows, reauth).await;
        return;
    }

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

    // Connect via SSH using the server's credentials
    // Server has ip_address, port, username, and an optional ssh_key_id reference
    // Range-checked instead of a truncating cast; invalid stored ports fall back to SSH default.
    let server_port = u16::try_from(server.port).unwrap_or(22);
    let ssh_result = if let Some(ssh_key_id) = &server.ssh_key_id {
        // Look up the SSH key to get the private key content
        match oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, ssh_key_id).await {
            Ok(Some(key)) => {
                // The private_key field stores the key content
                oxploy_infra::ssh::SshClient::connect_with_key_memory(
                    &server.ip_address,
                    server_port,
                    &server.username,
                    &key.private_key,
                    None,
                    &oxploy_infra::ssh::SshClient::default_known_hosts_path(&state.config.data_dir),
                )
                .await
            }
            Ok(None) => {
                let _ = socket.send(Message::Text("SSH key not found".into())).await;
                return;
            }
            Err(e) => {
                let _ = socket
                    .send(Message::Text(format!("DB error loading SSH key: {e}").into()))
                    .await;
                return;
            }
        }
    } else {
        // No SSH key configured — try the command field which may contain connection info
        let _ = socket.send(Message::Text("No SSH key configured for this server".into())).await;
        return;
    };

    let ssh_client = match ssh_result {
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

    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

    loop {
        tokio::select! {
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if pty.write_stdin(text.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(data))) => {
                        if pty.write_stdin(&data).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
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
                            break;
                        }
                    }
                    Some(oxploy_infra::ssh::PtyEvent::Stderr(data)) => {
                        if socket.send(Message::Binary(data.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(oxploy_infra::ssh::PtyEvent::Exit(_)) => break,
                    Some(oxploy_infra::ssh::PtyEvent::Other) => {}
                    None => break,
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
        }
    }
}

/// Handle Docker exec terminal when container_id is provided.
// Complexity is inherent: interactive exec loop: select over stdout/stdin/reauth/ping arms.
#[allow(clippy::cognitive_complexity)]
async fn handle_docker_exec_terminal(
    socket: &mut WebSocket,
    state: &AppState,
    container_id: &str,
    cols: u16,
    rows: u16,
    reauth: Option<WsCredential>,
) {
    use bollard::exec::StartExecResults;
    use tokio::io::AsyncWriteExt;

    let docker = &state.docker;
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
            let _ = socket.send(Message::Text(format!("Failed to create exec: {e}").into())).await;
            return;
        }
    };

    let _ = docker.resize_exec(&exec_id, cols, rows).await;

    let (mut output, mut input) = match docker.start_exec_tty(&exec_id).await {
        Ok(StartExecResults::Attached { output, input }) => (output, input),
        Ok(StartExecResults::Detached) => {
            let _ = socket.send(Message::Text("Exec detached unexpectedly".into())).await;
            return;
        }
        Err(e) => {
            let _ = socket.send(Message::Text(format!("Failed to start exec: {e}").into())).await;
            return;
        }
    };

    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

    loop {
        tokio::select! {
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if input.write_all(text.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(data))) => {
                        if input.write_all(&data).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(data))) => {
                        let _ = socket.send(Message::Pong(data)).await;
                    }
                    _ => {}
                }
            }
            output_msg = output.next() => {
                match output_msg {
                    Some(Ok(
                        bollard::container::LogOutput::StdOut { message }
                        | bollard::container::LogOutput::StdErr { message },
                    )) => {
                        if socket.send(Message::Binary(message)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => break,
                }
            }
            _ = ping_interval.tick() => {
                if socket.send(Message::Ping(vec![].into())).await.is_err() {
                    break;
                }
            }
            _ = reauth_interval.tick() => {
                if let Some(cred) = &reauth
                    && !ws_credential_still_valid(state, cred).await
                {
                    close_auth_expired(socket).await;
                    break;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 2. /ws/docker-container-logs — container log streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for container log streaming.
#[instrument(skip(ws, state, auth, headers))]
pub async fn container_logs_ws(
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(container_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| stream_container_logs(socket, state, container_id, reauth)))
}

/// Stream Docker container logs to the connected client.
async fn stream_container_logs(
    mut socket: WebSocket,
    state: AppState,
    container_id: String,
    reauth: Option<WsCredential>,
) {
    let docker = &state.docker;
    let log_stream = docker.container_logs(&container_id, 500, None);
    let mut stream = std::pin::pin!(log_stream);
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

    loop {
        tokio::select! {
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
                        if !text.is_empty() && socket.send(Message::Text(text.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    Some(Err(_)) | None => break,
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
        }
    }
}

// ---------------------------------------------------------------------------
// 3. /ws/docker-container-terminal — interactive Docker exec (bidirectional)
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for interactive container terminal.
#[instrument(skip(ws, state, auth, headers))]
pub async fn container_terminal_ws(
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(container_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    // Exec shell in a container — mirror the REST docker exec routes
    // (Execute/Docker).
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| handle_container_terminal(socket, state, container_id, reauth)))
}

/// Bidirectional terminal: create a Docker exec, relay WebSocket input as
/// stdin, stream exec stdout/stderr back as WebSocket messages.
// Complexity is inherent: interactive container loop: select over attach/stdin/reauth/ping arms.
#[allow(clippy::cognitive_complexity)]
async fn handle_container_terminal(
    mut socket: WebSocket,
    state: AppState,
    container_id: String,
    reauth: Option<WsCredential>,
) {
    // Create the exec instance in the container
    let exec_id = match state
        .docker
        .create_exec(
            &container_id,
            &["/bin/sh", "-c", "TERM=xterm-256color; export TERM; exec /bin/sh"],
        )
        .await
    {
        Ok(id) => id,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("{{\"error\": \"exec create failed: {e}\"}}").into()))
                .await;
            return;
        }
    };

    // Start the exec with TTY enabled. Returns Attached { output, input }.
    let exec_result = match state.docker.start_exec_tty(&exec_id).await {
        Ok(result) => result,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("{{\"error\": \"exec start failed: {e}\"}}").into()))
                .await;
            return;
        }
    };

    let bollard::exec::StartExecResults::Attached { output, input } = exec_result else {
        let _ =
            socket.send(Message::Text("{\"error\": \"exec detached unexpectedly\"}".into())).await;
        return;
    };

    let mut exec_output = std::pin::pin!(output);
    let mut stdin_handle = std::pin::pin!(input);
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

    loop {
        tokio::select! {
            chunk = exec_output.next() => {
                match chunk {
                    Some(Ok(log_output)) => {
                        let data = match log_output {
                            bollard::container::LogOutput::StdOut { message }
                            | bollard::container::LogOutput::StdErr { message } => {
                                message.to_vec()
                            }
                            bollard::container::LogOutput::Console { message } => {
                                message.to_vec()
                            }
                            _ => Vec::new(),
                        };
                        if !data.is_empty()
                            && socket
                                .send(Message::Binary(data.into()))
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                    Some(Err(_)) | None => {
                        // Exec process exited or stream ended
                        let _ = socket.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Binary(data))) => {
                        // Forward binary input to exec stdin
                        use tokio::io::AsyncWriteExt;
                        if stdin_handle.write_all(&data).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Text(text))) => {
                        // Text input — convert to bytes and forward
                        use tokio::io::AsyncWriteExt;
                        if stdin_handle.write_all(text.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(data))) => {
                        let _ = socket.send(Message::Pong(data)).await;
                    }
                    _ => {}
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
        }
    }
}

// ---------------------------------------------------------------------------
// 4. /ws/listen-deployment — deployment log file streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for deployment log streaming.
#[instrument(skip(ws, state, auth, headers))]
pub async fn deployment_logs_ws(
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(deployment_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| stream_deployment_logs(socket, state, deployment_id, reauth)))
}

/// Stream deployment log lines to the connected client.
///
/// Combines file-tailed logs with real-time events from the
/// [`DeploymentEventBus`]. File polling acts as a reliable fallback;
/// the event bus provides instant status transitions (building, running,
/// done, error).
// Complexity is inherent: live log tail: select over follow stream/reauth/ping arms.
#[allow(clippy::cognitive_complexity)]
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
pub async fn container_stats_ws(
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(container_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| stream_container_stats(socket, state, container_id, reauth)))
}

/// Stream Docker container stats (CPU, memory, network, block I/O).
async fn stream_container_stats(
    mut socket: WebSocket,
    state: AppState,
    container_id: String,
    reauth: Option<WsCredential>,
) {
    let stats_stream = state.docker.stats(&container_id);
    let mut stream = std::pin::pin!(stats_stream);
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));

    loop {
        tokio::select! {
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
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(data))) => {
                        let _ = socket.send(Message::Pong(data)).await;
                    }
                    _ => {}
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
        }
    }
}

// ---------------------------------------------------------------------------
// 6. /ws/drawer-logs — arbitrary log file streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for drawer log file streaming.
///
/// Streams the contents of a log file under the data directory, tracking
/// file offset so only new lines are sent.
#[instrument(skip(ws, state, auth, headers))]
pub async fn drawer_logs_ws(
    auth: AuthUser,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Query(query): Query<DrawerLogsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let reauth = WsCredential::from_headers(&headers);
    Ok(ws.on_upgrade(move |socket| stream_drawer_logs(socket, state, query.path, reauth)))
}

/// Stream a log file to the connected client, tailing for new content.
async fn stream_drawer_logs(
    mut socket: WebSocket,
    state: AppState,
    path: String,
    reauth: Option<WsCredential>,
) {
    // Build the full path, rejecting path traversal attempts. The base is
    // the configured data dir (never a hardcoded /etc root).
    let full_path = std::path::Path::new(&state.config.data_dir).join(&path);

    // Validate the resolved path stays within the data dir
    match full_path.canonicalize() {
        Ok(resolved) => {
            let data_dir = std::path::Path::new(&state.config.data_dir);
            let Ok(data_resolved) = data_dir.canonicalize() else {
                let _ = socket
                    .send(Message::Text("{\"error\": \"data directory not found\"}".into()))
                    .await;
                return;
            };
            if !resolved.starts_with(&data_resolved) {
                let _ = socket
                    .send(Message::Text("{\"error\": \"path traversal detected\"}".into()))
                    .await;
                return;
            }
        }
        Err(_) => {
            // File may not exist yet — allow it, we'll tail for creation
        }
    }

    let mut interval = tokio::time::interval(Duration::from_secs(1));
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut reauth_interval = tokio::time::interval(Duration::from_secs(REAUTH_INTERVAL_SECS));
    let mut offset: u64 = 0;

    loop {
        tokio::select! {
            _ = interval.tick() => {
                match tokio::fs::read_to_string(&full_path).await {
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
