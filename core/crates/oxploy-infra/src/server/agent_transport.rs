//! Outbound agent transport (P21.S01, MSH-001/002): a second ServerContext
//! transport beside SSH (D-04).
//!
//! The agent on a server dials the panel over a WebSocket and holds that
//! connection open; the panel sends exec, file and Docker-stream frames down
//! it and the agent answers on the same connection. The server needs no
//! inbound port: every socket is opened outbound by the agent.
//!
//! This module is both halves of the wire, so the panel (oxploy-api, which
//! owns the WebSocket) and the agent binary (oxploy-agent) share one
//! implementation of the protocol defined in oxploy-domain:
//!
//! - the panel side is AgentHub: a registry of live connections plus the
//!   request/response and Docker-session plumbing; AgentExecutor and
//!   AgentFileApi give it the same shapes SSH has.
//! - the agent side is AgentSide: executing a frame locally (shell via
//!   Command::arg, files via tokio::fs, Docker bytes to the daemon socket).
//!
//! A lost connection fails operations loudly and never falls back to local
//! (D-05): a call to a server with no live agent is an error before anything
//! is sent.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use oxploy_domain::mesh::{AgentFrame, MAX_FRAME_BYTES};
use sea_orm::DatabaseConnection;
use tracing::{instrument, warn};

use crate::error::InfraError;
use crate::process::{ProcessExecutor, ProcessOutput};
use crate::server::context::FileApi;

/// Default ceiling for one request/response round trip over the agent. Exec
///
/// frames carry builds and installs, so this is generous; a silent agent
/// still fails instead of hanging a deploy forever.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

fn b64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn b64_decode(text: &str) -> Result<Vec<u8>, InfraError> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|e| InfraError::OperationFailed(format!("bad base64 from the agent: {e}")))
}

fn not_connected(server_id: &str) -> InfraError {
    InfraError::OperationFailed(format!(
        "the agent of server {server_id} is not connected to this panel: the outbound \
         agent connection is down, so the operation is refused instead of running locally"
    ))
}

/// What arrives on a Docker session from the agent.
#[derive(Debug, Clone)]
pub enum DockerEvent {
    /// Bytes from the daemon socket.
    Data(Vec<u8>),
    /// The agent closed its side of the session.
    Closed,
}

/// Panel-side registry of outbound agent connections, by server.
///
/// One hub lives per panel process (see AgentHub::shared); the WebSocket the
/// agent holds registers its sender here, requests go through it, and the
/// answers the API reads off that socket come back through dispatch.
/// Dropping a connection (a revoke, a restarted agent, a dead socket) fails
/// every request still outstanding for that server: a half-finished deploy
/// must know its agent vanished.
#[derive(Debug, Default)]
pub struct AgentHub {
    conns: Mutex<HashMap<String, tokio::sync::mpsc::Sender<AgentFrame>>>,
    connected_at: Mutex<HashMap<String, i64>>,
    pending: Mutex<HashMap<String, (String, tokio::sync::oneshot::Sender<AgentFrame>)>>,
    docker_sessions: Mutex<HashMap<String, (String, tokio::sync::mpsc::Sender<DockerEvent>)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl AgentHub {
    fn global() -> &'static Arc<Self> {
        static GLOBAL: OnceLock<Arc<AgentHub>> = OnceLock::new();
        GLOBAL.get_or_init(|| Arc::new(Self::default()))
    }

    /// The hub of this panel process.
    #[must_use]
    pub fn shared() -> Arc<Self> {
        Arc::clone(Self::global())
    }

    /// Register the connection of an agent. A previous connection of the
    /// same server is replaced: its outstanding requests fail, because the
    /// agent that held them is gone. Returns the connection time.
    pub fn register(&self, server_id: &str, tx: tokio::sync::mpsc::Sender<AgentFrame>) -> i64 {
        let now = chrono::Utc::now().timestamp();
        lock(&self.conns).insert(server_id.to_owned(), tx);
        lock(&self.connected_at).insert(server_id.to_owned(), now);
        self.fail_pending_for(server_id, "the agent reconnected; the previous connection is gone");
        now
    }

    /// Forget a connection and fail everything outstanding for the server.
    /// Called when the socket ends and when the agent token is revoked, so a
    /// revoked agent cannot finish a request it started.
    pub fn unregister(&self, server_id: &str) {
        lock(&self.conns).remove(server_id);
        lock(&self.connected_at).remove(server_id);
        self.fail_pending_for(server_id, "the agent connection closed");
        let mut sessions = lock(&self.docker_sessions);
        let mine: Vec<String> = sessions
            .iter()
            .filter(|(_, (owner, _))| owner == server_id)
            .map(|(session, _)| session.clone())
            .collect();
        for session in mine {
            if let Some((_, tx)) = sessions.remove(&session) {
                let _ = tx.try_send(DockerEvent::Closed);
            }
        }
    }

    fn fail_pending_for(&self, server_id: &str, reason: &str) {
        let mut pending = lock(&self.pending);
        let ids: Vec<String> = pending
            .iter()
            .filter(|(_, (owner, _))| owner == server_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Some((_, tx)) = pending.remove(&id) {
                let _ = tx.send(AgentFrame::Error { id: id.clone(), message: reason.to_owned() });
            }
        }
    }

    /// Whether an agent of this server is connected now.
    #[must_use]
    pub fn is_connected(&self, server_id: &str) -> bool {
        lock(&self.conns).contains_key(server_id)
    }

    /// When the current connection was made, in seconds since the epoch.
    #[must_use]
    pub fn connected_at(&self, server_id: &str) -> Option<i64> {
        lock(&self.connected_at).get(server_id).copied()
    }

    /// Send one fire-and-forget frame to the agent of a server.
    ///
    /// # Errors
    ///
    /// InfraError when no agent is connected, or the connection is dead.
    pub fn send_frame(&self, server_id: &str, frame: AgentFrame) -> Result<(), InfraError> {
        let tx =
            lock(&self.conns).get(server_id).cloned().ok_or_else(|| not_connected(server_id))?;
        tx.try_send(frame).map_err(|e| {
            InfraError::OperationFailed(format!(
                "the agent connection of server {server_id} is full or closed: {e}"
            ))
        })
    }

    /// Send a request frame and await its answer, with a fresh request id.
    /// The closure builds the frame around the id. An Error answer is itself
    /// returned as a frame; callers turn it into their error.
    ///
    /// # Errors
    ///
    /// InfraError when no agent is connected, the connection dies, or the
    /// agent does not answer within the timeout.
    pub async fn call(
        &self,
        server_id: &str,
        timeout: Duration,
        make: impl FnOnce(String) -> AgentFrame,
    ) -> Result<AgentFrame, InfraError> {
        let id = ulid::Ulid::new().to_string();
        let (tx, rx) = tokio::sync::oneshot::channel();
        lock(&self.pending).insert(id.clone(), (server_id.to_owned(), tx));
        if let Err(e) = self.send_frame(server_id, make(id.clone())) {
            lock(&self.pending).remove(&id);
            return Err(e);
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(_)) => {
                lock(&self.pending).remove(&id);
                Err(not_connected(server_id))
            }
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(InfraError::OperationFailed(format!(
                    "the agent of server {server_id} did not answer a request within {}s; \
                     the connection may be stuck",
                    timeout.as_secs()
                )))
            }
        }
    }

    /// Route a frame that arrived from an agent: request answers to their
    /// waiter, Docker bytes to their session. Frames nobody waits for are
    /// dropped with a warning, never guessed at.
    pub fn dispatch(&self, server_id: &str, frame: AgentFrame) {
        match &frame {
            AgentFrame::DockerData { session, data_base64 } => {
                let tx = lock(&self.docker_sessions).get(session).map(|(_, tx)| tx.clone());
                match (tx, b64_decode(data_base64)) {
                    (Some(tx), Ok(bytes)) => {
                        let _ = tx.try_send(DockerEvent::Data(bytes));
                    }
                    (Some(_), Err(e)) => {
                        warn!(server_id, session, error = %e, "undecodable Docker bytes from an agent");
                    }
                    (None, _) => {
                        warn!(
                            server_id,
                            session, "Docker bytes for a session this panel did not open"
                        );
                    }
                }
            }
            AgentFrame::DockerClose { session } => {
                let removed = lock(&self.docker_sessions).remove(session);
                if let Some((_, tx)) = removed {
                    let _ = tx.try_send(DockerEvent::Closed);
                }
            }
            AgentFrame::Ping | AgentFrame::Pong => {}
            _ => {
                let id = frame.id().to_owned();
                let waiter = lock(&self.pending).remove(&id).map(|(_, tx)| tx);
                match waiter {
                    Some(tx) => {
                        let _ = tx.send(frame);
                    }
                    None => {
                        warn!(
                            server_id,
                            id, "an agent answered a request this panel is not waiting for"
                        );
                    }
                }
            }
        }
    }

    /// Open a Docker byte session to the daemon socket of a server: tells
    /// the agent to connect, and returns the session id with the stream of
    /// events from the daemon. Panel bytes go back through send_docker_data.
    ///
    /// # Errors
    ///
    /// InfraError when no agent is connected.
    pub fn open_docker_session(
        &self,
        server_id: &str,
    ) -> Result<(String, tokio::sync::mpsc::Receiver<DockerEvent>), InfraError> {
        let session = ulid::Ulid::new().to_string();
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        lock(&self.docker_sessions).insert(session.clone(), (server_id.to_owned(), tx));
        if let Err(e) =
            self.send_frame(server_id, AgentFrame::DockerOpen { session: session.clone() })
        {
            lock(&self.docker_sessions).remove(&session);
            return Err(e);
        }
        Ok((session, rx))
    }

    /// Send bytes into a Docker session.
    ///
    /// # Errors
    ///
    /// InfraError when the agent is gone or the session is unknown.
    pub fn send_docker_data(&self, session: &str, bytes: &[u8]) -> Result<(), InfraError> {
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(InfraError::OperationFailed(format!(
                "one Docker chunk of {} bytes exceeds the agent frame limit of {MAX_FRAME_BYTES}",
                bytes.len()
            )));
        }
        let owner =
            lock(&self.docker_sessions).get(session).map(|(owner, _)| owner.clone()).ok_or_else(
                || InfraError::OperationFailed(format!("docker session {session} is not open")),
            )?;
        self.send_frame(
            &owner,
            AgentFrame::DockerData { session: session.to_owned(), data_base64: b64_encode(bytes) },
        )
    }

    /// Close a Docker session on both ends.
    pub fn close_docker_session(&self, session: &str) {
        let removed = lock(&self.docker_sessions).remove(session).map(|(owner, _)| owner);
        if let Some(owner) = removed {
            let _ =
                self.send_frame(&owner, AgentFrame::DockerClose { session: session.to_owned() });
        }
    }
}

/// Turn an answer frame into the error the caller sees, where it is an Error.
fn answer_error(frame: &AgentFrame, server_id: &str) -> Option<InfraError> {
    match frame {
        AgentFrame::Error { message, .. } => Some(InfraError::OperationFailed(format!(
            "the agent of server {server_id} refused: {message}"
        ))),
        _ => None,
    }
}

/// The shell executor of an agent-connected server: the ProcessExecutor the
/// SSH executor also implements, over the outbound connection.
#[derive(Debug, Clone)]
pub struct AgentExecutor {
    server_id: String,
}

impl AgentExecutor {
    /// An executor for the agent of server_id.
    #[must_use]
    pub fn new(server_id: impl Into<String>) -> Self {
        Self { server_id: server_id.into() }
    }
}

impl ProcessExecutor for AgentExecutor {
    #[instrument(skip(self), fields(server_id = %self.server_id))]
    async fn exec(&self, command: &str) -> Result<ProcessOutput, InfraError> {
        self.exec_in_dir(command, Path::new(".")).await
    }

    #[instrument(skip(self, command), fields(server_id = %self.server_id))]
    async fn exec_in_dir(
        &self,
        command: &str,
        work_dir: &Path,
    ) -> Result<ProcessOutput, InfraError> {
        let work_dir = if work_dir == Path::new(".") {
            None
        } else {
            Some(work_dir.to_string_lossy().into_owned())
        };
        let answer = AgentHub::shared()
            .call(&self.server_id, DEFAULT_REQUEST_TIMEOUT, |id| AgentFrame::Exec {
                id,
                command: command.to_owned(),
                work_dir: work_dir.clone(),
            })
            .await?;
        if let Some(error) = answer_error(&answer, &self.server_id) {
            return Err(error);
        }
        match answer {
            AgentFrame::ExecResult { exit_code, stdout, stderr, .. } => {
                Ok(ProcessOutput { exit_code, stdout, stderr })
            }
            _ => Err(InfraError::OperationFailed(format!(
                "the agent of server {} answered an exec with an unexpected frame",
                self.server_id
            ))),
        }
    }
}

/// The file API of an agent-connected server.
#[derive(Debug, Clone)]
pub struct AgentFileApi {
    server_id: String,
}

impl AgentFileApi {
    /// A file API for the agent of server_id.
    #[must_use]
    pub fn new(server_id: impl Into<String>) -> Self {
        Self { server_id: server_id.into() }
    }

    async fn call_ok(&self, make: impl Fn(String) -> AgentFrame) -> Result<(), InfraError> {
        let answer =
            AgentHub::shared().call(&self.server_id, DEFAULT_REQUEST_TIMEOUT, make).await?;
        if let Some(error) = answer_error(&answer, &self.server_id) {
            return Err(error);
        }
        match answer {
            AgentFrame::FileOk { .. } | AgentFrame::FileData { .. } => Ok(()),
            _ => Err(InfraError::OperationFailed(format!(
                "the agent of server {} answered a file operation with an unexpected frame",
                self.server_id
            ))),
        }
    }
}

impl FileApi for AgentFileApi {
    #[instrument(skip(self, path), fields(server_id = %self.server_id))]
    async fn read(&self, path: &Path) -> Result<Vec<u8>, InfraError> {
        let path = path.to_string_lossy().into_owned();
        let answer = AgentHub::shared()
            .call(&self.server_id, DEFAULT_REQUEST_TIMEOUT, |id| AgentFrame::FileRead {
                id,
                path: path.clone(),
            })
            .await?;
        if let Some(error) = answer_error(&answer, &self.server_id) {
            return Err(error);
        }
        match answer {
            AgentFrame::FileData { data_base64, .. } => b64_decode(&data_base64),
            _ => Err(InfraError::OperationFailed(format!(
                "the agent of server {} did not answer a file read with file data",
                self.server_id
            ))),
        }
    }

    #[instrument(skip(self, data, path), fields(server_id = %self.server_id))]
    async fn write(&self, path: &Path, data: &[u8]) -> Result<(), InfraError> {
        if data.len() > MAX_FRAME_BYTES {
            return Err(InfraError::OperationFailed(format!(
                "a file of {} bytes exceeds the agent frame limit of {MAX_FRAME_BYTES}; \
                 write it in parts or over SSH",
                data.len()
            )));
        }
        let path = path.to_string_lossy().into_owned();
        let data_base64 = b64_encode(data);
        self.call_ok(|id| AgentFrame::FileWrite {
            id,
            path: path.clone(),
            data_base64: data_base64.clone(),
        })
        .await
    }

    #[instrument(skip(self, from, to), fields(server_id = %self.server_id))]
    async fn rename(&self, from: &Path, to: &Path) -> Result<(), InfraError> {
        let from = from.to_string_lossy().into_owned();
        let to = to.to_string_lossy().into_owned();
        self.call_ok(|id| AgentFrame::FileRename { id, from: from.clone(), to: to.clone() }).await
    }

    #[instrument(skip(self, path), fields(server_id = %self.server_id))]
    async fn remove(&self, path: &Path) -> Result<(), InfraError> {
        let path = path.to_string_lossy().into_owned();
        self.call_ok(|id| AgentFrame::FileRemove { id, path: path.clone() }).await
    }

    #[instrument(skip(self, path), fields(server_id = %self.server_id))]
    async fn exists(&self, path: &Path) -> Result<bool, InfraError> {
        let path = path.to_string_lossy().into_owned();
        let answer = AgentHub::shared()
            .call(&self.server_id, DEFAULT_REQUEST_TIMEOUT, |id| AgentFrame::FileExists {
                id,
                path: path.clone(),
            })
            .await?;
        if let Some(error) = answer_error(&answer, &self.server_id) {
            return Err(error);
        }
        match answer {
            AgentFrame::FileExistsResult { exists, .. } => Ok(exists),
            _ => Err(InfraError::OperationFailed(format!(
                "the agent of server {} answered an exists check unexpectedly",
                self.server_id
            ))),
        }
    }
}

/// Record that the agent of a server connected.
///
/// # Errors
///
/// sea_orm::DbErr when the row cannot be written.
pub async fn note_connected(
    db: &DatabaseConnection,
    server_id: &str,
    at: i64,
) -> Result<(), sea_orm::DbErr> {
    use crate::db::entities::server;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    server::Entity::update_many()
        .col_expr(server::Column::TransportConnectedAt, sea_orm::sea_query::Expr::value(at))
        .filter(server::Column::ServerId.eq(server_id))
        .exec(db)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The agent side: executing frames on the server
// ---------------------------------------------------------------------------

/// The agent end of the transport, as the agent binary runs it: frames in,
/// answers out, Docker sessions pumped to the local daemon socket.
///
/// The Docker socket path is a constructor argument because the agent of a
/// test bed points at a stand-in daemon while a real one uses
/// /var/run/docker.sock.
#[derive(Debug)]
pub struct AgentSide {
    docker_socket: PathBuf,
    writers: Mutex<HashMap<String, tokio::sync::mpsc::Sender<Vec<u8>>>>,
}

impl AgentSide {
    /// An agent side forwarding Docker streams to docker_socket.
    #[must_use]
    pub fn new(docker_socket: impl Into<PathBuf>) -> Self {
        Self { docker_socket: docker_socket.into(), writers: Mutex::new(HashMap::new()) }
    }

    fn error(id: &str, message: String) -> AgentFrame {
        AgentFrame::Error { id: id.to_owned(), message }
    }

    /// Execute one panel frame, answering on out (for Docker sessions the
    /// pumps keep answering after this returns). Returns false only where
    /// the frame is one the agent side does not run (answers), which the
    /// caller may log and drop.
    pub async fn handle(
        &self,
        frame: AgentFrame,
        out: &tokio::sync::mpsc::Sender<AgentFrame>,
    ) -> bool {
        match frame {
            AgentFrame::Exec { id, command, work_dir } => {
                let mut cmd = tokio::process::Command::new("sh");
                cmd.arg("-c").arg(&command);
                if let Some(dir) = work_dir.as_deref().filter(|d| !d.is_empty() && *d != ".") {
                    cmd.current_dir(dir);
                }
                let answer = match cmd.output().await {
                    Ok(output) => AgentFrame::ExecResult {
                        id: id.clone(),
                        exit_code: output.status.code().unwrap_or(-1),
                        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
                    },
                    Err(e) => Self::error(&id, format!("the command could not be run: {e}")),
                };
                let _ = out.send(answer).await;
                true
            }
            AgentFrame::FileRead { id, path } => {
                let answer = match tokio::fs::read(&path).await {
                    Ok(bytes) => {
                        AgentFrame::FileData { id: id.clone(), data_base64: b64_encode(&bytes) }
                    }
                    Err(e) => Self::error(&id, format!("{path} could not be read: {e}")),
                };
                let _ = out.send(answer).await;
                true
            }
            AgentFrame::FileWrite { id, path, data_base64 } => {
                let answer = match b64_decode(&data_base64) {
                    Ok(bytes) => {
                        let target = PathBuf::from(&path);
                        let written = async {
                            if let Some(parent) = target.parent()
                                && !parent.as_os_str().is_empty()
                            {
                                tokio::fs::create_dir_all(parent).await?;
                            }
                            tokio::fs::write(&target, bytes).await
                        }
                        .await;
                        match written {
                            Ok(()) => AgentFrame::FileOk { id: id.clone() },
                            Err(e) => Self::error(&id, format!("{path} could not be written: {e}")),
                        }
                    }
                    Err(e) => Self::error(&id, e.to_string()),
                };
                let _ = out.send(answer).await;
                true
            }
            AgentFrame::FileRename { id, from, to } => {
                let answer = match tokio::fs::rename(&from, &to).await {
                    Ok(()) => AgentFrame::FileOk { id: id.clone() },
                    Err(e) => Self::error(&id, format!("{from} could not be renamed to {to}: {e}")),
                };
                let _ = out.send(answer).await;
                true
            }
            AgentFrame::FileRemove { id, path } => {
                let answer = match tokio::fs::remove_file(&path).await {
                    Ok(()) => AgentFrame::FileOk { id: id.clone() },
                    Err(e) => Self::error(&id, format!("{path} could not be removed: {e}")),
                };
                let _ = out.send(answer).await;
                true
            }
            AgentFrame::FileExists { id, path } => {
                let exists = tokio::fs::try_exists(&path).await.unwrap_or(false);
                let _ = out.send(AgentFrame::FileExistsResult { id, exists }).await;
                true
            }
            AgentFrame::DockerOpen { session } => {
                self.open_docker(&session, out.clone()).await;
                true
            }
            AgentFrame::DockerData { session, data_base64 } => {
                if let Ok(bytes) = b64_decode(&data_base64) {
                    let writer = lock(&self.writers).get(&session).cloned();
                    if let Some(writer) = writer {
                        let _ = writer.try_send(bytes);
                    }
                }
                true
            }
            AgentFrame::DockerClose { session } => {
                lock(&self.writers).remove(&session);
                true
            }
            AgentFrame::Ping => {
                let _ = out.send(AgentFrame::Pong).await;
                true
            }
            AgentFrame::ExecResult { .. }
            | AgentFrame::FileData { .. }
            | AgentFrame::FileOk { .. }
            | AgentFrame::FileExistsResult { .. }
            | AgentFrame::Error { .. }
            | AgentFrame::Pong => false,
        }
    }

    async fn open_docker(&self, session: &str, out: tokio::sync::mpsc::Sender<AgentFrame>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let stream = match tokio::net::UnixStream::connect(&self.docker_socket).await {
            Ok(stream) => stream,
            Err(e) => {
                warn!(session, socket = %self.docker_socket.display(), error = %e, "the Docker socket could not be opened");
                let _ = out.send(AgentFrame::DockerClose { session: session.to_owned() }).await;
                return;
            }
        };
        let (mut read_half, mut write_half) = stream.into_split();
        let (bytes_tx, mut bytes_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(256);
        lock(&self.writers).insert(session.to_owned(), bytes_tx);
        let session_for_read = session.to_owned();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match read_half.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let frame = AgentFrame::DockerData {
                            session: session_for_read.clone(),
                            data_base64: b64_encode(&buf[..n]),
                        };
                        if out.send(frame).await.is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = out.send(AgentFrame::DockerClose { session: session_for_read }).await;
        });
        tokio::spawn(async move {
            while let Some(bytes) = bytes_rx.recv().await {
                if write_half.write_all(&bytes).await.is_err() {
                    break;
                }
            }
            let _ = write_half.shutdown().await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wire a hub to an AgentSide in-process, the way the WebSocket wires
    /// them in production: frames the panel sends run on the agent side,
    /// frames the agent answers dispatch back into the hub.
    fn wire(server_id: &str, side: Arc<AgentSide>) {
        let (panel_to_agent_tx, mut panel_to_agent_rx) =
            tokio::sync::mpsc::channel::<AgentFrame>(256);
        let (agent_to_panel_tx, mut agent_to_panel_rx) =
            tokio::sync::mpsc::channel::<AgentFrame>(256);
        AgentHub::shared().register(server_id, panel_to_agent_tx);
        let hub = AgentHub::shared();
        let hub_server = server_id.to_owned();
        tokio::spawn(async move {
            while let Some(frame) = panel_to_agent_rx.recv().await {
                side.handle(frame, &agent_to_panel_tx).await;
            }
        });
        tokio::spawn(async move {
            while let Some(frame) = agent_to_panel_rx.recv().await {
                hub.dispatch(&hub_server, frame);
            }
        });
    }

    #[tokio::test]
    async fn exec_and_files_run_over_the_agent_and_never_locally() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().to_path_buf();
        let side = Arc::new(AgentSide::new(root.join("no-docker.sock")));
        let server_id = format!("agent-test-{}", ulid::Ulid::new());
        wire(&server_id, side);

        let executor = AgentExecutor::new(server_id.clone());
        let out = executor.exec("printf hello-agent").await.expect("exec over agent");
        assert_eq!(out.stdout, "hello-agent");
        assert_eq!(out.exit_code, 0);

        let files = AgentFileApi::new(server_id.clone());
        let target = root.join("note.txt");
        files.write(&target, b"over the agent").await.expect("write over agent");
        assert!(files.exists(&target).await.expect("exists over agent"));
        assert_eq!(files.read(&target).await.expect("read over agent"), b"over the agent");
        let renamed = root.join("renamed.txt");
        files.rename(&target, &renamed).await.expect("rename over agent");
        assert!(!files.exists(&target).await.expect("old gone"));
        files.remove(&renamed).await.expect("remove over agent");

        let ghost = AgentExecutor::new(format!("agent-ghost-{}", ulid::Ulid::new()));
        let err = ghost.exec("printf should-not-run").await.expect_err("no agent, no exec");
        assert!(err.to_string().contains("not connected"), "loud failure: {err}");

        AgentHub::shared().unregister(&server_id);
    }

    #[tokio::test]
    async fn docker_bytes_forward_to_the_daemon_socket() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("docker.sock");
        let listener = tokio::net::UnixListener::bind(&socket).expect("bind fake docker socket");
        tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 64];
                if let Ok(n) = stream.read(&mut buf).await {
                    let mut echoed = buf[..n].to_vec();
                    echoed.extend_from_slice(b"-echo");
                    let _ = stream.write_all(&echoed).await;
                }
            }
        });
        let side = Arc::new(AgentSide::new(socket));
        let server_id = format!("agent-docker-{}", ulid::Ulid::new());
        wire(&server_id, side);
        let hub = AgentHub::shared();
        let (session, mut events) = hub.open_docker_session(&server_id).expect("open session");
        hub.send_docker_data(&session, b"ping").expect("send bytes");
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("answer in time")
            .expect("event present");
        let echoed = match event {
            DockerEvent::Data(bytes) => bytes,
            DockerEvent::Closed => Vec::new(),
        };
        assert_eq!(echoed, b"ping-echo", "the session closed before the echo");
        hub.close_docker_session(&session);
        hub.unregister(&server_id);
    }
}
