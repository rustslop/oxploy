//! The log drain of a server (OBS-014, OBS-015, OBS-016, OBS-017; P12.S04).
//!
//! Fluent Bit runs as a container Oxploy manages on the server, forwarding
//! what the containers that opted in write to Axiom, New Relic, CloudWatch,
//! or wherever a custom config sends it. Modelled on Coolify's
//! `StartLogDrain`, `StopLogDrain` and `ValidFluentBitConfig`.
//!
//! A resource opts in with the label [`RESOURCE_LABEL`] set to `true`: a
//! deploy gives each such service of its compose file the logging block of
//! [`resource_logging`], which makes the Docker daemon of the host forward
//! what the container writes to `127.0.0.1:24224`. The drain runs on the host
//! network and listens on that address only, so nothing off the host reaches
//! it; it mounts the two files of its config, and no socket.
//!
//! The keys of a drain reach the container as its environment, named from the
//! config, so the files on the server hold none. A [`LogDrain`] goes to the
//! row of the server sealed ([`seal`]) and is opened only to be started
//! ([`open`]); its `Debug` never shows a key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bollard::errors::Error as DockerError;
use bollard::models::ContainerInspectResponse;
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};
use utoipa::ToSchema;

use crate::docker::{ContainerResourceLimits, ContainerRunConfig};
use crate::error::InfraError;
use crate::server::ServerContext;

/// Name of the drain container Oxploy manages on a server.
pub const CONTAINER_NAME: &str = "oxploy-log-drain";

/// The image the drain runs from.
pub const IMAGE: &str = "cr.fluentbit.io/fluent/fluent-bit:5.1";

/// Environment variable naming another image for the drain, as a stand-in on
/// a test bed is: set and not blank, it replaces [`IMAGE`].
const IMAGE_ENV: &str = "OXPLOY_FLUENT_BIT_IMAGE";

/// The label a service of a compose file opts in with, set to `true`.
pub const RESOURCE_LABEL: &str = "com.oxploy.log-drain";

/// Where the Docker daemon of the host forwards to: the listener of the
/// drain, on the loopback of the host.
pub const FORWARD_ADDRESS: &str = "tcp://127.0.0.1:24224";

/// The port the drain listens on, on `127.0.0.1` of the host.
const FORWARD_PORT: u16 = 24_224;

/// The file of the config in the directory of the drain on the server, and
/// where the container reads it.
const CONFIG_FILE: &str = "fluent-bit.conf";

/// The file of the parsers, beside the config.
const PARSERS_FILE: &str = "parsers.conf";

/// Labels marking the container as Oxploy's and as the drain.
const MANAGED_LABEL: &str = "com.oxploy.managed";
const DRAIN_LABEL: &str = "com.oxploy.drain";

/// The most the drain may take of the memory of the server: it buffers what
/// it cannot send yet in memory, as the CloudWatch output does.
const MEMORY_LIMIT_BYTES: i64 = 256 * 1024 * 1024;

/// How long a drain just started is given to be running, or to exit.
const RUNNING_WAIT: Duration = Duration::from_secs(15);

/// How often a drain just started is looked at.
const RUNNING_POLL: Duration = Duration::from_millis(500);

/// Prefix of an encrypted value at rest.
const ENC_PREFIX: &str = "enc:";

/// The parsers the generated configs come with: one that drops an empty line.
const DEFAULT_PARSERS: &str = "[PARSER]
    Name        empty_line_skipper
    Format      regex
    Regex       /^(?!\\s*$).+/
";

/// The default prefix of the CloudWatch log stream; the tag is appended.
const DEFAULT_STREAM_PREFIX: &str = "oxploy-";

/// The sections a config may hold, and the only two a parsers file may.
const CONFIG_SECTIONS: [&str; 6] =
    ["SERVICE", "INPUT", "FILTER", "OUTPUT", "PARSER", "MULTILINE_PARSER"];
const PARSER_SECTIONS: [&str; 2] = ["PARSER", "MULTILINE_PARSER"];

/// Plugins a custom config may not name: they run code of their own, or read
/// the server.
const DENIED_PLUGINS: [&str; 5] = ["lua", "wasm", "exec", "exec_wasi", "file"];

/// Which drain a server sends to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = LogDrainKind, rename_all = "snake_case")]
pub enum Kind {
    /// None: nothing is sent, and no container runs.
    None,
    /// Axiom, through its ingest API.
    Axiom,
    /// New Relic Logs.
    NewRelic,
    /// Amazon CloudWatch Logs, through its output plugin.
    Cloudwatch,
    /// A Fluent Bit config of the user's own.
    Custom,
}

impl Kind {
    /// Whether a drain of this kind runs the Fluent Bit container.
    #[must_use]
    pub fn runs_container(self) -> bool {
        self != Self::None
    }
}

/// The Axiom dataset the logs go to.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Axiom {
    /// The API token, with write access to the dataset.
    pub api_key: String,
    /// Name of the dataset.
    pub dataset: String,
    /// Where the Axiom API is: `api.axiom.co` when `None`. A host name is
    /// taken over TLS on port 443, as Axiom answers; an `http://` or
    /// `https://` address, with its port and path where there are any, is
    /// for a self-hosted Axiom (or a stand-in) on another port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

/// The New Relic account the logs go to.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = LogDrainNewRelic)]
pub struct NewRelic {
    /// The license key of the account.
    pub license_key: String,
    /// The Logs API, `https://log-api.newrelic.com/log/v1` when `None`, and
    /// `https://log-api.eu.newrelic.com/log/v1` for an account in the EU.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_uri: Option<String>,
}

/// The CloudWatch Logs group the logs go to.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Cloudwatch {
    /// Access key id of an IAM user allowed to write the group.
    pub access_key_id: String,
    /// Secret access key of that user.
    pub secret_access_key: String,
    /// The region the group is in, such as `us-east-1`.
    pub region: String,
    /// Name of the log group, made where it is not.
    pub group: String,
    /// What the log streams are named from; the tag follows it. A short
    /// one, `oxploy-`, when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_prefix: Option<String>,
    /// Another endpoint for the CloudWatch Logs API, for a private partition
    /// or a stand-in; the one of the region when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

/// A Fluent Bit config of the user's own.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    /// The classic config: its `[INPUT]`, `[FILTER]`, `[OUTPUT]` and parser
    /// sections.
    pub config: String,
    /// The parsers file the config names by `Parsers_File`, with parser
    /// sections only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parsers: Option<String>,
}

impl std::fmt::Debug for Axiom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Axiom")
            .field("api_key", &hidden(&self.api_key))
            .field("dataset", &self.dataset)
            .field("domain", &self.domain)
            .finish()
    }
}

impl std::fmt::Debug for NewRelic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewRelic")
            .field("license_key", &hidden(&self.license_key))
            .field("base_uri", &self.base_uri)
            .finish()
    }
}

impl std::fmt::Debug for Cloudwatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cloudwatch")
            .field("access_key_id", &hidden(&self.access_key_id))
            .field("secret_access_key", &hidden(&self.secret_access_key))
            .field("region", &self.region)
            .field("group", &self.group)
            .field("stream_prefix", &self.stream_prefix)
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

impl std::fmt::Debug for Custom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Custom")
            .field("config", &hidden(&self.config))
            .field("parsers", &self.parsers.as_deref().map(|_| "<redacted>"))
            .finish()
    }
}

/// The settings of the drain of a server, as they are saved on its row and
/// as they are started from.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LogDrain {
    /// Which drain it is.
    pub kind: Kind,
    /// The settings of Axiom; needed when `kind` is `axiom`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axiom: Option<Axiom>,
    /// The settings of New Relic; needed when `kind` is `newrelic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newrelic: Option<NewRelic>,
    /// The settings of CloudWatch; needed when `kind` is `cloudwatch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloudwatch: Option<Cloudwatch>,
    /// The custom config; needed when `kind` is `custom`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<Custom>,
}

impl std::fmt::Debug for LogDrain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogDrain")
            .field("kind", &self.kind)
            .field("axiom", &self.axiom)
            .field("newrelic", &self.newrelic)
            .field("cloudwatch", &self.cloudwatch)
            .field("custom", &self.custom)
            .finish()
    }
}

/// Why the settings of a drain were refused: the field and the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The field of the settings, as the request names it.
    pub field: &'static str,
    /// What is wrong with it.
    pub reason: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.field, self.reason)
    }
}

/// What a drain is started from: the two files and the environment of its
/// container. Its `Debug` never shows the environment.
pub struct Generated {
    /// The config.
    pub config: String,
    /// The parsers file the config names.
    pub parsers: String,
    /// The environment of the container; it carries the keys.
    pub env: HashMap<String, String>,
}

impl std::fmt::Debug for Generated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Generated")
            .field("config", &self.config)
            .field("parsers", &self.parsers)
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// The drain container of a server, as its Docker daemon describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DrainContainer {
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

/// What starting a drain came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Started {
    /// No drain was there: this one was created.
    Created,
    /// A drain was there: it was removed and this one runs in its place.
    Replaced,
}

/// What stopping a drain came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Stopped {
    /// The container is gone, with the files of its config.
    Removed,
    /// There was no container; the files of a config are gone.
    None,
}

/// The image the drain runs from: the one `OXPLOY_FLUENT_BIT_IMAGE` names,
/// else [`IMAGE`].
#[must_use]
pub fn image() -> String {
    std::env::var(IMAGE_ENV)
        .ok()
        .map(|image| image.trim().to_owned())
        .filter(|image| !image.is_empty())
        .unwrap_or_else(|| IMAGE.to_owned())
}

/// The directory of the drain on a server, under its data directory.
fn config_dir() -> PathBuf {
    let data_dir = std::env::var("OXPLOY_DATA_DIR").unwrap_or_else(|_| "/etc/oxploy".to_owned());
    Path::new(&data_dir).join("log-drain")
}

/// The `logging` block of a compose service that opted in.
///
/// The Docker daemon forwards what the container writes to the drain of the
/// host, without holding the container back where none listens, and names
/// each batch of lines after the container.
#[must_use]
pub fn resource_logging() -> serde_json::Value {
    serde_json::json!({
        "driver": "fluentd",
        "options": {
            "fluentd-address": FORWARD_ADDRESS,
            "fluentd-async": "true",
            "fluentd-sub-second-precision": "true",
            "tag": "oxploy.{{.Name}}",
            "labels": "com.oxploy.app-name",
        },
    })
}

/// Whether the drain saved on a row of `server` runs the Fluent Bit container.
///
/// That is whether a deploy should give the services that opted in their
/// logging block. Only the kind of the drain is read from its JSON column,
/// so nothing sealed is opened.
#[must_use]
pub fn enabled_in(saved: Option<&serde_json::Value>) -> bool {
    saved
        .and_then(|saved| saved.get("kind"))
        .and_then(|kind| serde_json::from_value::<Kind>(kind.clone()).ok())
        .is_some_and(Kind::runs_container)
}

impl LogDrain {
    /// Check that the drain can be started: what its kind needs is there,
    /// and nothing that is written into its config can break out of its
    /// line. A custom config may hold only what [`check_custom`] allows.
    ///
    /// # Errors
    ///
    /// [`Refused`], naming the field and what is wrong with it.
    pub fn check(&self) -> Result<(), Refused> {
        match self.kind {
            Kind::None => Ok(()),
            Kind::Axiom => check_axiom(self.axiom.as_ref()),
            Kind::NewRelic => check_newrelic(self.newrelic.as_ref()),
            Kind::Cloudwatch => check_cloudwatch(self.cloudwatch.as_ref()),
            Kind::Custom => check_custom_settings(self.custom.as_ref()),
        }
    }

    /// Every field that holds a key, in a fixed order.
    fn keys(&self) -> Vec<&str> {
        let mut keys = Vec::new();
        if let Some(axiom) = &self.axiom {
            keys.push(axiom.api_key.as_str());
        }
        if let Some(newrelic) = &self.newrelic {
            keys.push(newrelic.license_key.as_str());
        }
        if let Some(cloudwatch) = &self.cloudwatch {
            keys.push(cloudwatch.access_key_id.as_str());
            keys.push(cloudwatch.secret_access_key.as_str());
        }
        if let Some(custom) = &self.custom {
            keys.push(custom.config.as_str());
            keys.extend(custom.parsers.as_deref());
        }
        keys
    }

    /// Every field that holds a key, in a fixed order.
    fn keys_mut(&mut self) -> Vec<&mut String> {
        let mut keys = Vec::new();
        if let Some(axiom) = self.axiom.as_mut() {
            keys.push(&mut axiom.api_key);
        }
        if let Some(newrelic) = self.newrelic.as_mut() {
            keys.push(&mut newrelic.license_key);
        }
        if let Some(cloudwatch) = self.cloudwatch.as_mut() {
            keys.push(&mut cloudwatch.access_key_id);
            keys.push(&mut cloudwatch.secret_access_key);
        }
        if let Some(custom) = self.custom.as_mut() {
            keys.push(&mut custom.config);
            keys.extend(custom.parsers.as_mut());
        }
        keys
    }
}

fn refused(field: &'static str, reason: &str) -> Refused {
    Refused { field, reason: format!("must be {reason}") }
}

fn missing(field: &'static str) -> Refused {
    Refused { field, reason: "the settings of this drain are needed".to_owned() }
}

fn check_axiom(axiom: Option<&Axiom>) -> Result<(), Refused> {
    let axiom = axiom.ok_or_else(|| missing("axiom"))?;
    if !secret(&axiom.api_key) {
        return Err(refused("axiom.api_key", "a key without whitespace or control characters"));
    }
    if !only(&axiom.dataset, token) {
        return Err(refused("axiom.dataset", "letters, digits, '_', '-' and '.' only"));
    }
    if axiom.domain.as_deref().is_some_and(|domain| {
        !(hostname(domain) || (domain.contains("://") && is_url(domain, false)))
    }) {
        return Err(refused(
            "axiom.domain",
            "a host name, such as api.axiom.co, or an http or https address",
        ));
    }
    Ok(())
}

fn check_newrelic(newrelic: Option<&NewRelic>) -> Result<(), Refused> {
    let newrelic = newrelic.ok_or_else(|| missing("newrelic"))?;
    if !secret(&newrelic.license_key) {
        return Err(refused(
            "newrelic.license_key",
            "a key without whitespace or control characters",
        ));
    }
    // The nrlogs plugin dials TLS whatever the config says (its upstream
    // is created with FLB_IO_TLS and the plugin's flags carry it), so a
    // plain http:// base_uri would handshake TLS with a plain server and
    // lose every record: only an https address can ever be reached.
    if newrelic.base_uri.as_deref().is_some_and(|uri| !is_url(uri, true)) {
        return Err(refused(
            "newrelic.base_uri",
            "an https address, such as https://log-api.newrelic.com/log/v1",
        ));
    }
    Ok(())
}

fn check_cloudwatch(cloudwatch: Option<&Cloudwatch>) -> Result<(), Refused> {
    let cloudwatch = cloudwatch.ok_or_else(|| missing("cloudwatch"))?;
    let key = "a key without whitespace or control characters";
    if !secret(&cloudwatch.access_key_id) {
        return Err(refused("cloudwatch.access_key_id", key));
    }
    if !secret(&cloudwatch.secret_access_key) {
        return Err(refused("cloudwatch.secret_access_key", key));
    }
    if !region(&cloudwatch.region) {
        return Err(refused("cloudwatch.region", "a region, such as us-east-1"));
    }
    if !(1..=512).contains(&cloudwatch.group.len())
        || !cloudwatch
            .group
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | '#'))
    {
        return Err(refused(
            "cloudwatch.group",
            "1 to 512 of letters, digits, '.', '-', '_', '/' and '#'",
        ));
    }
    if cloudwatch.stream_prefix.as_deref().is_some_and(|prefix| {
        prefix.is_empty()
            || prefix.len() > 256
            || !prefix
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '#'))
    }) {
        return Err(refused(
            "cloudwatch.stream_prefix",
            "1 to 256 of letters, digits, '_', '-', '.', '/' and '#'",
        ));
    }
    // The cloudwatch_logs plugin hands its TLS context to the AWS
    // client either way, so it dials TLS to every endpoint and a plain
    // http:// one could never be reached: only an https address.
    if cloudwatch.endpoint.as_deref().is_some_and(|endpoint| !is_url(endpoint, true)) {
        return Err(refused(
            "cloudwatch.endpoint",
            "an https address, such as https://logs.us-east-1.amazonaws.com",
        ));
    }
    Ok(())
}

fn check_custom_settings(custom: Option<&Custom>) -> Result<(), Refused> {
    let custom = custom.ok_or_else(|| missing("custom"))?;
    if custom.config.trim().is_empty() {
        return Err(refused("custom.config", "the config of the drain"));
    }
    if let Some(reason) = check_custom(&custom.config, false) {
        return Err(refused("custom.config", &reason));
    }
    if let Some(parsers) = custom.parsers.as_deref()
        && let Some(reason) = check_custom(parsers, true)
    {
        return Err(refused("custom.parsers", &reason));
    }
    Ok(())
}

/// Seal the keys of `drain` for the row of the server.
///
/// Each one is encrypted under `key`, as a value of `oxploy_api::crypto` is.
/// With no key they are kept as they are, and a value sealed already is left
/// alone, so a saved drain can be saved again.
///
/// # Errors
///
/// [`InfraError`] when a key cannot be encrypted.
pub fn seal(drain: &LogDrain, key: Option<&[u8]>) -> Result<LogDrain, InfraError> {
    let Some(key) = key else {
        return Ok(drain.clone());
    };
    let mut sealed = drain.clone();
    for value in sealed.keys_mut() {
        if value.starts_with(ENC_PREFIX) {
            continue;
        }
        let ciphertext = oxploy_auth::encrypt(key, value).map_err(|e| {
            InfraError::OperationFailed(format!(
                "a key of the log drain could not be encrypted: {e}"
            ))
        })?;
        *value = format!("{ENC_PREFIX}{ciphertext}");
    }
    Ok(sealed)
}

/// Open the keys of the drain `saved` on a row, under `key`. A value that is
/// not sealed is taken as it is, as `oxploy_api::crypto` takes it; one that
/// is sealed needs the key.
///
/// # Errors
///
/// [`InfraError`] where no key is configured for a sealed value, or where the
/// key does not open it.
pub fn open(saved: &LogDrain, key: Option<&[u8]>) -> Result<LogDrain, InfraError> {
    let mut opened = saved.clone();
    for value in opened.keys_mut() {
        let Some(ciphertext) = value.strip_prefix(ENC_PREFIX) else {
            continue;
        };
        let Some(key) = key else {
            return Err(InfraError::OperationFailed(
                "OXPLOY_DATA_KEY is not set; the keys of the log drain cannot be read".to_owned(),
            ));
        };
        *value = oxploy_auth::decrypt(key, ciphertext).map_err(|e| {
            InfraError::OperationFailed(format!("a key of the log drain cannot be read: {e}"))
        })?;
    }
    Ok(opened)
}

/// What a `Debug` shows of a key: nothing, but whether there is one.
fn hidden(value: &str) -> &str {
    if value.is_empty() { "" } else { "<redacted>" }
}

/// Whether `text` is a key the environment of the container may carry: not
/// empty, and printable characters only, since the config puts it on a line.
fn secret(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_graphic())
}

/// Whether `text` is not empty and holds only characters `allowed` takes.
fn only(text: &str, allowed: fn(char) -> bool) -> bool {
    !text.is_empty() && text.chars().all(allowed)
}

fn token(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// Whether `text` is a host name: labels of letters, digits and hyphens
/// between dots, none empty, none ending in a hyphen.
fn hostname(text: &str) -> bool {
    text.contains('.')
        && text.len() <= 253
        && text.split('.').all(|label| {
            !label.is_empty()
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Whether `text` is an address with a scheme, a host and nothing but a path
/// after it: no user name, no query and no fragment. `http` is taken only
/// where `secure_only` is `false`.
fn is_url(text: &str, secure_only: bool) -> bool {
    let rest = if let Some(rest) = text.strip_prefix("https://") {
        rest
    } else if secure_only {
        return false;
    } else {
        let Some(rest) = text.strip_prefix("http://") else {
            return false;
        };
        rest
    };
    if rest.is_empty() || rest.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.strip_prefix('[').map_or_else(
        || authority.rsplit_once(':').map_or(authority, |(host, _)| host),
        |bracketed| bracketed.split_once(']').map_or("", |(host, _)| host),
    );
    !authority.contains('@') && !host.is_empty() && hostname(host)
}

/// Whether `text` is a region as AWS names them: `us-east-1`, `ap-southeast-5`.
fn region(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let Some((first, last)) = parts.first().zip(parts.last()) else {
        return false;
    };
    parts.len() >= 3
        && first.len() == 2
        && parts[..parts.len() - 1]
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase()))
        && !last.is_empty()
        && last.bytes().all(|b| b.is_ascii_digit())
}

/// Why a custom Fluent Bit config is not allowed, or `None` when it is safe.
///
/// A config may use the classic sections and name its plugins literally: no
/// Lua, WASM or `exec` plugin, which would run code in the drain, no `file`
/// input, which would read the server, no `plugins_file` and no meta
/// directive but `@set`. A parsers file may hold parser sections only.
#[must_use]
pub fn check_custom(text: &str, parsers_only: bool) -> Option<String> {
    let allowed: &[&str] = if parsers_only { &PARSER_SECTIONS } else { &CONFIG_SECTIONS };
    let mut section = String::new();
    for (number, raw) in text.split(['\n', '\r']).enumerate() {
        let line = raw.trim();
        let at = number + 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(directive) = line.strip_prefix('@') {
            let name = directive.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
            if parsers_only || name != "@set" {
                return Some(format!("line {at} uses the {name} directive"));
            }
            continue;
        }
        if line.starts_with('[') {
            let Some(name) = section_name(line) else {
                return Some(format!("line {at} is not a valid section header"));
            };
            let found = name.to_ascii_uppercase();
            if !allowed.contains(&found.as_str()) {
                return Some(format!(
                    "line {at} uses the [{found}] section; allowed sections: {}",
                    allowed.join(", ")
                ));
            }
            section = found;
            continue;
        }
        if section.is_empty() {
            return Some(format!("line {at} is outside a section"));
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let key = parts.next().unwrap_or_default().to_ascii_lowercase();
        let mut chars = key.chars();
        if !chars.next().is_some_and(|c| c.is_ascii_lowercase() || c == '_')
            || !chars.all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' || c == '_'
            })
        {
            return Some(format!("line {at} has an invalid key"));
        }
        if key == "plugins_file" {
            return Some(format!("line {at} uses the {key} key"));
        }
        if key == "name" && matches!(section.as_str(), "INPUT" | "FILTER" | "OUTPUT") {
            let plugin = parts
                .next()
                .unwrap_or_default()
                .trim()
                .split("://")
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !only(&plugin, |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
                return Some(format!("line {at} must name a plugin literally"));
            }
            if DENIED_PLUGINS.contains(&plugin.as_str()) {
                return Some(format!("line {at} uses the {plugin} plugin"));
            }
        }
    }
    None
}

/// The name in a section header `[NAME]`, when the line is one.
fn section_name(line: &str) -> Option<&str> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let name = inner.trim();
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphabetic() || c == '_')).then_some(name)
}

/// The `name` of a server as the config writes it: Fluent Bit reads its
/// config line by line, so a line break could add a section, and the modify
/// filter splits `Set` on spaces.
fn config_value(name: &str) -> String {
    name.trim().chars().map(|c| if c.is_whitespace() || c.is_control() { '-' } else { c }).collect()
}

/// Make the config, the parsers and the environment of the container of
/// `drain`, with `server_name` written into the records as `oxploy.server_name`.
///
/// The drain is checked first, so that nothing unchecked is written into a
/// config. A key is not written into the config: the config names an
/// environment variable, and the environment carries the key.
///
/// # Errors
///
/// [`Refused`] as [`LogDrain::check`] does, for a drain that cannot be
/// started.
pub fn generate(drain: &LogDrain, server_name: &str) -> Result<Generated, Refused> {
    if drain.kind == Kind::None {
        return Err(Refused {
            field: "kind",
            reason: "none: there is no drain to start".to_owned(),
        });
    }
    drain.check()?;
    let server_name = config_value(server_name);
    let mut env = HashMap::from([("OXPLOY_SERVER_NAME".to_owned(), server_name.clone())]);
    let (config, parsers) = match drain.kind {
        Kind::None => return Err(missing("kind")),
        Kind::Axiom => {
            let axiom = drain.axiom.as_ref().ok_or_else(|| missing("axiom"))?;
            (
                format!("{}{}", head(&server_name), axiom_output(axiom, &mut env)),
                DEFAULT_PARSERS.to_owned(),
            )
        }
        Kind::NewRelic => {
            let newrelic = drain.newrelic.as_ref().ok_or_else(|| missing("newrelic"))?;
            (
                format!("{}{}", head(&server_name), newrelic_output(newrelic, &mut env)),
                DEFAULT_PARSERS.to_owned(),
            )
        }
        Kind::Cloudwatch => {
            let cloudwatch = drain.cloudwatch.as_ref().ok_or_else(|| missing("cloudwatch"))?;
            (
                format!("{}{}", head(&server_name), cloudwatch_output(cloudwatch, &mut env)),
                DEFAULT_PARSERS.to_owned(),
            )
        }
        Kind::Custom => {
            let custom = drain.custom.as_ref().ok_or_else(|| missing("custom"))?;
            let parsers = custom.parsers.clone().unwrap_or_else(|| DEFAULT_PARSERS.to_owned());
            (custom.config.clone(), parsers)
        }
    };
    Ok(Generated { config, parsers, env })
}

/// The service, the input and the filter every generated config opens with:
/// Fluent Bit takes what the Docker daemon forwards on the loopback of the
/// host, and names the server in each record where the record does not.
fn head(server_name: &str) -> String {
    format!(
        "[SERVICE]
    Flush     5
    Daemon    off
    Log_Level warn
    Parsers_File  /{PARSERS_FILE}
[INPUT]
    Name              forward
    Listen            127.0.0.1
    Port              {FORWARD_PORT}
    Buffer_Chunk_Size 1M
    Buffer_Max_Size   6M
[FILTER]
    Name                modify
    Match               *
    Set                 oxploy.server_name {server_name}
"
    )
}

/// Where an Axiom drain sends: the host, the port, whether TLS is on and
/// the path the ingest route hangs from. A bare host name is Axiom's own,
/// over TLS on 443; an address with a scheme names its port (443 over
/// HTTPS, 80 over HTTP where none is written) and any path it is served
/// under, as a self-hosted Axiom or a stand-in is.
fn axiom_where(domain: Option<&str>) -> (String, String, bool, String) {
    let Some(domain) = domain.map(str::trim).filter(|domain| !domain.is_empty()) else {
        return ("api.axiom.co".to_owned(), "443".to_owned(), true, String::new());
    };
    let Some((scheme, rest)) = domain.split_once("://") else {
        return (domain.to_owned(), "443".to_owned(), true, String::new());
    };
    let tls = scheme.eq_ignore_ascii_case("https");
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, format!("/{}", path.trim_matches('/'))),
        None => (rest, String::new()),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
            (host.to_owned(), port.to_owned())
        }
        _ => (authority.to_owned(), if tls { "443" } else { "80" }.to_owned()),
    };
    let path = if path == "/" { String::new() } else { path };
    (host, port, tls, path)
}

fn axiom_output(axiom: &Axiom, env: &mut HashMap<String, String>) -> String {
    env.insert("AXIOM_API_KEY".to_owned(), axiom.api_key.clone());
    let (host, port, tls, prefix) = axiom_where(axiom.domain.as_deref());
    env.insert("AXIOM_HOST".to_owned(), host);
    env.insert("AXIOM_PORT".to_owned(), port);
    env.insert("AXIOM_DATASET".to_owned(), axiom.dataset.clone());
    format!(
        "[OUTPUT]
    Name            http
    Match           *
    Host            ${{AXIOM_HOST}}
    Port            ${{AXIOM_PORT}}
    URI             {prefix}/v1/ingest/${{AXIOM_DATASET}}
    Header          Authorization Bearer ${{AXIOM_API_KEY}}
    compress        gzip
    format          json
    json_date_key   _time
    json_date_format iso8601
    tls             {}
",
        if tls { "On" } else { "Off" }
    )
}

fn newrelic_output(newrelic: &NewRelic, env: &mut HashMap<String, String>) -> String {
    env.insert("LICENSE_KEY".to_owned(), newrelic.license_key.clone());
    let base_uri = newrelic
        .base_uri
        .clone()
        .unwrap_or_else(|| "https://log-api.newrelic.com/log/v1".to_owned());
    env.insert("BASE_URI".to_owned(), base_uri.clone());
    // The nrlogs plugin always dials TLS: its upstream is created with
    // FLB_IO_TLS whatever `tls` says, so a plain http:// base_uri could
    // only ever handshake TLS with a plain server ("wrong version
    // number") and lose every record. There is no plain form to ask
    // for, and `check_newrelic` refuses one.
    // A loopback address is a stand-in with a self-signed certificate:
    // say not to verify it there, and only there.
    let (_, host, _) = url_parts(&base_uri);
    let verify_off = if is_loopback_host(&host) {
        "    tls.verify          Off\n    tls.verify_hostname Off\n"
    } else {
        ""
    };
    format!(
        "[OUTPUT]
    Name        nrlogs
    Match       *
    license_key ${{LICENSE_KEY}}
    base_uri    ${{BASE_URI}}
{verify_off}"
    )
}

/// Split an address with a scheme into whether it is https, its host and
/// its port where the address names one. A bare authority (no scheme) is
/// taken as https. A bracketed IPv6 host loses its brackets.
fn url_parts(text: &str) -> (bool, String, Option<String>) {
    let trimmed = text.trim();
    let (https, rest) = trimmed.strip_prefix("https://").map_or_else(
        || trimmed.strip_prefix("http://").map_or((true, trimmed), |rest| (false, rest)),
        |rest| (true, rest),
    );
    let authority = rest.split('/').next().unwrap_or_default();
    if let Some(bracketed) = authority.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']').unwrap_or((bracketed, ""));
        let port = after
            .strip_prefix(':')
            .filter(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
            .map(str::to_owned);
        return (https, host.to_owned(), port);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
            (https, host.to_owned(), Some(port.to_owned()))
        }
        _ => (https, authority.to_owned(), None),
    }
}

/// Whether `host` names the machine itself: a loopback name or address.
fn is_loopback_host(host: &str) -> bool {
    let bare = host.trim_matches(['[', ']']);
    bare.eq_ignore_ascii_case("localhost")
        || bare.to_ascii_lowercase().ends_with(".localhost")
        || bare.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn cloudwatch_output(cloudwatch: &Cloudwatch, env: &mut HashMap<String, String>) -> String {
    env.insert("AWS_ACCESS_KEY_ID".to_owned(), cloudwatch.access_key_id.clone());
    env.insert("AWS_SECRET_ACCESS_KEY".to_owned(), cloudwatch.secret_access_key.clone());
    env.insert("AWS_REGION".to_owned(), cloudwatch.region.clone());
    // The cloudwatch_logs plugin takes an endpoint host (no scheme, no
    // port): it dials `endpoint` as the host, takes the port from the
    // generic `Port` property (443 where none is set), and TLS from the
    // generic `tls` property. A port left in `endpoint` makes it look
    // up a host named `host:port`, and a scheme left in makes it dial a
    // host named after the scheme: neither leaves the machine. Where
    // the endpoint is a loopback stand-in over https, its self-signed
    // certificate is not verified, and only there.
    let endpoint = cloudwatch.endpoint.as_deref().map_or_default(|endpoint| {
        let (https, host, port) = url_parts(endpoint);
        let mut lines = format!("    endpoint          {host}\n");
        if let Some(port) = port {
            lines.push_str("    Port              ");
            lines.push_str(&port);
            lines.push('\n');
        }
        // No `tls` line is written: the plugin's flags carry no
        // FLB_IO_TLS, so a `tls On` there is a config error ("does not
        // support TLS") in Fluent Bit 5.1, and the plugin dials TLS
        // through the context it hands the AWS client either way. A
        // plain http:// endpoint is refused in `check_cloudwatch`.
        if https && is_loopback_host(&host) {
            lines.push_str("    tls.verify        Off\n    tls.verify_hostname Off\n");
        }
        lines
    });
    format!(
        "[OUTPUT]
    Name               cloudwatch_logs
    Match              *
    region             ${{AWS_REGION}}
    log_group_name     {}
    log_stream_prefix  {}
    auto_create_group  true
{endpoint}",
        cloudwatch.group,
        cloudwatch.stream_prefix.as_deref().unwrap_or(DEFAULT_STREAM_PREFIX)
    )
}

/// Read the drain container of the server `ctx` reaches.
///
/// # Errors
///
/// [`InfraError`] when the Docker daemon of the server cannot be asked.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn status(ctx: &ServerContext) -> Result<Option<DrainContainer>, InfraError> {
    match ctx.docker().inspect_container(CONTAINER_NAME).await {
        Ok(found) => Ok(Some(container_of(&found))),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Run the drain of the server `ctx` reaches from `drain`, named after
/// `server_name` in its records.
///
/// The drain is checked and its config made before anything on the server is
/// touched, so a config that is refused changes nothing. The two files are
/// written, the image is pulled as well as it can be, and the drain that is
/// there is removed for the new one: both listen on the same port. One that
/// exits at once, as one with a config Fluent Bit refuses does, is an error
/// and goes, and no drain runs then until the next start.
///
/// # Errors
///
/// [`InfraError`] when the settings are refused, the files cannot be written,
/// or the container cannot be created or started, or exits at once: with the
/// last of what it logged, its keys cut out.
#[instrument(skip(ctx, drain), fields(local = ctx.is_local()))]
pub async fn start(
    ctx: &ServerContext,
    server_name: &str,
    drain: &LogDrain,
) -> Result<Started, InfraError> {
    let generated =
        generate(drain, server_name).map_err(|e| InfraError::OperationFailed(e.to_string()))?;
    let image = image();
    if let Err(e) = ctx.docker().pull_image_blocking(&image).await {
        warn!(image = %image, error = %e, "the image of the log drain could not be pulled; starting the container from what the server holds");
    }
    let dir = config_dir();
    ctx.write_file_atomic(&dir.join(CONFIG_FILE), generated.config.as_bytes()).await?;
    ctx.write_file_atomic(&dir.join(PARSERS_FILE), generated.parsers.as_bytes()).await?;

    let replaced = match ctx.docker().remove_container(CONTAINER_NAME, true).await {
        Ok(()) => true,
        Err(e) if is_not_found(&e) => false,
        Err(e) => return Err(e),
    };
    create(ctx, &image, &generated, &drain.keys()).await?;
    Ok(if replaced { Started::Replaced } else { Started::Created })
}

/// Remove the drain of the server `ctx` reaches, with the files of its config.
///
/// # Errors
///
/// [`InfraError`] when the Docker daemon of the server refuses the removal,
/// or the files cannot be removed.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn stop(ctx: &ServerContext) -> Result<Stopped, InfraError> {
    let there = match ctx.docker().remove_container(CONTAINER_NAME, true).await {
        Ok(()) => true,
        Err(e) if is_not_found(&e) => false,
        Err(e) => return Err(e),
    };
    ctx.remove_dir_all_if_exists(&config_dir()).await?;
    Ok(if there { Stopped::Removed } else { Stopped::None })
}

/// Create and start the drain from `generated`, and see that it keeps running.
async fn create(
    ctx: &ServerContext,
    image: &str,
    generated: &Generated,
    keys: &[&str],
) -> Result<(), InfraError> {
    let dir = config_dir();
    ctx.docker()
        .create_and_start_configured(ContainerRunConfig {
            name: CONTAINER_NAME,
            image,
            env: generated.env.clone(),
            labels: HashMap::from([
                (MANAGED_LABEL.to_owned(), "true".to_owned()),
                (DRAIN_LABEL.to_owned(), "fluent-bit".to_owned()),
            ]),
            binds: vec![
                format!("{}:/{CONFIG_FILE}:ro", dir.join(CONFIG_FILE).display()),
                format!("{}:/{PARSERS_FILE}:ro", dir.join(PARSERS_FILE).display()),
            ],
            port_bindings: Vec::new(),
            network: Some("host"),
            restart_policy: Some("unless-stopped"),
            entrypoint: Vec::new(),
            cmd: vec!["-c".to_owned(), format!("/{CONFIG_FILE}")],
            resources: ContainerResourceLimits {
                nano_cpus: None,
                memory_bytes: Some(MEMORY_LIMIT_BYTES),
                memory_reservation_bytes: None,
            },
            health_check: None,
        })
        .await?;
    await_running(ctx, keys).await
}

/// Wait for the drain just started to be running, or to stop.
///
/// One that is not running, or that Docker already restarted, is an error and
/// goes. One still running when [`RUNNING_WAIT`] has passed is taken as
/// running. What it logged goes into the error with every key cut out of it.
async fn await_running(ctx: &ServerContext, keys: &[&str]) -> Result<(), InfraError> {
    let deadline = tokio::time::Instant::now() + RUNNING_WAIT;
    loop {
        let found = ctx.docker().inspect_container(CONTAINER_NAME).await?;
        let drain = container_of(&found);
        if drain.running && drain.restart_count == 0 {
            return Ok(());
        }
        if !drain.running || drain.restart_count > 0 {
            let logs =
                ctx.docker().container_log_tail(CONTAINER_NAME, 20).await.unwrap_or_default();
            let _ = ctx.docker().remove_container(CONTAINER_NAME, true).await;
            let code = drain.exit_code.map_or_else(|| "none".to_owned(), |code| code.to_string());
            // A short value, as the name of the server is, would be cut out
            // of every word that holds it.
            let redacted = keys
                .iter()
                .copied()
                .filter(|key| key.len() >= 8)
                .fold(logs, |logs, key| logs.replace(key, "<redacted>"));
            return Err(InfraError::OperationFailed(format!(
                "the {CONTAINER_NAME} container stopped at once (exit code {code}, status {}): {}",
                drain.status.as_deref().unwrap_or("unknown"),
                redacted.trim()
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

fn container_of(found: &ContainerInspectResponse) -> DrainContainer {
    let state = found.state.as_ref();
    DrainContainer {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn axiom(domain: Option<&str>) -> LogDrain {
        LogDrain {
            kind: Kind::Axiom,
            axiom: Some(Axiom {
                api_key: "test-key".to_owned(),
                dataset: "logs".to_owned(),
                domain: domain.map(str::to_owned),
            }),
            newrelic: None,
            cloudwatch: None,
            custom: None,
        }
    }

    #[test]
    fn axiom_bare_host_still_sends_over_tls_to_443() {
        let generated = generate(&axiom(None), "srv").expect("a generated config");
        assert_eq!(generated.env.get("AXIOM_HOST").map(String::as_str), Some("api.axiom.co"));
        assert_eq!(generated.env.get("AXIOM_PORT").map(String::as_str), Some("443"));
        assert!(generated.config.contains("tls             On"), "{}", generated.config);
        assert!(generated.config.contains("URI             /v1/ingest/"), "{}", generated.config);
    }

    #[test]
    fn axiom_an_http_address_names_its_host_port_and_path_without_tls() {
        let drain = axiom(Some("http://127.0.0.1:9999/self-hosted"));
        let generated = generate(&drain, "srv").expect("a generated config");
        assert_eq!(generated.env.get("AXIOM_HOST").map(String::as_str), Some("127.0.0.1"));
        assert_eq!(generated.env.get("AXIOM_PORT").map(String::as_str), Some("9999"));
        assert!(generated.config.contains("tls             Off"), "{}", generated.config);
        assert!(
            generated.config.contains("URI             /self-hosted/v1/ingest/"),
            "{}",
            generated.config
        );
    }

    #[test]
    fn axiom_an_https_address_defaults_to_443() {
        let (host, port, tls, prefix) = axiom_where(Some("https://axiom.example.test"));
        assert_eq!(host, "axiom.example.test");
        assert_eq!(port, "443");
        assert!(tls);
        assert_eq!(prefix, "");
    }

    fn newrelic(base_uri: Option<&str>) -> LogDrain {
        LogDrain {
            kind: Kind::NewRelic,
            axiom: None,
            newrelic: Some(NewRelic {
                license_key: "test-key".to_owned(),
                base_uri: base_uri.map(str::to_owned),
            }),
            cloudwatch: None,
            custom: None,
        }
    }

    #[test]
    fn new_relic_an_http_base_uri_is_refused() {
        // nrlogs always dials TLS, so a plain address could never be
        // reached: it is refused rather than saved to lose every record.
        let refused = newrelic(Some("http://127.0.0.1:9999/log/v1")).check();
        assert_eq!(
            refused,
            Err(Refused {
                field: "newrelic.base_uri",
                reason: "must be an https address, such as https://log-api.newrelic.com/log/v1"
                    .to_owned()
            })
        );
    }

    #[test]
    fn new_relic_a_loopback_https_base_uri_turns_verify_off() {
        let drain = newrelic(Some("https://127.0.0.1:9999/log/v1"));
        let generated = generate(&drain, "srv").expect("a generated config");
        assert!(generated.config.contains("tls.verify"), "{}", generated.config);
        assert!(generated.config.contains("tls.verify_hostname Off"), "{}", generated.config);
        assert_eq!(
            generated.env.get("BASE_URI").map(String::as_str),
            Some("https://127.0.0.1:9999/log/v1")
        );
    }

    #[test]
    fn new_relic_a_real_https_base_uri_keeps_verify_on() {
        let drain = newrelic(Some("https://log-api.newrelic.com/log/v1"));
        let generated = generate(&drain, "srv").expect("a generated config");
        assert!(!generated.config.contains("tls.verify"), "{}", generated.config);
    }

    fn cloudwatch(endpoint: Option<&str>) -> LogDrain {
        LogDrain {
            kind: Kind::Cloudwatch,
            axiom: None,
            newrelic: None,
            cloudwatch: Some(Cloudwatch {
                access_key_id: "test-key-id".to_owned(),
                secret_access_key: "test-secret".to_owned(),
                region: "us-east-1".to_owned(),
                group: "oxploy-test".to_owned(),
                stream_prefix: None,
                endpoint: endpoint.map(str::to_owned),
            }),
            custom: None,
        }
    }

    #[test]
    fn cloudwatch_an_http_endpoint_is_refused() {
        // The plugin dials TLS to every endpoint, so a plain one could
        // never be reached: it is refused rather than saved to lose
        // every record.
        let refused = cloudwatch(Some("http://127.0.0.1:9999")).check();
        assert_eq!(
            refused,
            Err(Refused {
                field: "cloudwatch.endpoint",
                reason: "must be an https address, such as https://logs.us-east-1.amazonaws.com"
                    .to_owned()
            })
        );
    }

    #[test]
    fn cloudwatch_an_https_endpoint_is_a_bare_host_with_its_port_apart() {
        // The plugin dials `endpoint` as the host and takes the port
        // from `Port`: a host:port endpoint only makes it look up a
        // host named after both, and no request leaves.
        let drain = cloudwatch(Some("https://127.0.0.1:9999"));
        let generated = generate(&drain, "srv").expect("a generated config");
        assert!(generated.config.contains("endpoint          127.0.0.1\n"), "{}", generated.config);
        assert!(generated.config.contains("Port              9999"), "{}", generated.config);
        assert!(!generated.config.contains("127.0.0.1:9999"), "{}", generated.config);
    }

    #[test]
    fn cloudwatch_an_https_endpoint_without_a_port_names_no_port() {
        let drain = cloudwatch(Some("https://logs.example.test"));
        let generated = generate(&drain, "srv").expect("a generated config");
        assert!(
            generated.config.contains("endpoint          logs.example.test\n"),
            "{}",
            generated.config
        );
        assert!(
            !generated.config.split("[OUTPUT]").nth(1).unwrap_or_default().contains("Port"),
            "{}",
            generated.config
        );
        assert!(!generated.config.contains("tls               On"), "{}", generated.config);
        assert!(!generated.config.contains("tls.verify"), "{}", generated.config);
    }

    #[test]
    fn cloudwatch_a_loopback_https_endpoint_turns_verify_off() {
        let drain = cloudwatch(Some("https://127.0.0.1:9999"));
        let generated = generate(&drain, "srv").expect("a generated config");
        assert!(generated.config.contains("tls.verify_hostname Off"), "{}", generated.config);
    }
}
