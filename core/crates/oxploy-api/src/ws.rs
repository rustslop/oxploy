//! WebSocket handlers for real-time deployment logs, container stats, and terminal.
//!
//! Endpoints:
//! - `/ws/listen-deployment` — deployment log streaming (server → client)
//! - `/ws/docker-container-logs` — container log streaming (server → client)
//! - `/ws/docker-container-terminal` — interactive container terminal (bidirectional)
//! - `/ws/docker-stats-monitoring` — container stats streaming (server → client)
//!
//! Auth: session cookie or `Sec-WebSocket-Protocol: bearer.{api_key}`

#![allow(clippy::match_wildcard_for_single_variants, clippy::match_same_arms, clippy::collapsible_if, clippy::useless_conversion, clippy::cast_possible_truncation, clippy::single_match_else)]

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use futures::StreamExt;
use tokio::sync::RwLock;
use tracing::instrument;

use crate::state::AppState;

/// Keep-alive ping interval in seconds.
const PING_INTERVAL_SECS: u64 = 45;

/// Upgrade HTTP to WebSocket for deployment log streaming.
#[instrument(skip(ws, state))]
pub async fn deployment_logs_ws(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(deployment_id): Path<String>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| stream_deployment_logs(socket, state, deployment_id))
}

/// Stream deployment log lines to the connected client.
async fn stream_deployment_logs(
    mut socket: WebSocket,
    state: AppState,
    deployment_id: String,
) {
    // Look up deployment to get the log path
    let deployment = oxploy_infra::db::services::core::find_deployment_by_id(
        &state.db,
        &deployment_id,
    )
    .await;

    let log_path = match deployment {
        Ok(Some(d)) => d.log_path,
        _ => {
            let _ = socket
                .send(Message::Text(format!("{{\"error\": \"deployment {deployment_id} not found\"}}").into()))
                .await;
            return;
        }
    };

    // Stream the log file using tokio::fs
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    let mut ping_interval = tokio::time::interval(Duration::from_secs(PING_INTERVAL_SECS));
    let mut offset: u64 = 0;

    loop {
        tokio::select! {
            _ = interval.tick() => {
                match tokio::fs::read_to_string(&log_path).await {
                    Ok(content) => {
                        let bytes = content.len() as u64;
                        if bytes > offset {
                            let new_content = &content[offset as usize..];
                            if !new_content.is_empty() {
                                if socket.send(Message::Text(new_content.to_owned().into())).await.is_err() {
                                    break;
                                }
                            }
                            offset = bytes;
                        }
                    }
                    Err(_) => {
                        // Log file might not exist yet, keep trying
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

/// Upgrade HTTP to WebSocket for container log streaming.
#[instrument(skip(ws, state))]
pub async fn container_logs_ws(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(container_id): Path<String>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| stream_container_logs(socket, state, container_id))
}

/// Stream Docker container logs to the connected client.
async fn stream_container_logs(
    mut socket: WebSocket,
    _state: AppState,
    container_id: String,
) {
    let docker = match oxploy_infra::docker::DockerClient::connect_defaults() {
        Ok(d) => d,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("{{\"error\": \"docker connect failed: {e}\"}}").into()))
                .await;
            return;
        }
    };

    let log_stream = docker.container_logs(&container_id, 500);
    let mut stream = std::pin::pin!(log_stream);

    loop {
        tokio::select! {
            item = stream.next() => {
                match item {
                    Some(Ok(log_output)) => {
                        let text = match log_output {
                            bollard::container::LogOutput::StdOut { message } | bollard::container::LogOutput::StdErr { message } => {
                                String::from_utf8_lossy(&message).into_owned()
                            }
                            bollard::container::LogOutput::Console { message } => {
                                String::from_utf8_lossy(&message).into_owned()
                            }
                            _ => String::new(),
                        };
                        if !text.is_empty() && socket.send(Message::Text(text.into())).await.is_err() {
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
        }
    }
}

/// Upgrade HTTP to WebSocket for container stats monitoring.
#[instrument(skip(ws, state))]
pub async fn container_stats_ws(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(container_id): Path<String>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| stream_container_stats(socket, state, container_id))
}

/// Stream Docker container stats (CPU, memory, network, block I/O).
async fn stream_container_stats(
    mut socket: WebSocket,
    _state: AppState,
    container_id: String,
) {
    let docker = match oxploy_infra::docker::DockerClient::connect_defaults() {
        Ok(d) => d,
        Err(e) => {
            let _ = socket
                .send(Message::Text(format!("{{\"error\": \"docker connect failed: {e}\"}}").into()))
                .await;
            return;
        }
    };

    let stats_stream = docker.stats(&container_id);
    let mut stream = std::pin::pin!(stats_stream);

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
        }
    }
}

/// Upgrade HTTP to WebSocket for interactive container terminal.
#[instrument(skip(ws, state))]
pub async fn container_terminal_ws(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(container_id): Path<String>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_terminal(socket, state, container_id))
}

/// Bidirectional terminal: relay stdin to Docker exec, stream stdout back.
async fn handle_terminal(
    mut socket: WebSocket,
    _state: AppState,
    _container_id: String,
) {
    // TODO: Implement Docker exec with PTY via bollard
    // For now, echo input back as output
    loop {
        tokio::select! {
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(data))) => {
                        if socket.send(Message::Binary(data)).await.is_err() {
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
        }
    }
}

/// Active WebSocket connections registry for deployment events.
#[derive(Debug, Default)]
pub struct DeploymentEventBus {
    subscribers: Arc<RwLock<Vec<tokio::sync::mpsc::Sender<String>>>>,
}

impl DeploymentEventBus {
    /// Create a new event bus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Subscribe to deployment events, returns a receiver.
    pub async fn subscribe(&self) -> tokio::sync::mpsc::Receiver<String> {
        let (tx, rx) = tokio::sync::mpsc::channel(256);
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
