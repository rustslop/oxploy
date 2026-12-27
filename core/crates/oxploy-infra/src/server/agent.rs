//! The metrics agent of a server (OBS-006, OBS-007, OBS-008): `oxploy-agent`
//! as a container Oxploy manages on the server, and the token it pushes with.
//!
//! The agent reads the host and its containers at an interval, keeps what it
//! read on a volume of its own until the panel has taken it, and posts it to
//! the panel with a token of its server. It asks for nothing and listens on
//! no port, so a server behind NAT needs no hole for it (D-04). Modelled on
//! Coolify's `StartSentinel` and `CheckAndStartSentinelJob`.
//!
//! The token is made here and given back once, at the moment it is made; the
//! row of the server keeps its SHA-256 only. Install, upgrade and remove all
//! go through the [`ServerContext`] of the server, so they run on the local
//! daemon in a shell of the panel host and over the SSH session on another.
//!
//! An agent is replaced under a new one, as the connector of a Cloudflare
//! Tunnel is ([`crate::server::cloudflared`]): the old one is renamed, the new
//! one is started, and only then is the old one removed, so a server reports
//! without a gap while the panel can still reach it.

use std::collections::HashMap;
use std::time::Duration;

use bollard::errors::Error as DockerError;
use bollard::models::ContainerInspectResponse;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Serialize;
use tracing::{instrument, warn};
use utoipa::ToSchema;

use crate::db::entities::server;
use crate::docker::{ContainerResourceLimits, ContainerRunConfig};
use crate::error::InfraError;
use crate::server::ServerContext;

/// Name of the agent container Oxploy manages on a server.
pub const CONTAINER_NAME: &str = "oxploy-agent";

/// The name the container being replaced carries while the new one starts.
const REPLACED_NAME: &str = "oxploy-agent-replaced";

/// The volume the agent keeps what it read on until the panel has taken it.
/// It stays across an upgrade and goes with a removal.
pub const VOLUME_NAME: &str = "oxploy-agent";

/// The image the agent runs from.
pub const IMAGE: &str = "ghcr.io/oxploy/agent:latest";

/// Environment variable naming another image for the agent, as a stand-in on
/// a test bed is: set and not blank, it replaces [`IMAGE`].
const IMAGE_ENV: &str = "OXPLOY_AGENT_IMAGE";

/// The socket of the daemon the agent reads containers through, mounted
/// read-only.
const DOCKER_SOCKET: &str = "/var/run/docker.sock";
const HOST_FILES: [&str; 5] =
    ["/proc/meminfo", "/proc/uptime", "/proc/cpuinfo", "/proc/stat", "/sys/fs/cgroup"];

/// Where the volume is mounted in the agent, its buffer directory.
const BUFFER_DIR: &str = "/var/lib/oxploy-agent";

/// Labels marking the container as Oxploy's and as the agent.
const MANAGED_LABEL: &str = "com.oxploy.managed";
const AGENT_LABEL: &str = "com.oxploy.agent";

/// The most the agent may take of the memory of the server. It holds its
/// backlog in memory while the panel is away, within its buffer limit.
const MEMORY_LIMIT_BYTES: i64 = 256 * 1024 * 1024;

/// How long an agent just started is given to be running, or to exit.
const RUNNING_WAIT: Duration = Duration::from_secs(15);

/// How often an agent just started is looked at.
const RUNNING_POLL: Duration = Duration::from_millis(500);

/// The prefix of a token, to tell one from other secrets in a leak.
const TOKEN_PREFIX: &str = "oag";

/// What an agent is started with.
///
/// Its `Debug` never shows the token.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentConfig {
    /// The panel the agent pushes to, the URL of the admin UI: the agent
    /// posts to `{panel_url}/api/v1/agent/metrics`.
    pub panel_url: String,
    /// The server the agent reads, as its row is known to the panel.
    pub server_id: String,
    /// The token of the server, as [`issue_token`] gave it.
    pub token: String,
    /// Seconds between two readings.
    pub interval_secs: u32,
}

impl std::fmt::Debug for AgentConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentConfig")
            .field("panel_url", &self.panel_url)
            .field("server_id", &self.server_id)
            .field("token", &"<redacted>")
            .field("interval_secs", &self.interval_secs)
            .finish()
    }
}

/// What starting an agent came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = AgentInstalled)]
pub enum Installed {
    /// No agent was there: this one was created.
    Created,
    /// An agent was there: the new one runs and that one is gone.
    Replaced,
}

/// What removing an agent came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = AgentRemoved)]
pub enum Removed {
    /// The container and its volume are gone.
    Removed,
    /// There was no agent container; a volume left by one is gone.
    None,
}

/// The agent container of a server, as its Docker daemon describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AgentContainer {
    /// Name of the container.
    pub name: String,
    /// Image the container was created from.
    pub image: Option<String>,
    /// Whether the container runs.
    pub running: bool,
    /// State Docker reports: `running`, `restarting`, `exited`, ...
    pub status: Option<String>,
    /// How often Docker restarted the container.
    pub restart_count: i64,
    /// When the container last started, as Docker writes it.
    pub started_at: Option<String>,
    /// Exit code of the last run that ended.
    pub exit_code: Option<i64>,
}

/// The image the agent runs from: the one `OXPLOY_AGENT_IMAGE` names, else
/// [`IMAGE`].
#[must_use]
pub fn image() -> String {
    std::env::var(IMAGE_ENV)
        .ok()
        .map(|image| image.trim().to_owned())
        .filter(|image| !image.is_empty())
        .unwrap_or_else(|| IMAGE.to_owned())
}

/// Make a token for `server_id`, keep its hash on the row of the server, and
/// give the token back.
///
/// This is the only moment the token exists in the panel: a later request
/// can replace it ([`revoke_token`] then this) but never read it back.
///
/// # Errors
///
/// [`sea_orm::DbErr`] when the row cannot be read or written.
#[instrument(skip(db), fields(server_id))]
pub async fn issue_token(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<String, sea_orm::DbErr> {
    let token = oxploy_auth::generate_api_key(TOKEN_PREFIX)
        .map_err(|e| sea_orm::DbErr::Custom(format!("the agent token could not be made: {e}")))?;
    store_token(db, server_id, Some(oxploy_auth::hash_api_key(&token))).await?;
    Ok(token)
}

/// Forget the token of `server_id`: from now on nothing it signs is taken.
///
/// # Errors
///
/// [`sea_orm::DbErr`] when the row cannot be read or written.
#[instrument(skip(db), fields(server_id))]
pub async fn revoke_token(db: &DatabaseConnection, server_id: &str) -> Result<(), sea_orm::DbErr> {
    store_token(db, server_id, None).await
}

/// The server `server_id` names where `token` is the token of.
///
/// `None` for any other answer: a server that does not exist, a server whose
/// token was revoked, and a token that does not match. The panel answers all
/// three alike, so that a request learns nothing from which it was.
///
/// # Errors
///
/// [`sea_orm::DbErr`] when the row cannot be read.
#[instrument(skip(db, token), fields(server_id))]
pub async fn server_for_token(
    db: &DatabaseConnection,
    server_id: &str,
    token: &str,
) -> Result<Option<server::Model>, sea_orm::DbErr> {
    let Some(row) = server::Entity::find_by_id(server_id).one(db).await? else {
        return Ok(None);
    };
    let Some(hash) = row.agent_token_hash.as_deref() else {
        return Ok(None);
    };
    if oxploy_auth::verify_api_key(token, hash).unwrap_or(false) {
        return Ok(Some(row));
    }
    Ok(None)
}

/// Keep what the agent said in a batch the panel took: when it pushed, and
/// its version. A failure here loses nothing the next batch does not say
/// again, so it is logged and not returned.
#[instrument(skip(db), fields(server_id))]
pub async fn note_push(db: &DatabaseConnection, server_id: &str, version: &str) {
    let now = chrono::Utc::now().timestamp();
    let res = server::Entity::update_many()
        .col_expr(server::Column::AgentLastPushAt, sea_orm::sea_query::Expr::value(now))
        .col_expr(server::Column::AgentVersion, sea_orm::sea_query::Expr::value(version))
        .filter(server::Column::ServerId.eq(server_id))
        .exec(db)
        .await;
    if let Err(e) = res {
        warn!(server_id, error = %e, "the last push of the agent could not be recorded");
    }
}

/// Keep `hash` as the token hash of `server_id`, or none, saying when the
/// new one was issued. Only these two columns are written, so a push the
/// agent makes meanwhile is not overwritten with what the row said before.
async fn store_token(
    db: &DatabaseConnection,
    server_id: &str,
    hash: Option<String>,
) -> Result<(), sea_orm::DbErr> {
    let issued_at = hash.as_ref().map(|_| chrono::Utc::now().timestamp());
    let result = server::Entity::update_many()
        .col_expr(server::Column::AgentTokenHash, sea_orm::sea_query::Expr::value(hash))
        .col_expr(server::Column::AgentTokenIssuedAt, sea_orm::sea_query::Expr::value(issued_at))
        .filter(server::Column::ServerId.eq(server_id))
        .exec(db)
        .await?;
    if result.rows_affected == 0 {
        return Err(sea_orm::DbErr::RecordNotFound(format!("server {server_id} not found")));
    }
    Ok(())
}

/// Read the agent container of the server `ctx` reaches.
///
/// # Errors
///
/// [`InfraError`] when the Docker daemon of the server cannot be asked.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn status(ctx: &ServerContext) -> Result<Option<AgentContainer>, InfraError> {
    match ctx.docker().inspect_container(CONTAINER_NAME).await {
        Ok(found) => Ok(Some(container_of(&found))),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Install the agent on the server `ctx` reaches with `config`.
///
/// The image is pulled first, as well as it can be, and the volume of the
/// buffer is made where there is none. Where no agent is there, one is
/// created; where one is, with an older token or other settings, it is
/// replaced ([`Installed`]) and its volume stays. An agent that exits at once
/// is an error and goes.
///
/// # Errors
///
/// [`InfraError`] when the container cannot be created or started, or exits
/// at once: with the last of what it logged.
#[instrument(skip(ctx, config), fields(local = ctx.is_local()))]
pub async fn install(ctx: &ServerContext, config: &AgentConfig) -> Result<Installed, InfraError> {
    let image = prepared(ctx).await?;
    replace(ctx, config, &image).await
}

/// Pull the image of the agent again and start the agent of the server `ctx`
/// reaches from it, with the settings it had ([`Installed`]).
///
/// The same steps as [`install`], asked for by their own name: the image is
/// pulled whether or not an agent is there, and one that is there is
/// replaced.
///
/// # Errors
///
/// As [`install`].
#[instrument(skip(ctx, config), fields(local = ctx.is_local()))]
pub async fn upgrade(ctx: &ServerContext, config: &AgentConfig) -> Result<Installed, InfraError> {
    install(ctx, config).await
}

/// Pull the image of the agent, as well as it can be, make the volume of its
/// buffer where there is none, and name the image to start from.
///
/// A pull that fails is a warning and not an error: the server may hold the
/// image already, and where it does not, creating the container says so.
async fn prepared(ctx: &ServerContext) -> Result<String, InfraError> {
    let image = image();
    if let Err(e) = ctx.docker().pull_image_blocking(&image).await {
        warn!(image = %image, error = %e, "the image of the agent could not be pulled; starting the container from what the server holds");
    }
    if let Err(e) = ctx.docker().create_volume(VOLUME_NAME).await
        && !crate::docker::is_conflict(&e)
    {
        return Err(e);
    }
    Ok(image)
}

/// Remove the agent of the server `ctx` reaches, with its volume, and with it
/// what it read and the panel has not taken ([`Removed`]).
///
/// The token stays: [`revoke_token`] ends that, from the panel, whatever the
/// server answers.
///
/// # Errors
///
/// [`InfraError`] when the Docker daemon of the server refuses the removal.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn remove(ctx: &ServerContext) -> Result<Removed, InfraError> {
    let there = match ctx.docker().remove_container(CONTAINER_NAME, true).await {
        Ok(()) => true,
        Err(e) if is_not_found(&e) => false,
        Err(e) => return Err(e),
    };
    let _ = ctx.docker().remove_container(REPLACED_NAME, true).await;
    if let Err(e) = ctx.docker().remove_volume(VOLUME_NAME).await
        && !is_not_found(&e)
    {
        return Err(e);
    }
    Ok(if there { Removed::Removed } else { Removed::None })
}

/// The environment the agent container is started with.
fn environment(config: &AgentConfig) -> HashMap<String, String> {
    HashMap::from([
        ("OXPLOY_AGENT_PANEL_URL".to_owned(), config.panel_url.clone()),
        ("OXPLOY_AGENT_SERVER_ID".to_owned(), config.server_id.clone()),
        ("OXPLOY_AGENT_TOKEN".to_owned(), config.token.clone()),
        ("OXPLOY_AGENT_INTERVAL_SECS".to_owned(), config.interval_secs.to_string()),
        // The outbound transport (P21.S01): the agent dials the panel and
        // holds the connection for exec/file/Docker frames. Harmless on a
        // metrics-only server: the panel routes by the server's transport.
        ("OXPLOY_AGENT_TRANSPORT".to_owned(), "agent".to_owned()),
        ("OXPLOY_AGENT_BUFFER_DIR".to_owned(), BUFFER_DIR.to_owned()),
    ])
}

/// Start the agent with `config` beside the one that is there, and remove
/// that one once the new one runs.
async fn replace(
    ctx: &ServerContext,
    config: &AgentConfig,
    image: &str,
) -> Result<Installed, InfraError> {
    let _ = ctx.docker().remove_container(REPLACED_NAME, true).await;
    let previous = match ctx.docker().inspect_container(CONTAINER_NAME).await {
        Ok(previous) => Some(previous),
        Err(e) if is_not_found(&e) => None,
        Err(e) => return Err(e),
    };
    if previous.is_none() {
        create(ctx, config, image).await?;
        return Ok(Installed::Created);
    }

    // Both mount the same volume: the old agent must stop writing to the
    // buffer before the new one reads it. One that stopped already gets no
    // answer from the daemon to a stop, so a failed stop is not an error
    // here: what still runs is removed once the new agent is up.
    let _ = ctx.docker().stop_container(CONTAINER_NAME, Some(5)).await;
    ctx.docker().rename_container(CONTAINER_NAME, REPLACED_NAME).await?;
    if let Err(e) = create(ctx, config, image).await {
        let _ = ctx.docker().remove_container(CONTAINER_NAME, true).await;
        let _ = ctx.docker().rename_container(REPLACED_NAME, CONTAINER_NAME).await;
        let _ = ctx.docker().start_container_by_name(CONTAINER_NAME).await;
        return Err(e);
    }
    let _ = ctx.docker().remove_container(REPLACED_NAME, true).await;
    Ok(Installed::Replaced)
}

/// Create and start the agent with `config`, and see that it keeps running.
async fn create(ctx: &ServerContext, config: &AgentConfig, image: &str) -> Result<(), InfraError> {
    ctx.docker()
        .create_and_start_configured(ContainerRunConfig {
            name: CONTAINER_NAME,
            image,
            env: environment(config),
            labels: HashMap::from([
                (MANAGED_LABEL.to_owned(), "true".to_owned()),
                (AGENT_LABEL.to_owned(), "metrics".to_owned()),
            ]),
            binds: [
                format!("{VOLUME_NAME}:{BUFFER_DIR}"),
                format!("{DOCKER_SOCKET}:{DOCKER_SOCKET}:ro"),
            ]
            .into_iter()
            // why: lxcfs shows an LXC guest its own figures in these files, and a fresh procfs in a container does not.
            .chain(HOST_FILES.map(|path| format!("{path}:/host{path}:ro")))
            .collect(),
            port_bindings: Vec::new(),
            network: None,
            restart_policy: Some("unless-stopped"),
            entrypoint: Vec::new(),
            cmd: Vec::new(),
            resources: ContainerResourceLimits {
                nano_cpus: None,
                memory_bytes: Some(MEMORY_LIMIT_BYTES),
                memory_reservation_bytes: None,
            },
            health_check: None,
        })
        .await?;
    await_running(ctx, &config.token).await
}

/// Wait for the agent just started to be running, or to stop.
///
/// One that is not running, or that Docker already restarted, is an error and
/// goes: an agent that cannot read its configuration ends at once. One still
/// running when [`RUNNING_WAIT`] has passed is taken as running. What it
/// logged goes into the error with the token cut out of it, should an agent
/// ever print its configuration.
async fn await_running(ctx: &ServerContext, token: &str) -> Result<(), InfraError> {
    let deadline = tokio::time::Instant::now() + RUNNING_WAIT;
    loop {
        let found = ctx.docker().inspect_container(CONTAINER_NAME).await?;
        let agent = container_of(&found);
        if agent.running && agent.restart_count == 0 {
            return Ok(());
        }
        if !agent.running || agent.restart_count > 0 {
            let logs =
                ctx.docker().container_log_tail(CONTAINER_NAME, 20).await.unwrap_or_default();
            let _ = ctx.docker().remove_container(CONTAINER_NAME, true).await;
            let code = agent.exit_code.map_or_else(|| "none".to_owned(), |code| code.to_string());
            return Err(InfraError::OperationFailed(format!(
                "the {CONTAINER_NAME} container stopped at once (exit code {code}, status {}): {}",
                agent.status.as_deref().unwrap_or("unknown"),
                logs.replace(token, "<redacted>").trim()
            )));
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(());
        }
        tokio::time::sleep(RUNNING_POLL).await;
    }
}

fn is_not_found(err: &InfraError) -> bool {
    matches!(
        err,
        InfraError::Docker(DockerError::DockerResponseServerError { status_code: 404, .. })
    )
}

fn container_of(found: &ContainerInspectResponse) -> AgentContainer {
    let state = found.state.as_ref();
    AgentContainer {
        name: CONTAINER_NAME.to_owned(),
        image: found.config.as_ref().and_then(|config| config.image.clone()),
        running: state.and_then(|state| state.running).unwrap_or(false),
        status: state.and_then(|state| named(&state.status)),
        restart_count: found.restart_count.unwrap_or(0),
        started_at: state.and_then(|state| state.started_at.clone()),
        exit_code: state.and_then(|state| state.exit_code),
    }
}

/// The lower-case name Docker gives a state, as its API writes it.
fn named<T: Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value).ok().and_then(|value| value.as_str().map(str::to_ascii_lowercase))
}
