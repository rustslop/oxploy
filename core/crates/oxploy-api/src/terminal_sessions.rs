//! Named terminal sessions (SRV-028, DCK-017, P11.S12).
//!
//! A session is a shell on a server, or a process in a container, that
//! belongs to the panel and not to the browser that asked for it. It goes on
//! when that browser goes, any number of browsers may be attached to it at
//! once and each gets what the others type, and a browser that comes back
//! reads first what the process wrote while it was away.
//!
//! What a session keeps of the past is bounded ([`SCROLLBACK_BYTES`]): the
//! oldest bytes go first. A session ends when its process ends or when it is
//! deleted, and one that ended stays listed with what it wrote until it is
//! deleted, so that whoever comes back sees how it ended. Sessions live in
//! the memory of the panel: none survives a restart of it.
//!
//! One task runs the process of a session. It alone reads what the process
//! writes and gives it to the session, which keeps it and hands it to every
//! browser attached at the time. It alone resizes the process: a session has
//! one size, the last one a browser attached to it asked for with the
//! `resize` control message, or the one it started with (SRV-029).

use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use futures_util::Stream;
use futures_util::StreamExt;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::error::InfraError;
use oxploy_infra::server::ServerContext;
use oxploy_infra::ssh::{PtyEvent, PtySession};
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWrite;
use tokio::sync::{broadcast, mpsc};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::ws::resolve_container_server;

/// The most a session keeps of what its process wrote.
pub(crate) const SCROLLBACK_BYTES: usize = 1024 * 1024;

/// The most sessions the panel holds at once.
pub(crate) const MAX_SESSIONS: usize = 64;

/// Chunks of output a slow browser may fall behind by before it is brought
/// up to date from what the session keeps.
const LIVE_BUFFER: usize = 256;

/// Chunks of input that may wait for the process of a session at once.
const INPUT_BUFFER: usize = 64;

/// Where a terminal opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, utoipa::ToSchema)]
#[schema(as = TerminalTarget)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// A shell on a server, over SSH.
    Server {
        /// The server.
        server_id: String,
    },
    /// A process of a container.
    Container {
        /// The container, by id or by name.
        container_id: String,
        /// The server of the container where the request named it.
        server_id: Option<String>,
    },
}

impl Target {
    /// The container the terminal opens in.
    pub(crate) fn container_id(&self) -> Option<&str> {
        match self {
            Self::Server { .. } => None,
            Self::Container { container_id, .. } => Some(container_id),
        }
    }

    /// Whether `auth` may open a terminal there: `execute` on the server,
    /// or `execute` on Docker for a container.
    pub(crate) fn require_terminal(&self, auth: &AuthUser) -> Result<(), ApiError> {
        match self {
            Self::Server { .. } => auth.require_permission(Action::Execute, ResourceType::Server),
            Self::Container { .. } => {
                auth.require_permission(Action::Execute, ResourceType::Docker)
            }
        }
    }
}

/// How a terminal reaches what it opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[schema(as = TerminalMode)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// A shell on a server.
    Shell,
    /// A shell started in the container, as `docker exec` does.
    Exec,
    /// The main process of the container, as `docker attach` does (DCK-017).
    Attach,
}

/// Whether the process of a session is still there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[schema(as = TerminalState)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    /// It takes input.
    Running,
    /// It has ended, with its exit code where one was given.
    Exited {
        /// How the process ended.
        exit_code: Option<i32>,
    },
}

/// What a browser attached to a session is told while it is attached.
#[derive(Clone, Debug)]
pub(crate) enum Live {
    /// The process wrote something; `seq` says in which order.
    Output {
        /// The place of the chunk among those the session was given.
        seq: u64,
        /// What was written.
        data: Arc<[u8]>,
    },
    /// The process ended.
    Exited,
}

/// A session as the API answers it.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[schema(as = TerminalView)]
pub struct TerminalView {
    /// The id of the session.
    pub id: String,
    /// Its name, unique on its target.
    pub name: String,
    /// Where it opens.
    pub target: Target,
    /// How it reaches what it opens.
    pub mode: Mode,
    /// Whether its process is still there.
    pub state: State,
    /// The server the process runs on, as it was found; none on the local host.
    pub server_id: Option<String>,
    /// The user who started the session.
    pub created_by: String,
    /// When it was started.
    #[schema(value_type = String)]
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Browsers attached to it now.
    pub attached: usize,
    /// How much of the past it keeps.
    pub scrollback_bytes: usize,
    /// The one size of its terminal: the columns, as the last browser
    /// attached to it asked, or as it started.
    pub cols: u16,
    /// The rows of that size.
    pub rows: u16,
}

/// What the process of a session gave.
enum ProcessEvent {
    /// Bytes it wrote.
    Output(Vec<u8>),
    /// That it ended, with its exit code where one was given.
    Exited(Option<i32>),
}

/// The output of a process of a container, as Docker frames it.
type ContainerOutput = Pin<
    Box<dyn Stream<Item = Result<bollard::container::LogOutput, bollard::errors::Error>> + Send>,
>;

/// The process behind a session, and what keeps it reachable: the SSH
/// session of the server, or the Docker tunnel of the server of the
/// container.
pub(crate) enum Process {
    Shell {
        pty: PtySession,
        ctx: ServerContext,
    },
    Container {
        ctx: ServerContext,
        /// The container the process runs in.
        container_id: String,
        /// The exec, for a shell started in the container.
        exec_id: Option<String>,
        output: ContainerOutput,
        input: Pin<Box<dyn AsyncWrite + Send>>,
    },
}

/// The shell a session starts in a container where the request named none:
/// `bash` where the container has it, else `sh`.
const DEFAULT_CONTAINER_SHELL: &str =
    "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi";

/// The terminal a session tells its process it has.
const TERMINAL_TYPE: &str = "TERM=xterm-256color";

impl Process {
    /// A shell on a server, on the session of its context, which needs to
    /// have an SSH session: the local host has none.
    async fn shell(ctx: ServerContext, cols: u16, rows: u16) -> Result<Self, InfraError> {
        let ssh = ctx.ssh().cloned().ok_or_else(|| {
            InfraError::OperationFailed("the local host has no SSH session".to_owned())
        })?;
        let pty = ssh.open_pty_shell(cols, rows).await?;
        Ok(Self::Shell { pty, ctx })
    }

    /// A shell started in the container, with a terminal of `cols` by
    /// `rows`.
    async fn exec(
        ctx: ServerContext,
        container_id: &str,
        command: &str,
        cols: u16,
        rows: u16,
    ) -> Result<Self, InfraError> {
        let options = bollard::exec::CreateExecOptions {
            attach_stdin: Some(true),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            tty: Some(true),
            env: Some(vec![TERMINAL_TYPE.to_owned()]),
            cmd: Some(vec!["/bin/sh".to_owned(), "-c".to_owned(), command.to_owned()]),
            ..Default::default()
        };
        let exec = ctx
            .docker()
            .bollard()
            .create_exec(container_id, options)
            .await
            .map_err(InfraError::Docker)?;
        let _ = ctx.docker().resize_exec(&exec.id, cols, rows).await;
        let started = ctx.docker().start_exec_tty(&exec.id).await?;
        Self::container(ctx, container_id, Some(exec.id), started)
    }

    /// The main process of the container, as `docker attach` does.
    async fn attach(ctx: ServerContext, container_id: &str) -> Result<Self, InfraError> {
        let attached = ctx.docker().attach_container_tty(container_id).await?;
        Self::container(ctx, container_id, None, attached)
    }

    fn container(
        ctx: ServerContext,
        container_id: &str,
        exec_id: Option<String>,
        started: bollard::exec::StartExecResults,
    ) -> Result<Self, InfraError> {
        let bollard::exec::StartExecResults::Attached { output, input } = started else {
            return Err(InfraError::OperationFailed(
                "the terminal in the container did not attach".to_owned(),
            ));
        };
        Ok(Self::Container { ctx, container_id: container_id.to_owned(), exec_id, output, input })
    }

    /// Give the process something to read.
    async fn write(&mut self, data: &[u8]) -> Result<(), InfraError> {
        use tokio::io::AsyncWriteExt;

        match self {
            Self::Shell { pty, .. } => pty.write_stdin(data).await,
            Self::Container { input, .. } => input.write_all(data).await.map_err(InfraError::Io),
        }
    }

    /// Give the terminal of the process a new size: the PTY on the server,
    /// the TTY of the exec, or the TTY of the container for its main process.
    async fn resize(&mut self, cols: u16, rows: u16) -> Result<(), InfraError> {
        match self {
            Self::Shell { pty, .. } => pty.resize(cols, rows).await,
            Self::Container { ctx, exec_id: Some(exec_id), .. } => {
                ctx.docker().resize_exec(exec_id, cols, rows).await
            }
            Self::Container { ctx, container_id, exec_id: None, .. } => {
                ctx.docker().resize_container_tty(container_id, cols, rows).await
            }
        }
    }

    /// Wait for the process to write something, or to end. Each call awaits
    /// one item of its output at a time, so dropping it loses nothing.
    async fn next(&mut self) -> ProcessEvent {
        match self {
            Self::Shell { pty, .. } => loop {
                match pty.recv().await {
                    Some(PtyEvent::Stdout(data) | PtyEvent::Stderr(data)) => {
                        return ProcessEvent::Output(data);
                    }
                    Some(PtyEvent::Exit(code)) => return ProcessEvent::Exited(Some(code)),
                    Some(PtyEvent::Other) => {}
                    None => return ProcessEvent::Exited(None),
                }
            },
            Self::Container { ctx, exec_id, output, .. } => loop {
                match output.next().await {
                    Some(Ok(
                        bollard::container::LogOutput::StdOut { message }
                        | bollard::container::LogOutput::StdErr { message }
                        | bollard::container::LogOutput::Console { message },
                    )) => {
                        if !message.is_empty() {
                            return ProcessEvent::Output(message.to_vec());
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => {
                        return ProcessEvent::Exited(exec_exit_code(ctx, exec_id.as_deref()).await);
                    }
                }
            },
        }
    }

    /// Let go of what kept the process reachable: its channel to the server
    /// closes, and the session of the server goes back to the pool.
    async fn finish(self) {
        match self {
            Self::Shell { pty, ctx } => {
                drop(pty);
                ctx.close().await;
            }
            Self::Container { ctx, output, input, .. } => {
                drop((output, input));
                ctx.close().await;
            }
        }
    }
}

/// How an exec ended, where the daemon says.
async fn exec_exit_code(ctx: &ServerContext, exec_id: Option<&str>) -> Option<i32> {
    let exec_id = exec_id?;
    let code = ctx.docker().bollard().inspect_exec(exec_id).await.ok()?.exit_code?;
    Some(i32::try_from(code).unwrap_or(-1))
}

/// Open the process of a session on `target`.
pub(crate) async fn open_process(
    db: &DatabaseConnection,
    target: &Target,
    mode: Mode,
    command: Option<&str>,
    cols: u16,
    rows: u16,
) -> Result<(Process, Option<String>), InfraError> {
    let process = match target {
        Target::Server { server_id } => {
            let ctx = ServerContext::resolve(db, Some(server_id)).await?;
            Process::shell(ctx, cols, rows).await?
        }
        Target::Container { container_id, server_id } => {
            let ctx = resolve_container_server(db, container_id, server_id.as_deref()).await?;
            let container_id = container_id.as_str();
            match mode {
                Mode::Attach => Process::attach(ctx, container_id).await?,
                Mode::Exec | Mode::Shell => {
                    let command = command.unwrap_or(DEFAULT_CONTAINER_SHELL);
                    Process::exec(ctx, container_id, command, cols, rows).await?
                }
            }
        }
    };
    let server_id = match &process {
        Process::Shell { ctx, .. } | Process::Container { ctx, .. } => {
            ctx.server_id().map(str::to_owned)
        }
    };
    Ok((process, server_id))
}

/// What a session keeps between the browsers attached to it.
#[derive(Debug)]
struct Kept {
    state: State,
    scrollback: VecDeque<u8>,
    seq: u64,
    /// The one size of its terminal: the last one a browser attached asked
    /// for, or the one it started with.
    cols: u16,
    rows: u16,
}

/// What a session gives the process it runs, in the order it was asked.
#[derive(Debug)]
enum ToProcess {
    /// Something to read.
    Write(Vec<u8>),
    /// A new size for its terminal.
    Resize { cols: u16, rows: u16 },
}

/// Nothing reached the process of a session: it ended or the session was
/// deleted, and the session no longer takes input.
#[derive(Debug)]
pub(crate) struct InputClosed;

/// One terminal session.
pub(crate) struct TerminalSession {
    id: String,
    name: String,
    target: Target,
    mode: Mode,
    server_id: Option<String>,
    created_by: String,
    created_at: chrono::DateTime<chrono::Utc>,
    kept: StdMutex<Kept>,
    live: broadcast::Sender<Live>,
    input: StdMutex<Option<mpsc::Sender<ToProcess>>>,
    attached: AtomicUsize,
}

impl std::fmt::Debug for TerminalSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerminalSession")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("target", &self.target)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

/// What a browser attached to a session reads first, and where to go on from.
pub(crate) struct CatchUp {
    /// What comes next.
    pub live: broadcast::Receiver<Live>,
    /// What the session keeps of what was written so far.
    pub scrollback: Vec<u8>,
    /// The place of the last chunk in `scrollback`.
    pub seq: u64,
    /// Whether the process is still there.
    pub state: State,
}

/// Counts a browser as attached to a session for as long as it lives.
pub(crate) struct Attachment(pub(crate) Arc<TerminalSession>);

impl Drop for Attachment {
    fn drop(&mut self) {
        self.0.attached.fetch_sub(1, Ordering::Relaxed);
    }
}

impl TerminalSession {
    fn key(&self) -> (Target, String) {
        (self.target.clone(), self.name.clone())
    }

    /// The name of the session.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Where the session opens.
    pub(crate) fn target(&self) -> &Target {
        &self.target
    }

    /// The server the process runs on, as it was found.
    pub(crate) fn server_id(&self) -> Option<&str> {
        self.server_id.as_deref()
    }

    /// The session as the API answers it.
    pub(crate) fn view(&self) -> TerminalView {
        let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        TerminalView {
            id: self.id.clone(),
            name: self.name.clone(),
            target: self.target.clone(),
            mode: self.mode,
            state: kept.state,
            server_id: self.server_id.clone(),
            created_by: self.created_by.clone(),
            created_at: self.created_at,
            attached: self.attached.load(Ordering::Relaxed),
            scrollback_bytes: kept.scrollback.len(),
            cols: kept.cols,
            rows: kept.rows,
        }
    }

    /// Say the process was given the size `cols` by `rows`: it is the one
    /// size of the session.
    fn resized(&self, cols: u16, rows: u16) {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        kept.cols = cols;
        kept.rows = rows;
    }

    /// Take what the process wrote, keep it, and give it to the browsers
    /// attached now.
    fn publish(&self, data: &[u8]) {
        let (seq, chunk) = {
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            kept.scrollback.extend(data.iter().copied());
            kept.seq += 1;
            if kept.scrollback.len() > SCROLLBACK_BYTES {
                let cut = kept.scrollback.len() - SCROLLBACK_BYTES;
                kept.scrollback.drain(..cut);
            }
            (kept.seq, Arc::from(data))
        };
        let _ = self.live.send(Live::Output { seq, data: chunk });
    }

    /// Say the process ended, once. Says whether this call was the first.
    fn end(&self, exit_code: Option<i32>) -> bool {
        {
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            if kept.state != State::Running {
                return false;
            }
            kept.state = State::Exited { exit_code };
        }
        let _ = self.live.send(Live::Exited);
        true
    }

    /// Give the process `data` to read. Fails where the session is no longer
    /// taking input.
    pub(crate) async fn write(&self, data: Vec<u8>) -> Result<(), InputClosed> {
        self.give(ToProcess::Write(data)).await
    }

    /// Resize the terminal of the session: the session has one size, and
    /// this becomes it, the last one a browser attached to it asked for.
    /// Fails where the session is no longer taking input.
    pub(crate) async fn resize(&self, cols: u16, rows: u16) -> Result<(), InputClosed> {
        self.give(ToProcess::Resize { cols, rows }).await
    }

    /// Give something to the process of the session, behind what it was
    /// given before. Fails where the session is no longer taking input.
    async fn give(&self, to_process: ToProcess) -> Result<(), InputClosed> {
        let input =
            self.input.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or(InputClosed)?;
        input.send(to_process).await.map_err(|_| InputClosed)
    }

    /// What a browser attached to the session reads first. It is told first
    /// and reads after, so that nothing written in between is lost; what it
    /// is told of that it already has is skipped by `seq`.
    pub(crate) fn catch_up(&self) -> CatchUp {
        let live = self.live.subscribe();
        let (scrollback, seq, state) = {
            let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            (kept.scrollback.iter().copied().collect(), kept.seq, kept.state)
        };
        CatchUp { live, scrollback, seq, state }
    }

    /// Attach a browser to the session.
    pub(crate) fn attach(self: &Arc<Self>) -> (Attachment, CatchUp) {
        self.attached.fetch_add(1, Ordering::Relaxed);
        (Attachment(Arc::clone(self)), self.catch_up())
    }

    /// Stop taking input and say the process ended. The task that runs the
    /// process sees the first, and ends it.
    fn close(&self) {
        self.input.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.end(None);
    }
}

/// Run the process of a session until it ends: what the process writes goes
/// to the session, and what the session is given goes to the process, in the
/// order it was given.
async fn drive(
    session: Arc<TerminalSession>,
    mut input: mpsc::Receiver<ToProcess>,
    mut process: Process,
) {
    let exit_code = loop {
        tokio::select! {
            // Cancellation safety: mpsc::Receiver::recv is cancel-safe.
            given = input.recv() => match given {
                Some(ToProcess::Write(data)) => {
                    if process.write(&data).await.is_err() {
                        break None;
                    }
                }
                Some(ToProcess::Resize { cols, rows }) => {
                    session.resized(cols, rows);
                    // The shell says on its own where it is gone, and a
                    // container without a TTY has nothing to resize.
                    if let Err(e) = process.resize(cols, rows).await {
                        tracing::debug!(error = %e, "the terminal of a session was not resized");
                    }
                }
                // The session was closed: its process ends with it.
                None => break None,
            },
            // Cancellation safety: `Process::next` awaits one item of the output at a time.
            event = process.next() => match event {
                ProcessEvent::Output(data) => session.publish(&data),
                ProcessEvent::Exited(code) => break code,
            },
        }
    };
    session.end(exit_code);
    process.finish().await;
}

/// Why a session was not started.
#[derive(Debug)]
pub(crate) enum StartError {
    /// A session of that name is open on the target.
    NameTaken,
    /// The panel holds as many sessions as it keeps, and none has ended.
    Full,
}

/// The named terminal sessions the panel holds.
#[derive(Debug, Default)]
pub struct TerminalSessions {
    sessions: StdMutex<HashMap<(Target, String), Arc<TerminalSession>>>,
}

impl TerminalSessions {
    /// The sessions, the oldest first.
    pub(crate) fn list(&self) -> Vec<Arc<TerminalSession>> {
        let mut sessions: Vec<Arc<TerminalSession>> =
            self.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().cloned().collect();
        sessions.sort_by_key(|session| session.created_at);
        sessions
    }

    /// The session `id`, where the panel still holds it.
    pub(crate) fn get(&self, id: &str) -> Option<Arc<TerminalSession>> {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .find(|session| session.id == id)
            .cloned()
    }

    /// Start the session `spec` describes around `process`, which is open.
    /// The name is taken by no other session of the target, and a session
    /// that ended gives way where the panel is full.
    pub(crate) fn start(
        &self,
        spec: SessionSpec,
        process: Process,
    ) -> Result<Arc<TerminalSession>, StartError> {
        let (input, typed) = mpsc::channel(INPUT_BUFFER);
        let (live, _) = broadcast::channel(LIVE_BUFFER);
        let session = Arc::new(TerminalSession {
            id: ulid::Ulid::new().to_string(),
            name: spec.name,
            target: spec.target,
            mode: spec.mode,
            server_id: spec.server_id,
            created_by: spec.created_by,
            created_at: chrono::Utc::now(),
            kept: StdMutex::new(Kept {
                state: State::Running,
                scrollback: VecDeque::new(),
                seq: 0,
                cols: spec.cols,
                rows: spec.rows,
            }),
            live,
            input: StdMutex::new(Some(input)),
            attached: AtomicUsize::new(0),
        });
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if sessions.contains_key(&session.key()) {
                return Err(StartError::NameTaken);
            }
            if sessions.len() >= MAX_SESSIONS {
                let oldest_ended = sessions
                    .values()
                    .filter(|session| session.view().state != State::Running)
                    .min_by_key(|session| session.created_at)
                    .map(Arc::clone);
                match oldest_ended {
                    Some(ended) => {
                        sessions.remove(&ended.key());
                        ended.close();
                    }
                    None => return Err(StartError::Full),
                }
            }
            sessions.insert(session.key(), Arc::clone(&session));
        }
        tokio::spawn(drive(Arc::clone(&session), typed, process));
        Ok(session)
    }

    /// Delete the session `id`: its process ends, and the panel forgets the
    /// session and what it kept.
    pub(crate) fn remove(&self, id: &str) -> Option<Arc<TerminalSession>> {
        let session = {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let key =
                sessions.values().find(|session| session.id == id).map(|session| session.key())?;
            sessions.remove(&key)?
        };
        session.close();
        Some(session)
    }
}

/// A session to start.
pub(crate) struct SessionSpec {
    /// Its name.
    pub name: String,
    /// Where it opens.
    pub target: Target,
    /// How it reaches what it opens.
    pub mode: Mode,
    /// The server the process runs on, as it was found.
    pub server_id: Option<String>,
    /// The user starting it.
    pub created_by: String,
    /// The size its terminal starts with, as its process was opened.
    pub cols: u16,
    /// The rows of that size.
    pub rows: u16,
}

impl std::fmt::Debug for SessionSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionSpec")
            .field("name", &self.name)
            .field("target", &self.target)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}
