//! `oxploy-agent`: the metrics agent of Oxploy (OBS-006, OBS-007).
//!
//! The agent reads the host it runs on and the containers of its Docker
//! daemon at an interval, keeps every reading on its own disk until the panel
//! has taken it, and pushes the readings to the panel with the token of its
//! server. It opens no port and asks the panel for nothing, so a server
//! behind NAT needs no hole for it. The panel installs it as a container with
//! `POST /servers/{id}/agent/install`, which sets the variables [`config`]
//! reads.
//!
//!     OXPLOY_AGENT_PANEL_URL=https://panel.example.com \
//!     OXPLOY_AGENT_SERVER_ID=01H... OXPLOY_AGENT_TOKEN=oag_... oxploy-agent
//!
//! The binary is built to run anywhere: statically linked against musl, it
//! needs nothing on the host.

#![deny(unsafe_code)]

mod config;
mod guest;
mod push;
mod sampler;
mod spool;
mod transport;

use std::io::Write as _;
use std::process::ExitCode;
use std::time::Duration;

use bollard::Docker;
use oxploy_domain::agent::MAX_TICKS_PER_BATCH;
use tracing::{debug, error, info, warn};
use tracing_subscriber::EnvFilter;

use crate::config::{Config, ConfigError};
use crate::push::{Outcome, Pusher};
use crate::sampler::Sampler;
use crate::spool::Spool;

/// The most batches one flush sends: the rest of a long backlog goes at the
/// next tick, so that reading the host is never starved by sending.
const MAX_BATCHES_PER_FLUSH: usize = 20;

/// Every so many ticks the agent says how it is, whether or not anything
/// went wrong: six minutes at the default interval.
const SUMMARY_EVERY_TICKS: u64 = 36;

/// Why the agent stops.
#[derive(Debug, thiserror::Error)]
enum AgentError {
    #[error("the agent cannot be configured: {0}")]
    Config(#[from] ConfigError),
    #[error("the Docker daemon cannot be reached: {0}")]
    Docker(#[from] bollard::errors::Error),
    #[error("the buffer cannot be used: {0}")]
    Buffer(#[from] std::io::Error),
    #[error("the panel cannot be pushed to: {0}")]
    Push(String),
}

const HELP: &str = "oxploy-agent reads a server and pushes its metrics to the Oxploy panel.

Usage: oxploy-agent [--version | --help]

It takes its settings from the environment: OXPLOY_AGENT_PANEL_URL,
OXPLOY_AGENT_SERVER_ID and OXPLOY_AGENT_TOKEN. The panel sets them when it
installs the agent.";

fn main() -> ExitCode {
    if let Some(argument) = std::env::args_os().nth(1) {
        return answer(&argument.to_string_lossy());
    }
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ =
        tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).try_init();

    let config = match Config::from_env() {
        Ok(config) => config,
        Err(e) => {
            error!(error = %e, "oxploy-agent cannot start");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => {
            error!(error = %e, "oxploy-agent cannot start: no async runtime");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            error!(error = %e, "oxploy-agent stopped");
            ExitCode::FAILURE
        }
    }
}

fn answer(argument: &str) -> ExitCode {
    let (said, code) = match argument {
        "--version" | "-V" => {
            (concat!("oxploy-agent ", env!("CARGO_PKG_VERSION")).to_owned(), ExitCode::SUCCESS)
        }
        "--help" | "-h" => (HELP.to_owned(), ExitCode::SUCCESS),
        other => (format!("unknown argument {other:?}\n\n{HELP}"), ExitCode::from(2)),
    };
    let written = if code == ExitCode::SUCCESS {
        writeln!(std::io::stdout(), "{said}")
    } else {
        writeln!(std::io::stderr(), "{said}")
    };
    if written.is_err() {
        return ExitCode::FAILURE;
    }
    code
}

/// Self-enroll using a single-use onboarding key (MSH-002/MSH-007).
/// Returns the long-lived server token.
async fn self_enroll(config: &Config) -> Result<String, AgentError> {
    let key = config
        .onboarding_key
        .as_deref()
        .ok_or_else(|| AgentError::Push("no onboarding key set for self-enrollment".to_owned()))?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| AgentError::Push(format!("enroll client: {e}")))?;
    let url = format!("{}/api/v1/agent-transport/enroll", config.panel_url);
    let body = serde_json::json!({ "key": key, "server_id": config.server_id });
    let res = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .map_err(|e| AgentError::Push(format!("enroll request failed: {e}")))?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(AgentError::Push(format!("enroll refused ({status}): {text}")));
    }
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| AgentError::Push(format!("enroll answer unreadable: {e}")))?;
    let token = value
        .get("token")
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| AgentError::Push("enroll answer missing token".to_owned()))?
        .to_owned();
    info!(server_id = %config.server_id, "agent self-enrolled with an onboarding key");
    Ok(token)
}

/// Self-enroll as a cluster worker using a single-use enrollment token (MSH-007).
async fn self_enroll_worker(config: &Config) -> Result<(), AgentError> {
    let Some(token) = config.worker_enroll_token.as_deref() else {
        return Ok(());
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| AgentError::Push(format!("worker enroll client: {e}")))?;
    let url = format!("{}/api/v1/cluster/enroll", config.panel_url);
    let body = serde_json::json!({ "token": token, "server_id": config.server_id });
    let res = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .map_err(|e| AgentError::Push(format!("worker enroll request failed: {e}")))?;
    let status = res.status();
    let text = res.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(AgentError::Push(format!("worker enroll refused ({status}): {text}")));
    }
    info!(server_id = %config.server_id, "agent enrolled as a cluster worker");
    Ok(())
}

async fn run(mut config: Config) -> Result<(), AgentError> {
    if config.token.is_empty() {
        let token = self_enroll(&config).await?;
        config.token = token;
        // refresh derived push/connect URLs that embed the token? (they don't embed token)
    }
    if let Err(e) = self_enroll_worker(&config).await {
        warn!(error = %e, "worker self-enrollment failed (may already be enrolled); continuing");
    }

    let docker = Docker::connect_with_defaults()?;
    let mut agent = Agent {
        sampler: Sampler::new(docker),
        spool: Spool::open(&config.buffer_dir, config.buffer_ticks, config.buffer_bytes)?,
        pusher: Pusher::new(&config).map_err(AgentError::Push)?,
        batch: MAX_TICKS_PER_BATCH,
        failures: 0,
    };
    if !config.push_url.starts_with("https://") {
        warn!(
            "the panel URL does not use HTTPS: what the agent pushes, and its token, travel unencrypted"
        );
    }
    info!(
        server_id = %config.server_id,
        version = agent.pusher.version(),
        interval_secs = config.interval.as_secs(),
        buffered = agent.spool.len(),
        buffer_ticks = config.buffer_ticks,
        "oxploy-agent started"
    );
    if config.transport_enabled {
        info!(
            connect_url = %config.connect_url,
            "the outbound agent transport is on: the panel can reach this server through this connection"
        );
        let transport_config = config.clone();
        tokio::spawn(async move {
            transport::run(transport_config).await;
        });
    }
    // What an earlier run, or a panel that was away, left goes first.
    agent.flush().await;

    // How long one reading may take: twice the interval, and never less
    // than it takes Docker to read a few containers.
    let budget = (config.interval * 2).clamp(Duration::from_secs(30), Duration::from_secs(600));
    let mut ticks = 0u64;
    loop {
        ticks += 1;
        tokio::time::sleep(config.interval).await;
        if let Ok(tick) = tokio::time::timeout(budget, agent.sampler.read()).await {
            if let Err(e) = agent.spool.push(&tick) {
                warn!(error = %e, "the tick could not be written to the buffer; it is sent all the same");
            }
        } else {
            warn!("reading the host took longer than {:?}; this tick is skipped", budget);
        }
        agent.flush().await;
        if ticks.is_multiple_of(SUMMARY_EVERY_TICKS) {
            debug!(
                ticks,
                buffered = agent.spool.len(),
                dropped = agent.spool.dropped(),
                "the agent is reading"
            );
        }
    }
}

/// The agent at work: what it reads with, what it keeps, and how it sends.
struct Agent {
    sampler: Sampler,
    spool: Spool,
    pusher: Pusher,
    /// The most ticks one batch carries now: halved while the panel says a
    /// batch is too large.
    batch: usize,
    /// Pushes in a row that the panel took nothing of.
    failures: u64,
}

impl Agent {
    /// Send what is buffered until the buffer is empty, the panel takes
    /// nothing of it, or [`MAX_BATCHES_PER_FLUSH`] batches went.
    ///
    /// A failure is said the first time and then every thirtieth, so that a
    /// panel that is down for a night does not fill the log of the server.
    async fn flush(&mut self) {
        for _ in 0..MAX_BATCHES_PER_FLUSH {
            if self.spool.is_empty() {
                return;
            }
            let ticks = self.spool.front(self.batch);
            let count = ticks.len();
            if count == 0 {
                return;
            }
            match self.pusher.push(ticks).await {
                Outcome::Taken(ingested) => {
                    if self.failures > 0 {
                        info!(failures = self.failures, "the panel takes batches again");
                        self.failures = 0;
                    }
                    self.batch = MAX_TICKS_PER_BATCH;
                    debug!(
                        ticks = count,
                        host = ingested.host,
                        containers = ingested.containers,
                        "the panel took a batch"
                    );
                    if let Err(e) = self.spool.ack(count) {
                        warn!(error = %e, "the buffer could not be written back; it is written again after the next batch");
                    }
                }
                Outcome::TooLarge => {
                    // The panel names no tick as too large: the batch is
                    // halved until it fits, and a single tick that does not
                    // is dropped, since nothing will ever take it.
                    if self.batch > 1 {
                        self.batch = (self.batch / 2).max(1);
                        debug!(
                            batch = self.batch,
                            "the panel takes smaller batches; the next one is halved"
                        );
                    } else if let Err(e) = self.spool.ack(1) {
                        warn!(error = %e, "the buffer could not be written back after dropping a tick");
                    }
                }
                Outcome::Refused(reason) | Outcome::Away(reason) => {
                    self.failures += 1;
                    if self.failures == 1 || self.failures.is_multiple_of(30) {
                        warn!(
                            failures = self.failures,
                            buffered = self.spool.len(),
                            "{reason}; the buffer keeps what was read"
                        );
                    }
                    return;
                }
            }
        }
    }
}
