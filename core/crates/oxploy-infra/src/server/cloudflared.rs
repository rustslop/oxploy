//! The Cloudflare Tunnel of a server (DNS-008): `cloudflared` as a container
//! Oxploy manages on the server, run from a tunnel token.
//!
//! The token is the one Cloudflare gives a tunnel, as `cloudflared tunnel
//! create` or its dashboard prints it; the tunnel and the hostnames it
//! carries are configured at Cloudflare. The container runs on the host
//! network, since the services a tunnel carries are reached on `localhost`
//! of the server, and listens on `127.0.0.1` for `cloudflared tunnel ready`,
//! which answers once it is registered at Cloudflare. Modelled on Coolify's
//! `ConfigureCloudflared` and `UpdateCloudflared`.
//!
//! A connector is replaced under a new one: the old one is renamed, the new
//! one is started, and only then is the old one removed, so a tunnel never
//! has no connector while the panel can still reach the server. Where the
//! panel reaches the server through that tunnel, the removal of the old one
//! closes the connection that asked for it, and no answer comes back.

use std::collections::HashMap;
use std::time::Duration;

use bollard::errors::Error as DockerError;
use bollard::models::{ContainerInspectResponse, HealthConfig};
use serde::Serialize;
use tracing::{instrument, warn};
use utoipa::ToSchema;

use crate::docker::{ContainerResourceLimits, ContainerRunConfig};
use crate::error::InfraError;
use crate::server::ServerContext;

/// Name of the `cloudflared` container Oxploy manages on a server.
pub const CONTAINER_NAME: &str = "oxploy-cloudflared";

/// The name the container being replaced carries while the new one starts.
const REPLACED_NAME: &str = "oxploy-cloudflared-replaced";

/// The image the connector runs from.
pub const IMAGE: &str = "cloudflare/cloudflared:latest";

/// Environment variable naming another image for the connector, as a
/// stand-in on a test bed is: set and not blank, it replaces [`IMAGE`].
const IMAGE_ENV: &str = "OXPLOY_CLOUDFLARED_IMAGE";

/// The ports on `127.0.0.1` of the server the connector may listen on for
/// `cloudflared tunnel ready`: a new connector takes the one the old does not
/// hold, as both run while one replaces the other.
const METRICS_PORTS: [u16; 2] = [60_123, 60_124];

/// How long a connector just started is given to report ready or to exit.
const READY_WAIT: Duration = Duration::from_secs(15);

/// How often a connector just started is looked at.
const READY_POLL: Duration = Duration::from_millis(500);

/// Prefix of an encrypted value at rest.
const ENC_PREFIX: &str = "enc:";

/// The connector container of a server, as its Docker daemon describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Connector {
    /// Name of the container.
    pub name: String,
    /// Image the container was created from.
    pub image: Option<String>,
    /// Whether the container runs.
    pub running: bool,
    /// State Docker reports: `running`, `restarting`, `exited`, ...
    pub status: Option<String>,
    /// What its health check says: `starting`, `healthy` or `unhealthy`;
    /// `None` before the first result.
    pub health: Option<String>,
    /// How often Docker restarted the container.
    pub restart_count: i64,
    /// When the container last started, as Docker writes it.
    pub started_at: Option<String>,
    /// Exit code of the last run that ended.
    pub exit_code: Option<i64>,
}

/// The connector of a server, as it was last read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TunnelState {
    /// The container [`CONTAINER_NAME`]: `None` where there is none.
    pub connector: Option<Connector>,
    /// A container left by a replacement whose old connector could not be
    /// confirmed removed is still there.
    pub replaced_present: bool,
}

/// What starting the connector came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    /// No connector was there: this one was created.
    Created,
    /// A connector was there: the new one runs and that one is gone.
    Replaced,
    /// A connector was there: the new one runs, and that one was asked to go,
    /// but no answer came back, since the connection to the server goes
    /// through it.
    ReplacedUnconfirmed,
}

/// What stopping the connector came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// The container is gone.
    Removed,
    /// There was no container.
    None,
    /// The removal was asked, but no answer came back, since the connection
    /// to the server goes through the connector.
    Unconfirmed,
}

/// The image the connector runs from: the one `OXPLOY_CLOUDFLARED_IMAGE`
/// names, else [`IMAGE`].
#[must_use]
pub fn image() -> String {
    std::env::var(IMAGE_ENV)
        .ok()
        .map(|image| image.trim().to_owned())
        .filter(|image| !image.is_empty())
        .unwrap_or_else(|| IMAGE.to_owned())
}

/// The tunnel token as the row keeps it: `enc:` and its ciphertext under
/// `OXPLOY_DATA_KEY`, or as it is where it is not encrypted.
///
/// # Errors
///
/// [`InfraError`] when no key is configured or the token cannot be read with it.
pub fn stored_token(stored: &str) -> Result<String, InfraError> {
    let Some(ciphertext) = stored.strip_prefix(ENC_PREFIX) else {
        return Ok(stored.to_owned());
    };
    let hex = std::env::var("OXPLOY_DATA_KEY").unwrap_or_default();
    if hex.is_empty() {
        return Err(InfraError::OperationFailed(
            "OXPLOY_DATA_KEY is not set; the token of the Cloudflare Tunnel cannot be read"
                .to_owned(),
        ));
    }
    let key = oxploy_auth::parse_key(&hex)
        .map_err(|e| InfraError::OperationFailed(format!("invalid OXPLOY_DATA_KEY: {e}")))?;
    oxploy_auth::decrypt(&key, ciphertext).map_err(|e| {
        InfraError::OperationFailed(format!(
            "the token of the Cloudflare Tunnel cannot be read: {e}"
        ))
    })
}

/// Read the connector of the server `ctx` reaches.
///
/// # Errors
///
/// [`InfraError`] when the Docker daemon of the server cannot be asked.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn status(ctx: &ServerContext) -> Result<TunnelState, InfraError> {
    let connector = match ctx.docker().inspect_container(CONTAINER_NAME).await {
        Ok(found) => Some(connector_of(CONTAINER_NAME, &found)),
        Err(e) if is_not_found(&e) => None,
        Err(e) => return Err(e),
    };
    let replaced_present = match ctx.docker().inspect_container(REPLACED_NAME).await {
        Ok(_) => true,
        Err(e) if is_not_found(&e) => false,
        Err(e) => return Err(e),
    };
    Ok(TunnelState { connector, replaced_present })
}

/// Make the connector of the server `ctx` reaches run with `token`.
///
/// The image is pulled first, as well as it can be. Where no connector is
/// there, one is created; where one is, the new one is started beside it and
/// the old one removed after ([`Started`]). A connector that exits at once is
/// an error and goes.
///
/// # Errors
///
/// [`InfraError`] when the container cannot be created or started, or exits
/// at once: with the last of what it logged.
#[instrument(skip(ctx, token), fields(local = ctx.is_local()))]
pub async fn start(ctx: &ServerContext, token: &str) -> Result<Started, InfraError> {
    let image = image();
    if let Err(e) = ctx.docker().pull_image_blocking(&image).await {
        warn!(image = %image, error = %e, "the image of cloudflared could not be pulled; starting the container from what the server holds");
    }
    let _ = ctx.docker().remove_container(REPLACED_NAME, true).await;
    let previous = match ctx.docker().inspect_container(CONTAINER_NAME).await {
        Ok(previous) => Some(previous),
        Err(e) if is_not_found(&e) => None,
        Err(e) => return Err(e),
    };
    let Some(previous) = previous else {
        create(ctx, token, &image, METRICS_PORTS[0]).await?;
        return Ok(Started::Created);
    };

    ctx.docker().rename_container(CONTAINER_NAME, REPLACED_NAME).await?;
    let metrics_port = other_metrics_port(&previous);
    if let Err(e) = create(ctx, token, &image, metrics_port).await {
        let _ = ctx.docker().remove_container(CONTAINER_NAME, true).await;
        let _ = ctx.docker().rename_container(REPLACED_NAME, CONTAINER_NAME).await;
        return Err(e);
    }
    match ctx.docker().remove_container(REPLACED_NAME, true).await {
        Ok(()) => Ok(Started::Replaced),
        Err(e) if is_not_found(&e) => Ok(Started::Replaced),
        Err(e) if !is_answer_of_daemon(&e) => {
            warn!(error = %e, "no answer came back while the old cloudflared connector was removed");
            Ok(Started::ReplacedUnconfirmed)
        }
        Err(e) => Err(e),
    }
}

/// Remove the connector of the server `ctx` reaches ([`Stopped`]).
///
/// # Errors
///
/// [`InfraError`] when the Docker daemon of the server refuses the removal.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn stop(ctx: &ServerContext) -> Result<Stopped, InfraError> {
    match ctx.docker().remove_container(CONTAINER_NAME, true).await {
        Ok(()) => {}
        Err(e) if is_not_found(&e) => {
            let _ = ctx.docker().remove_container(REPLACED_NAME, true).await;
            return Ok(Stopped::None);
        }
        Err(e) if !is_answer_of_daemon(&e) => {
            warn!(error = %e, "no answer came back while the cloudflared connector was removed");
            return Ok(Stopped::Unconfirmed);
        }
        Err(e) => return Err(e),
    }
    let _ = ctx.docker().remove_container(REPLACED_NAME, true).await;
    Ok(Stopped::Removed)
}

fn is_not_found(err: &InfraError) -> bool {
    matches!(
        err,
        InfraError::Docker(DockerError::DockerResponseServerError { status_code: 404, .. })
    )
}

/// Whether the error is the daemon's own answer, as against no answer at all
/// because the connection to the server closed.
fn is_answer_of_daemon(err: &InfraError) -> bool {
    matches!(err, InfraError::Docker(DockerError::DockerResponseServerError { .. }))
}

fn connector_of(name: &str, found: &ContainerInspectResponse) -> Connector {
    let state = found.state.as_ref();
    Connector {
        name: name.to_owned(),
        image: found.config.as_ref().and_then(|config| config.image.clone()),
        running: state.and_then(|state| state.running).unwrap_or(false),
        status: state.and_then(|state| named(&state.status)),
        health: state
            .and_then(|state| state.health.as_ref())
            .and_then(|health| named(&health.status)),
        restart_count: found.restart_count.unwrap_or(0),
        started_at: state.and_then(|state| state.started_at.clone()),
        exit_code: state.and_then(|state| state.exit_code),
    }
}

/// The lower-case name Docker gives a state, as its API writes it.
fn named<T: Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value).ok().and_then(|value| value.as_str().map(str::to_ascii_lowercase))
}

/// The port a new connector takes while `previous` still runs: the one of
/// [`METRICS_PORTS`] that `previous` does not listen on, the first where it
/// cannot be told.
fn other_metrics_port(previous: &ContainerInspectResponse) -> u16 {
    const METRICS_PREFIX: &str = "TUNNEL_METRICS=127.0.0.1:";
    let taken = previous.config.as_ref().and_then(|config| config.env.as_ref()).and_then(|env| {
        env.iter().find_map(|entry| {
            entry.strip_prefix(METRICS_PREFIX).and_then(|port| port.parse::<u16>().ok())
        })
    });
    METRICS_PORTS.iter().copied().find(|port| Some(*port) != taken).unwrap_or(METRICS_PORTS[0])
}

/// Create and start the connector with `token`, and see that it keeps running.
async fn create(
    ctx: &ServerContext,
    token: &str,
    image: &str,
    metrics_port: u16,
) -> Result<(), InfraError> {
    let metrics = format!("127.0.0.1:{metrics_port}");
    let mut env = HashMap::new();
    env.insert("TUNNEL_TOKEN".to_owned(), token.to_owned());
    env.insert("TUNNEL_METRICS".to_owned(), metrics.clone());
    let ready =
        ["CMD", "cloudflared", "tunnel", "--metrics", &metrics, "ready"].map(String::from).to_vec();

    ctx.docker()
        .create_and_start_configured(ContainerRunConfig {
            name: CONTAINER_NAME,
            image,
            env,
            labels: HashMap::from([
                ("com.oxploy.managed".to_owned(), "true".to_owned()),
                ("com.oxploy.tunnel".to_owned(), "cloudflared".to_owned()),
            ]),
            binds: Vec::new(),
            port_bindings: Vec::new(),
            network: Some("host"),
            restart_policy: Some("unless-stopped"),
            entrypoint: Vec::new(),
            cmd: vec!["tunnel".to_owned(), "--no-autoupdate".to_owned(), "run".to_owned()],
            resources: ContainerResourceLimits::default(),
            health_check: Some(HealthConfig {
                test: Some(ready),
                interval: Some(5_000_000_000),
                timeout: Some(30_000_000_000),
                retries: Some(5),
                start_period: Some(120_000_000_000),
                ..Default::default()
            }),
        })
        .await?;
    await_ready(ctx).await
}

/// Wait for the connector just started to report ready, or to stop running.
///
/// One that is not running, or that Docker already restarted, is an error and
/// goes: a token Cloudflare refuses ends it at once. One still starting when
/// [`READY_WAIT`] has passed is left to its health check.
async fn await_ready(ctx: &ServerContext) -> Result<(), InfraError> {
    let deadline = tokio::time::Instant::now() + READY_WAIT;
    loop {
        let found = ctx.docker().inspect_container(CONTAINER_NAME).await?;
        let connector = connector_of(CONTAINER_NAME, &found);
        if connector.health.as_deref() == Some("healthy") {
            return Ok(());
        }
        if !connector.running || connector.restart_count > 0 {
            let logs =
                ctx.docker().container_log_tail(CONTAINER_NAME, 20).await.unwrap_or_default();
            let _ = ctx.docker().remove_container(CONTAINER_NAME, true).await;
            let code =
                connector.exit_code.map_or_else(|| "none".to_owned(), |code| code.to_string());
            return Err(InfraError::OperationFailed(format!(
                "the {CONTAINER_NAME} container stopped at once (exit code {code}, status {}): {}",
                connector.status.as_deref().unwrap_or("unknown"),
                logs.trim()
            )));
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(());
        }
        tokio::time::sleep(READY_POLL).await;
    }
}
