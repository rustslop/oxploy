//! Named terminal sessions and the run of a command through the API
//! (SRV-028, DCK-017, P11.S12).
//!
//! A session is started, listed, read and deleted here, and a browser is
//! attached to one at `/ws/terminals/{id}` (`crate::ws`). Every route needs
//! the terminal permission of the target: `execute` on the server, or
//! `execute` on Docker for a container. A role without it answers `403`.
//!
//! `POST /terminals/execute` runs one command on a server or in a container
//! through `ServerContext`, and every run is one row of the audit log. What
//! it writes is streamed and bounded, and it is ended where the API stops
//! waiting for it (SRV-030).

use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use oxploy_domain::groups::{Capability, CapabilityResource};
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::docker::{AttachedExec, DockerClient, ExecChunk};
use oxploy_infra::error::InfraError;
use oxploy_infra::server::is_local_server_id;
use oxploy_infra::ssh::{SshChunk, SshStreamExec};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::field_validation_error;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use crate::terminal::{self, Event, Session};
use crate::terminal_sessions::{
    MAX_SESSIONS, Mode, SessionSpec, StartError, Target, TerminalView, open_process,
};
use crate::ws::PeerAddress;

/// The most characters a name of a session has.
const MAX_NAME_CHARS: usize = 64;

/// The most columns or rows a session starts with.
const MAX_SIZE: u16 = 1000;

/// The most of each of stdout and stderr the answer of a run holds.
const ANSWER_BYTES: usize = 64 * 1024;

/// How long the API waits for a command by default.
const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// How long the API waits for a command at most.
const MAX_TIMEOUT_SECS: u64 = 300;

/// Request body for `POST /terminals`: start a named terminal session.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTerminalRequest {
    /// The name of the session, unique on its target: at most 64 letters,
    /// digits, dots, underscores or hyphens.
    pub name: String,
    /// The server a shell opens on, for a shell on a server. The local host
    /// is not one: it has no shell to open.
    pub server_id: Option<String>,
    /// The container the terminal opens in, by id or by name, for a
    /// container terminal. Names the target with `server_id` where given.
    pub container_id: Option<String>,
    /// How a container terminal reaches the container: `exec`, the default,
    /// starts a shell in it; `attach` joins its main process (DCK-017).
    #[serde(default)]
    pub mode: Option<Mode>,
    /// The command `exec` starts in the container. The default is `bash`
    /// where the container has it, else `sh`.
    pub command: Option<String>,
    /// Columns of the terminal, 80 by default.
    pub cols: Option<u16>,
    /// Rows of the terminal, 24 by default.
    pub rows: Option<u16>,
}

/// Query parameters for `GET /terminals`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListTerminalsQuery {
    /// Only the sessions on this server: shells on it, and containers in it.
    pub server_id: Option<String>,
    /// Only the sessions of this container.
    pub container_id: Option<String>,
}

/// Request body for `DELETE /terminals/{id}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DeleteTerminalRequest {
    /// Must be `true`: ending a session ends what runs in it.
    pub confirm: bool,
}

/// Request body for `POST /terminals/execute`: run one command.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ExecuteRequest {
    /// The server the command runs on, in a shell there. The local host is
    /// not one.
    pub server_id: Option<String>,
    /// The container the command runs in, with `docker exec`, on the server
    /// named where `server_id` is given. Leave it out to run on a server.
    pub container_id: Option<String>,
    /// The command, read by `/bin/sh`.
    pub command: String,
    /// How long to wait for it: 30 seconds by default, 300 at most.
    pub timeout_secs: Option<u64>,
}

/// The answer of `POST /terminals/execute`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ExecuteResponse {
    /// How the command ended. Nothing where the API stopped waiting first.
    pub exit_code: Option<i32>,
    /// What it wrote to stdout, the first 64 KiB.
    pub stdout: String,
    /// What it wrote to stderr, the first 64 KiB.
    pub stderr: String,
    /// How long the API waited for it.
    pub duration_ms: u64,
    /// Whether the API stopped waiting before the command ended, in which
    /// case `stdout` and `stderr` hold nothing. The command may still be
    /// running where it does.
    pub timed_out: bool,
    /// Whether more was written than the answer holds.
    pub truncated: bool,
}

/// The target of a request: a container where `container_id` is given, else
/// the server `server_id` names.
fn target_of(container_id: Option<&str>, server_id: Option<&str>) -> Result<Target, ApiError> {
    match (container_id, server_id) {
        (Some(container_id), server_id) => Ok(Target::Container {
            container_id: container_id.to_owned(),
            server_id: server_id.filter(|id| !id.is_empty()).map(str::to_owned),
        }),
        (None, Some(server_id)) if !server_id.is_empty() => {
            Ok(Target::Server { server_id: server_id.to_owned() })
        }
        (None, _) => Err(field_validation_error(
            "server_id",
            "name a server, or a container with container_id".to_owned(),
        )),
    }
}

async fn on_its_server(state: &AppState, target: Target) -> Target {
    match target {
        Target::Container { container_id, server_id } => {
            let server_id =
                crate::container_access::server_of(state, &container_id, server_id.as_deref())
                    .await;
            Target::Container { container_id, server_id }
        }
        server @ Target::Server { .. } => server,
    }
}

fn named_server(target: &Target) -> Option<&str> {
    match target {
        Target::Server { server_id } => Some(server_id),
        Target::Container { server_id, .. } => server_id.as_deref(),
    }
}

/// Refuse the local host as the place to open a shell or run a command from
/// here: it has no SSH session to open a shell on, and no row to hold the
/// controls of a terminal.
fn refuse_local_host(target: &Target) -> Result<(), ApiError> {
    match target {
        Target::Server { server_id } if is_local_server_id(Some(server_id)) => {
            Err(ApiError::NotImplemented(
                "a shell or a command on the local host is not built from here: name a server"
                    .to_owned(),
            ))
        }
        _ => Ok(()),
    }
}

/// The terminal of `auth`, from `address`, about `target` and the session
/// `name`, for the audit log and the controls of the server.
fn terminal_of(
    auth: &AuthUser,
    target: &Target,
    server_id: Option<&str>,
    name: Option<&str>,
    address: Option<std::net::IpAddr>,
) -> Session {
    Session::new(
        auth,
        server_id.map(str::to_owned),
        target.container_id().map(str::to_owned),
        address,
    )
    .named(name.map(str::to_owned))
}

impl From<StartError> for ApiError {
    fn from(err: StartError) -> Self {
        match err {
            StartError::NameTaken => {
                Self::Conflict("a terminal session of that name is open on this target".to_owned())
            }
            StartError::Full => Self::Conflict(format!(
                "{MAX_SESSIONS} terminal sessions are open and none has ended: end one first"
            )),
        }
    }
}

/// `GET /terminals`: the sessions the panel holds, the oldest first.
///
/// A user sees the sessions they may open a terminal on: shells on servers
/// with `execute` on servers, and container terminals with `execute` on
/// Docker. With neither, `403`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/terminals",
    operation_id = "terminals_list_terminals",
    tag = "terminals",
    params(ListTerminalsQuery),
    responses((status = OK, body = Vec<TerminalView>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_terminals(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListTerminalsQuery>,
) -> Result<Json<Vec<TerminalView>>, ApiError> {
    use oxploy_domain::permissions::{Action, ResourceType};
    let may_servers = auth.require_permission(Action::Execute, ResourceType::Server).is_ok()
        && auth.has_capability(CapabilityResource::Server, Capability::Terminal);
    let may_containers = auth.require_permission(Action::Execute, ResourceType::Docker).is_ok()
        && [
            CapabilityResource::Server,
            CapabilityResource::Application,
            CapabilityResource::Compose,
            CapabilityResource::Database,
            CapabilityResource::Redis,
        ]
        .iter()
        .any(|resource| auth.has_capability(*resource, Capability::Terminal));
    if !may_servers && !may_containers {
        return Err(ApiError::Forbidden(
            "terminal access required: execute on a server, or on Docker for a container"
                .to_owned(),
        ));
    }
    let mut in_scope = Vec::new();
    for session in state.terminals.list() {
        let reachable = crate::ws::require_target_capability(
            &state,
            &auth,
            session.target(),
            Capability::Terminal,
        )
        .await;
        match reachable {
            Ok(()) => in_scope.push(session),
            Err(ApiError::NotFound(_) | ApiError::Forbidden(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let views = in_scope
        .into_iter()
        .filter(|session| match session.target() {
            Target::Server { .. } => may_servers,
            Target::Container { .. } => may_containers,
        })
        .filter(|session| {
            query.server_id.as_ref().is_none_or(|id| session.server_id() == Some(id.as_str()))
        })
        .filter(|session| {
            query.container_id.as_ref().is_none_or(|id| session.target().container_id() == Some(id))
        })
        .map(|session| session.view())
        .collect();
    Ok(Json(views))
}

/// `POST /terminals`: start a named terminal session.
///
/// The process opens now: a shell on the server over SSH, a shell started in
/// the container, or the main process of the container for `attach`. The
/// server must let the terminal open, as for any terminal (SRV-020). The
/// session goes on when the browser that asked for it goes; a browser joins
/// it at `/ws/terminals/{id}`.
#[instrument(skip_all, fields(name = %body.name))]
#[utoipa::path(
    post,
    path = "/terminals",
    operation_id = "terminals_create_terminal",
    tag = "terminals",
    request_body = CreateTerminalRequest,
    responses((status = CREATED, body = TerminalView)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_terminal(
    auth: AuthUser,
    State(state): State<AppState>,
    PeerAddress(address): PeerAddress,
    Json(body): Json<CreateTerminalRequest>,
) -> Result<(StatusCode, Json<TerminalView>), ApiError> {
    let target = target_of(body.container_id.as_deref(), body.server_id.as_deref())?;
    target.require_terminal(&auth)?;
    let target = on_its_server(&state, target).await;
    crate::ws::require_target_capability(&state, &auth, &target, Capability::Terminal).await?;
    if body.name.is_empty() || body.name.chars().count() > MAX_NAME_CHARS {
        return Err(field_validation_error(
            "name",
            format!("a name has 1 to {MAX_NAME_CHARS} characters"),
        ));
    }
    if !body.name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
        return Err(field_validation_error(
            "name",
            "a name holds letters, digits, dots, underscores and hyphens alone".to_owned(),
        ));
    }
    for (field, size) in [("cols", body.cols), ("rows", body.rows)] {
        if size.is_some_and(|size| size == 0 || size > MAX_SIZE) {
            return Err(field_validation_error(
                field,
                format!("{field} is between 1 and {MAX_SIZE}"),
            ));
        }
    }
    let is_container = matches!(target, Target::Container { .. });
    let mode = match (body.mode, is_container) {
        (Some(mode), true) => mode,
        (None, true) => Mode::Exec,
        (Some(_), false) => {
            return Err(field_validation_error(
                "mode",
                "mode is for a container terminal: exec or attach".to_owned(),
            ));
        }
        (None, false) => Mode::Shell,
    };
    if let Some(command) = body.command.as_deref() {
        if mode != Mode::Exec {
            return Err(field_validation_error(
                "command",
                "command is for exec: attach joins the process that is there, and a shell on a \
                 server is the shell of the user"
                    .to_owned(),
            ));
        }
        if command.is_empty() {
            return Err(field_validation_error("command", "command is empty".to_owned()));
        }
    }
    refuse_local_host(&target)?;
    if let Target::Server { server_id } = &target {
        find_server_by_id(&state.db, server_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("server {server_id} not found")))?;
    }

    // The server named is read before anything opens. One known only once
    // the container is found is read after, before the session is kept.
    let named = named_server(&target);
    let session = terminal_of(&auth, &target, named, Some(&body.name), address);
    terminal::check_and_audit(&state.db, &session).await?;

    let (cols, rows) = (body.cols.unwrap_or(80), body.rows.unwrap_or(24));
    let (process, server_id) =
        open_process(&state, &target, mode, body.command.as_deref(), cols, rows)
            .await
            .map_err(ApiError::from)?;
    if server_id.as_deref() != named {
        let session = terminal_of(&auth, &target, server_id.as_deref(), Some(&body.name), address);
        if let Err(refused) = terminal::check_and_audit(&state.db, &session).await {
            drop(process);
            return Err(refused);
        }
    }
    let session = state.terminals.start(
        SessionSpec {
            name: body.name,
            target: target.clone(),
            mode,
            server_id,
            created_by: auth.user_id(),
            cols,
            rows,
        },
        process,
    )?;
    Ok((StatusCode::CREATED, Json(session.view())))
}

/// `GET /terminals/{id}`: one session, and whether its process is still
/// there.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/terminals/{id}",
    operation_id = "terminals_get_terminal",
    tag = "terminals",
    params(("id" = String, Path)),
    responses((status = OK, body = TerminalView)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_terminal(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TerminalView>, ApiError> {
    let session = state
        .terminals
        .get(&id)
        .ok_or_else(|| ApiError::NotFound(format!("terminal session {id} is gone")))?;
    session.target().require_terminal(&auth)?;
    crate::ws::require_target_capability(&state, &auth, session.target(), Capability::Terminal)
        .await?;
    Ok(Json(session.view()))
}

/// `DELETE /terminals/{id}`: end a session and forget it.
///
/// What runs in it ends, the browsers attached to it are told, and what it
/// kept of the past is gone. The request needs `confirm: true`.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/terminals/{id}",
    operation_id = "terminals_delete_terminal",
    tag = "terminals",
    params(("id" = String, Path)),
    request_body = DeleteTerminalRequest,
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_terminal(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DeleteTerminalRequest>,
) -> Result<StatusCode, ApiError> {
    let session = state
        .terminals
        .get(&id)
        .ok_or_else(|| ApiError::NotFound(format!("terminal session {id} is gone")))?;
    session.target().require_terminal(&auth)?;
    crate::ws::require_target_capability(&state, &auth, session.target(), Capability::Terminal)
        .await?;
    if !body.confirm {
        return Err(field_validation_error(
            "confirm",
            "must be true: ending a session ends what runs in it".to_owned(),
        ));
    }
    state.terminals.remove(&id);
    Ok(StatusCode::NO_CONTENT)
}

/// Keep at most [`ANSWER_BYTES`] of the start of `text`, on a character
/// boundary, and say whether anything went.
fn head_of(text: &mut String) -> bool {
    if text.len() <= ANSWER_BYTES {
        return false;
    }
    let mut cut = ANSWER_BYTES;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
    true
}

/// The start of what a command wrote to each of its streams, kept as it
/// comes: the first [`ANSWER_BYTES`] of a stream, and of the rest only
/// whether there was any (SRV-030).
#[derive(Default)]
struct Head {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
}

impl Head {
    /// Keep what `written` holds of the start of its stream, and let the
    /// rest go.
    fn keep(&mut self, written: Written) {
        let (head, more) = match written {
            Written::Stdout(bytes) => (&mut self.stdout, bytes),
            Written::Stderr(bytes) => (&mut self.stderr, bytes),
        };
        let room = ANSWER_BYTES.saturating_sub(head.len());
        self.truncated |= more.len() > room;
        head.extend_from_slice(&more[..room.min(more.len())]);
    }

    /// Both streams as text, and whether more was written than they hold.
    fn into_texts(self) -> (String, String, bool) {
        let mut stdout = String::from_utf8_lossy(&self.stdout).into_owned();
        let mut stderr = String::from_utf8_lossy(&self.stderr).into_owned();
        // A character the limit cut may have become a wider one.
        let truncated = self.truncated || head_of(&mut stdout) || head_of(&mut stderr);
        (stdout, stderr, truncated)
    }
}

/// One chunk of what a command wrote, from a server or from a container.
enum Written {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
}

impl From<SshChunk> for Written {
    fn from(chunk: SshChunk) -> Self {
        match chunk {
            SshChunk::Stdout(bytes) => Self::Stdout(bytes),
            SshChunk::Stderr(text) => Self::Stderr(text.into_bytes()),
        }
    }
}

impl From<ExecChunk> for Written {
    fn from(chunk: ExecChunk) -> Self {
        match chunk {
            ExecChunk::Stdout(bytes) => Self::Stdout(bytes),
            ExecChunk::Stderr(text) => Self::Stderr(text.into_bytes()),
        }
    }
}

/// A command as it runs: what streams what it writes, and what ends it where
/// the API stops waiting for it.
enum Run {
    /// A command in a shell on a server, on the channel of the session.
    Server(SshStreamExec),
    /// A command in a container, started by an exec that `tag` marks.
    Container { exec: AttachedExec, container_id: String, tag: String },
}

impl Run {
    /// Read what the command writes until it ends, keeping the start of each
    /// stream in `head`, and return how it ended. Nothing more is held.
    async fn read(&mut self, head: &mut Head) -> Result<i32, InfraError> {
        match self {
            Self::Server(stream) => {
                while let Some(chunk) = stream.next_chunk().await {
                    head.keep(chunk.into());
                }
                Ok(stream.exit_code())
            }
            Self::Container { exec, .. } => {
                while let Some(chunk) = exec.next_chunk().await? {
                    head.keep(chunk.into());
                }
                Ok(i32::try_from(exec.exit_code().await?).unwrap_or(-1))
            }
        }
    }

    /// End the command, which is still running: on a server its process group
    /// is told to end and the channel is closed, and in a container every
    /// process of the exec is told to end.
    async fn stop(&mut self, docker: &DockerClient) {
        match self {
            Self::Server(stream) => stream.stop().await,
            Self::Container { exec, container_id, tag } => {
                docker.stop_tagged_exec(container_id, exec.id(), tag).await;
            }
        }
    }
}

/// `POST /terminals/execute`: run one command on a server or in a container,
/// and answer what it wrote and how it ended.
///
/// The command runs through `ServerContext`: in a shell on the server, or
/// with `docker exec` and no terminal in the container. What it writes is
/// streamed and the first 64 KiB of each stream is kept as it comes, so a
/// command that writes more does not grow the memory of the panel (SRV-030).
/// Where the API stops waiting for it, the command is ended on the server and
/// in the container. The server must let a terminal open (SRV-020). Every run
/// is one `terminal.execute` row of the audit log, with the command, its exit
/// code and how long it took; where that row cannot be written the answer is
/// an error, never a result the audit log does not know of.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/terminals/execute",
    operation_id = "terminals_execute",
    tag = "terminals",
    request_body = ExecuteRequest,
    responses((status = OK, body = ExecuteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn execute(
    auth: AuthUser,
    State(state): State<AppState>,
    PeerAddress(address): PeerAddress,
    Json(body): Json<ExecuteRequest>,
) -> Result<Json<ExecuteResponse>, ApiError> {
    let target = target_of(body.container_id.as_deref(), body.server_id.as_deref())?;
    target.require_terminal(&auth)?;
    let target = on_its_server(&state, target).await;
    crate::ws::require_target_capability(&state, &auth, &target, Capability::Terminal).await?;
    if body.command.trim().is_empty() {
        return Err(field_validation_error("command", "command is empty".to_owned()));
    }
    if body.timeout_secs.is_some_and(|secs| secs == 0 || secs > MAX_TIMEOUT_SECS) {
        return Err(field_validation_error(
            "timeout_secs",
            format!("timeout_secs is between 1 and {MAX_TIMEOUT_SECS}"),
        ));
    }
    refuse_local_host(&target)?;
    let timeout = Duration::from_secs(body.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS));
    let session = terminal_of(&auth, &target, named_server(&target), None, address);
    terminal::check_and_audit(&state.db, &session).await?;

    let started = Instant::now();
    let ctx = match &target {
        Target::Server { server_id } => {
            find_server_by_id(&state.db, server_id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("server {server_id} not found")))?;
            state.resolve_server(Some(server_id)).await.map_err(ApiError::from)?
        }
        Target::Container { container_id, server_id } => {
            crate::ws::resolve_container_server(&state, container_id, server_id.as_deref())
                .await
                .map_err(ApiError::from)?
        }
    };
    // The server of a container named only now is read here, as for a
    // terminal of a container found on a server (SRV-020). The row of the
    // audit log names the server the command ran on.
    let session = terminal_of(&auth, &target, ctx.server_id(), None, address);
    if ctx.server_id() != named_server(&target)
        && let Err(refused) = terminal::check_and_audit(&state.db, &session).await
    {
        ctx.close().await;
        return Err(refused);
    }

    // The mark of the exec in a container, by which it is ended later.
    let tag = {
        use rand::RngCore as _;
        let mut bytes = [0u8; 16];
        rand::rng().fill_bytes(&mut bytes);
        hex::encode(bytes)
    };
    let open = async {
        match &target {
            Target::Server { .. } => {
                let ssh = ctx.ssh().ok_or_else(|| {
                    InfraError::OperationFailed(
                        "a command on a server runs over its SSH session".to_owned(),
                    )
                })?;
                Ok::<_, InfraError>(Run::Server(ssh.start_command_stream(&body.command).await?))
            }
            Target::Container { container_id, .. } => {
                let exec = ctx
                    .docker()
                    .start_exec_tagged(
                        container_id,
                        &["/bin/sh", "-c", body.command.as_str()],
                        &tag,
                    )
                    .await?;
                Ok(Run::Container { exec, container_id: container_id.clone(), tag: tag.clone() })
            }
        }
    };
    let mut head = Head::default();
    let mut run = match tokio::time::timeout(timeout, open).await {
        Ok(Ok(run)) => Some(run),
        Ok(Err(err)) => {
            ctx.close().await;
            return Err(err.into());
        }
        // Nothing is held that could be ended: the command was not heard to
        // start.
        Err(_) => None,
    };
    let mut exit_code = None;
    let mut timed_out = true;
    if let Some(run) = run.as_mut() {
        let remaining = timeout.saturating_sub(started.elapsed());
        match tokio::time::timeout(remaining, run.read(&mut head)).await {
            Ok(Ok(code)) => {
                exit_code = Some(code);
                timed_out = false;
            }
            Ok(Err(err)) => {
                run.stop(ctx.docker()).await;
                ctx.close().await;
                return Err(err.into());
            }
            Err(_) => run.stop(ctx.docker()).await,
        }
    }
    drop(run);
    ctx.close().await;
    let (stdout, stderr, truncated) =
        if timed_out { (String::new(), String::new(), false) } else { head.into_texts() };
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let written = terminal::audit(
        &state.db,
        &session,
        Event::Executed {
            command: &body.command,
            exit_code,
            seconds: started.elapsed().as_secs(),
            timed_out,
        },
    )
    .await;
    if let Err(e) = written {
        tracing::error!(error = %e, "the audit log did not take the row of a command run through the API");
        return Err(ApiError::Internal(
            "the command ran but the audit log did not record it; its result is withheld"
                .to_owned(),
        ));
    }
    Ok(Json(ExecuteResponse { exit_code, stdout, stderr, duration_ms, timed_out, truncated }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_keeps_only_the_first_64_kib_of_each_stream() {
        // Small output passes through whole, untruncated.
        let mut head = Head::default();
        head.keep(Written::Stdout(b"hello\n".to_vec()));
        head.keep(Written::Stderr(b"oops\n".to_vec()));
        let (stdout, stderr, truncated) = head.into_texts();
        assert_eq!(stdout, "hello\n");
        assert_eq!(stderr, "oops\n");
        assert!(!truncated);

        // A stream written in many chunks keeps the first 64 KiB only:
        // what arrives after the room is gone is let go, not held.
        let mut head = Head::default();
        for _ in 0..70 {
            head.keep(Written::Stdout(vec![b'a'; 1024]));
        }
        assert_eq!(head.stdout.len(), ANSWER_BYTES);
        assert!(head.truncated);
        let (stdout, stderr, truncated) = head.into_texts();
        assert_eq!(stdout, "a".repeat(ANSWER_BYTES));
        assert_eq!(stderr, "");
        assert!(truncated);

        // The streams are bounded independently.
        let mut head = Head::default();
        head.keep(Written::Stdout(b"short".to_vec()));
        head.keep(Written::Stderr(vec![b'e'; ANSWER_BYTES + 10]));
        let (stdout, stderr, truncated) = head.into_texts();
        assert_eq!(stdout, "short");
        assert_eq!(stderr.len(), ANSWER_BYTES);
        assert!(truncated);
    }

    #[test]
    fn head_cuts_on_a_character_boundary() {
        // Two-byte characters: 40000 of them are 80000 bytes.
        let mut head = Head::default();
        head.keep(Written::Stdout("é".repeat(40_000).into_bytes()));
        let (stdout, _, truncated) = head.into_texts();
        assert!(truncated);
        assert_eq!(stdout.chars().count(), ANSWER_BYTES / 2);
        assert!(stdout.chars().all(|c| c == 'é'));
    }
}
