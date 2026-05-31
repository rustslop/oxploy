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
//! Rate limiting: 10 concurrent WebSocket connections per IP (see
//! [`WsConnectionTracker`](crate::middleware::ws_rate_limit::WsConnectionTracker)).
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

use crate::extractors::AuthUser;
use crate::middleware::ws_rate_limit::WsConnectionGuard;
use crate::state::AppState;
use oxploy_domain::terminal::{TerminalClientMessage, parse_terminal_message};

/// Keep-alive ping interval in seconds.
const PING_INTERVAL_SECS: u64 = 45;

/// Data directory used for deployment and drawer log files.
const DATA_DIR: &str = "/etc/oxploy";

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
///
/// Requires authentication via session cookie or
/// `Sec-WebSocket-Protocol: bearer.{api_key}`. Unauthenticated connections
/// are rejected with HTTP 401 before the WebSocket upgrade occurs.
#[instrument(skip(ws, state, _auth, _guard))]
pub async fn terminal_ws(
    _guard: WsConnectionGuard,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Query(query): Query<TerminalQuery>,
    _auth: AuthUser,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| {
        // Move `_guard` into the upgrade future so the connection slot
        // stays reserved until the WebSocket closes.
        let _guard = _guard;
        handle_terminal(socket, state, query)
    })
}

/// Handle interactive SSH/Docker terminal session.
async fn handle_terminal(mut socket: WebSocket, state: AppState, query: TerminalQuery) {
    let cols = query.cols.unwrap_or(80);
    let rows = query.rows.unwrap_or(24);

    // If container_id is provided, delegate to Docker exec terminal
    if let Some(container_id) = &query.container_id {
        handle_docker_exec_terminal(&mut socket, &state, container_id, cols, rows).await;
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
    let ssh_result = if let Some(ssh_key_id) = &server.ssh_key_id {
        // Look up the SSH key to get the private key content
        match oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, ssh_key_id).await {
            Ok(Some(key)) => {
                // The private_key field stores the key content
                oxploy_infra::ssh::SshClient::connect_with_key_memory(
                    &server.ip_address,
                    server.port as u16,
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

    loop {
        tokio::select! {
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        // Check if this is a control message (e.g. resize)
                        if let Some(TerminalClientMessage::Resize { cols, rows }) = parse_terminal_message(&text) {
                            if cols > 0 && rows > 0 {
                                let _ = pty.resize(cols, rows).await;
                            }
                        } else if pty.write_stdin(text.as_bytes()).await.is_err() {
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
        }
    }
}

/// Handle Docker exec terminal when container_id is provided.
async fn handle_docker_exec_terminal(
    socket: &mut WebSocket,
    state: &AppState,
    container_id: &str,
    cols: u16,
    rows: u16,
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

    loop {
        tokio::select! {
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        // Check if this is a control message (e.g. resize)
                        if let Some(TerminalClientMessage::Resize { cols, rows }) = parse_terminal_message(&text) {
                            if cols > 0 && rows > 0 {
                                let _ = docker.resize_exec(&exec_id, cols, rows).await;
                            }
                        } else if input.write_all(text.as_bytes()).await.is_err() {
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
        }
    }
}

// ---------------------------------------------------------------------------
// 2. /ws/docker-container-logs — container log streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for container log streaming.
///
/// Requires authentication via session cookie or
/// `Sec-WebSocket-Protocol: bearer.{api_key}`. Unauthenticated connections
/// are rejected with HTTP 401 before the WebSocket upgrade occurs.
#[instrument(skip(ws, state, _auth, _guard))]
pub async fn container_logs_ws(
    _guard: WsConnectionGuard,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(container_id): Path<String>,
    _auth: AuthUser,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| {
        let _guard = _guard;
        stream_container_logs(socket, state, container_id)
    })
}

/// Stream Docker container logs to the connected client.
async fn stream_container_logs(mut socket: WebSocket, state: AppState, container_id: String) {
    let docker = &state.docker;
    let log_stream = docker.container_logs(&container_id, 500, None);
    let mut stream = std::pin::pin!(log_stream);
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));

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
        }
    }
}

// ---------------------------------------------------------------------------
// 3. /ws/docker-container-terminal — interactive Docker exec (bidirectional)
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for interactive container terminal.
///
/// Requires authentication via session cookie or
/// `Sec-WebSocket-Protocol: bearer.{api_key}`. Unauthenticated connections
/// are rejected with HTTP 401 before the WebSocket upgrade occurs.
#[instrument(skip(ws, state, _auth, _guard))]
pub async fn container_terminal_ws(
    _guard: WsConnectionGuard,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(container_id): Path<String>,
    _auth: AuthUser,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| {
        let _guard = _guard;
        handle_container_terminal(socket, state, container_id)
    })
}

/// Bidirectional terminal: create a Docker exec, relay WebSocket input as
/// stdin, stream exec stdout/stderr back as WebSocket messages.
///
/// Supports the `resize` control message: when the client sends
/// `{"type":"resize","cols":N,"rows":N}`, the server calls
/// `docker resize_exec` to update the TTY dimensions.
async fn handle_container_terminal(mut socket: WebSocket, state: AppState, container_id: String) {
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
                        // Check if this is a control message (e.g. resize)
                        if let Some(TerminalClientMessage::Resize { cols, rows }) = parse_terminal_message(&text) {
                            if cols > 0 && rows > 0 {
                                let _ = state.docker.resize_exec(&exec_id, cols, rows).await;
                            }
                        } else {
                            // Text input — convert to bytes and forward
                            use tokio::io::AsyncWriteExt;
                            if stdin_handle.write_all(text.as_bytes()).await.is_err() {
                                break;
                            }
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
        }
    }
}

// ---------------------------------------------------------------------------
// 4. /ws/listen-deployment — deployment log file streaming
// ---------------------------------------------------------------------------

/// Upgrade HTTP to WebSocket for deployment log streaming.
///
/// Requires authentication via session cookie or
/// `Sec-WebSocket-Protocol: bearer.{api_key}`. Unauthenticated connections
/// are rejected with HTTP 401 before the WebSocket upgrade occurs.
#[instrument(skip(ws, state, _auth, _guard))]
pub async fn deployment_logs_ws(
    _guard: WsConnectionGuard,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(deployment_id): Path<String>,
    _auth: AuthUser,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| {
        let _guard = _guard;
        stream_deployment_logs(socket, state, deployment_id)
    })
}

/// Stream deployment log lines to the connected client.
///
/// Combines file-tailed logs with real-time events from the
/// [`DeploymentEventBus`]. File polling acts as a reliable fallback;
/// the event bus provides instant status transitions (building, running,
/// done, error).
async fn stream_deployment_logs(mut socket: WebSocket, state: AppState, deployment_id: String) {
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
///
/// Requires authentication via session cookie or
/// `Sec-WebSocket-Protocol: bearer.{api_key}`. Unauthenticated connections
/// are rejected with HTTP 401 before the WebSocket upgrade occurs.
#[instrument(skip(ws, state, _auth, _guard))]
pub async fn container_stats_ws(
    _guard: WsConnectionGuard,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(container_id): Path<String>,
    _auth: AuthUser,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| {
        let _guard = _guard;
        stream_container_stats(socket, state, container_id)
    })
}

/// Stream Docker container stats (CPU, memory, network, block I/O).
async fn stream_container_stats(mut socket: WebSocket, state: AppState, container_id: String) {
    let stats_stream = state.docker.stats(&container_id);
    let mut stream = std::pin::pin!(stats_stream);
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));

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
///
/// Requires authentication via session cookie or
/// `Sec-WebSocket-Protocol: bearer.{api_key}`. Unauthenticated connections
/// are rejected with HTTP 401 before the WebSocket upgrade occurs.
#[instrument(skip(ws, state, _auth, _guard))]
pub async fn drawer_logs_ws(
    _guard: WsConnectionGuard,
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Query(query): Query<DrawerLogsQuery>,
    _auth: AuthUser,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| {
        let _guard = _guard;
        stream_drawer_logs(socket, state, query.path)
    })
}

/// Stream a log file to the connected client, tailing for new content.
async fn stream_drawer_logs(mut socket: WebSocket, _state: AppState, path: String) {
    // Build the full path, rejecting path traversal attempts
    let full_path = std::path::Path::new(DATA_DIR).join(&path);

    // Validate the resolved path stays within DATA_DIR
    match full_path.canonicalize() {
        Ok(resolved) => {
            let data_dir = std::path::Path::new(DATA_DIR);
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
