//! What the agent is told by the environment the panel starts it with.
//!
//! Every variable is named `OXPLOY_AGENT_*`. The panel sets the first three
//! when it installs the agent; the rest have defaults that suit a server.

use std::path::PathBuf;
use std::time::Duration;

use oxploy_domain::agent::{DEFAULT_INTERVAL_SECS, MAX_INTERVAL_SECS, MIN_INTERVAL_SECS};

/// Ticks kept while the panel is away, unless told otherwise: six hours at
/// the interval an agent is installed with by default.
pub const DEFAULT_BUFFER_TICKS: usize = 2160;

/// The least ticks an agent keeps, whatever it is told: a minute at the
/// shortest interval.
pub const MIN_BUFFER_TICKS: usize = 30;

/// Mebibytes the ticks kept may take at most, unless told otherwise.
pub const DEFAULT_BUFFER_MIB: u64 = 64;

/// Where the agent keeps its buffer inside its container.
const DEFAULT_BUFFER_DIR: &str = "/var/lib/oxploy-agent";

/// The most characters of a server id, a token and a URL the agent reads.
const MAX_ID_CHARS: usize = 128;
const MAX_TOKEN_CHARS: usize = 4096;
const MAX_URL_CHARS: usize = 2048;

/// Where the agent reads, where it pushes, and how it is known there.
///
/// Its `Debug` never shows the token.
#[derive(Clone, PartialEq, Eq)]
pub struct Config {
    /// The panel, as the server reaches it.
    pub panel_url: String,
    /// Where the batches go: the panel's ingest route of the server.
    pub push_url: String,
    /// The server as its row is known to the panel.
    pub server_id: String,
    /// The token of the server. May be empty before self-enrollment.
    pub token: String,
    /// Single-use onboarding key for agent transport self-enrollment (MSH-002).
    pub onboarding_key: Option<String>,
    /// Single-use worker enrollment token (MSH-007). When set, the agent
    /// enrolls this server as a cluster worker after it has a server token.
    pub worker_enroll_token: Option<String>,
    /// How long the agent waits between two readings.
    pub interval: Duration,
    /// The directory of the buffer.
    pub buffer_dir: PathBuf,
    /// The most ticks the buffer keeps.
    pub buffer_ticks: usize,
    /// The most bytes the buffer takes.
    pub buffer_bytes: u64,
    /// A PEM file with a certificate to trust the panel with, where it is
    /// not signed by a root the agent knows.
    pub ca_file: Option<PathBuf>,
    /// Whether the outbound agent transport is on (P21.S01): the agent dials
    /// the panel and holds the connection for exec, file and Docker frames.
    pub transport_enabled: bool,
    /// The WebSocket URL of the transport connection, derived from the panel
    /// URL unless OXPLOY_AGENT_CONNECT_URL names it.
    pub connect_url: String,
    /// The Docker daemon socket frames forward bytes to.
    pub docker_socket: PathBuf,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("panel_url", &self.panel_url)
            .field("push_url", &self.push_url)
            .field("server_id", &self.server_id)
            .field("token", &"<redacted>")
            .field("interval", &self.interval)
            .field("buffer_dir", &self.buffer_dir)
            .field("buffer_ticks", &self.buffer_ticks)
            .field("buffer_bytes", &self.buffer_bytes)
            .field("ca_file", &self.ca_file)
            .field("transport_enabled", &self.transport_enabled)
            .field("connect_url", &self.connect_url)
            .field("docker_socket", &self.docker_socket)
            .field("onboarding_key", &self.onboarding_key.as_ref().map(|_| "<redacted>"))
            .field("worker_enroll_token", &self.worker_enroll_token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Why the agent cannot be run with what it was told.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// A variable the agent cannot do without is unset or blank.
    #[error("{name} is not set: {what}")]
    Missing {
        /// The variable.
        name: &'static str,
        /// What it is for.
        what: &'static str,
    },
    /// A variable is set to something the agent cannot use.
    #[error("{name} is set to {value:?}, which is not {what}")]
    Invalid {
        /// The variable.
        name: &'static str,
        /// What it was set to.
        value: String,
        /// What it has to be.
        what: String,
    },
}

/// The value of `name`, as it is set and not blank.
fn set(name: &'static str) -> Option<String> {
    std::env::var(name).ok().map(|value| value.trim().to_owned()).filter(|value| !value.is_empty())
}

fn required(name: &'static str, what: &'static str) -> Result<String, ConfigError> {
    set(name).ok_or(ConfigError::Missing { name, what })
}

fn invalid(name: &'static str, value: &str, what: impl Into<String>) -> ConfigError {
    ConfigError::Invalid { name, value: value.to_owned(), what: what.into() }
}

/// The panel URL, with the one slash a URL ends in cut off: the agent adds
/// the path of its route itself.
fn panel_url_of(raw: &str) -> Result<String, ConfigError> {
    const NAME: &str = "OXPLOY_AGENT_PANEL_URL";
    if raw.chars().count() > MAX_URL_CHARS {
        return Err(invalid(NAME, raw, format!("at most {MAX_URL_CHARS} characters")));
    }
    let mut url = reqwest::Url::parse(raw)
        .map_err(|_| invalid(NAME, raw, "a URL such as https://panel.example.com"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid(NAME, raw, "a URL that starts with http:// or https://"));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(invalid(NAME, raw, "a URL that names a host"));
    }
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&path);
    Ok(url.to_string().trim_end_matches('/').to_owned())
}

/// The number `name` is set to, where it is set, within `range`.
fn number_of(
    name: &'static str,
    value: Option<String>,
    range: std::ops::RangeInclusive<u64>,
) -> Result<Option<u64>, ConfigError> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let parsed = raw.parse::<u64>().ok().filter(|n| range.contains(n)).ok_or_else(|| {
        invalid(name, &raw, format!("a whole number from {} to {}", range.start(), range.end()))
    })?;
    Ok(Some(parsed))
}

impl Config {
    /// Read the configuration from the environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        let panel_url = panel_url_of(&required(
            "OXPLOY_AGENT_PANEL_URL",
            "where the server reaches the panel",
        )?)?;
        let server_id = required("OXPLOY_AGENT_SERVER_ID", "the server as the panel knows it")?;
        if server_id.chars().count() > MAX_ID_CHARS
            || !server_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(invalid(
                "OXPLOY_AGENT_SERVER_ID",
                &server_id,
                format!(
                    "the id of the server: letters, digits, `_` and `-`, at most {MAX_ID_CHARS} of them"
                ),
            ));
        }
        let onboarding_key = set("OXPLOY_AGENT_ONBOARDING_KEY");
        let worker_enroll_token = set("OXPLOY_AGENT_WORKER_ENROLL_TOKEN");
        let token = match set("OXPLOY_AGENT_TOKEN") {
            Some(token) => token,
            None if onboarding_key.is_some() => String::new(),
            None => {
                return Err(ConfigError::Missing {
                    name: "OXPLOY_AGENT_TOKEN",
                    what: "the token the agent pushes with (or set OXPLOY_AGENT_ONBOARDING_KEY for self-enrollment)",
                });
            }
        };
        if !token.is_empty()
            && (token.chars().count() > MAX_TOKEN_CHARS
                || !token.chars().all(|c| c.is_ascii_graphic()))
        {
            return Err(invalid(
                "OXPLOY_AGENT_TOKEN",
                &token,
                format!(
                    "the token as the panel issued it, with no space or line break: at most {MAX_TOKEN_CHARS} characters"
                ),
            ));
        }
        let interval_secs = number_of(
            "OXPLOY_AGENT_INTERVAL_SECS",
            set("OXPLOY_AGENT_INTERVAL_SECS"),
            u64::from(MIN_INTERVAL_SECS)..=u64::from(MAX_INTERVAL_SECS),
        )?
        .unwrap_or_else(|| u64::from(DEFAULT_INTERVAL_SECS));
        let buffer_ticks = number_of(
            "OXPLOY_AGENT_BUFFER_TICKS",
            set("OXPLOY_AGENT_BUFFER_TICKS"),
            u64::try_from(MIN_BUFFER_TICKS).unwrap_or(u64::MAX)..=1_000_000,
        )?
        .map_or(DEFAULT_BUFFER_TICKS, |n| usize::try_from(n).unwrap_or(usize::MAX));
        let buffer_mib =
            number_of("OXPLOY_AGENT_BUFFER_MAX_MB", set("OXPLOY_AGENT_BUFFER_MAX_MB"), 1..=16_384)?
                .unwrap_or(DEFAULT_BUFFER_MIB);

        let connect_url = set("OXPLOY_AGENT_CONNECT_URL").unwrap_or_else(|| {
            let ws_scheme = if panel_url.starts_with("https://") { "wss" } else { "ws" };
            let base = panel_url
                .strip_prefix("https://")
                .or_else(|| panel_url.strip_prefix("http://"))
                .unwrap_or(&panel_url);
            format!("{ws_scheme}://{base}/api/v1/agent-transport/connect?server_id={server_id}")
        });

        Ok(Self {
            push_url: format!("{panel_url}/api/v1/agent/servers/{server_id}/metrics"),
            panel_url,
            server_id,
            token,
            interval: Duration::from_secs(interval_secs),
            buffer_dir: set("OXPLOY_AGENT_BUFFER_DIR")
                .map_or_else(|| PathBuf::from(DEFAULT_BUFFER_DIR), PathBuf::from),
            buffer_ticks,
            buffer_bytes: buffer_mib * 1024 * 1024,
            ca_file: set("OXPLOY_AGENT_CA_FILE").map(PathBuf::from),
            transport_enabled: set("OXPLOY_AGENT_TRANSPORT")
                .is_some_and(|v| v.eq_ignore_ascii_case("agent")),
            connect_url,
            docker_socket: set("OXPLOY_AGENT_DOCKER_SOCKET")
                .map_or_else(|| PathBuf::from("/var/run/docker.sock"), PathBuf::from),
            onboarding_key,
            worker_enroll_token,
        })
    }
}
