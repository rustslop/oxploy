//! Container runtime options, validation, and allow-listed Docker run option
//! parsing (P04.S06: RUN-008, RUN-026, RUN-027, RUN-028, RUN-029, RUN-030, RUN-031).
//!
//! Pure domain logic with zero I/O. Every user-supplied option is parsed into
//! structured fields and validated against the target [`RuntimeTarget`]; raw
//! option strings never reach a shell.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::command::parse_command;
use crate::swarm::parse_memory_bytes;
use crate::types::RuntimeTarget;

/// Default OCI runtime name installed by Sysbox (RUN-030).
pub const SYSBOX_RUNTIME_NAME: &str = "sysbox-runc";

/// Default GPU device driver when GPU access is enabled without an explicit driver.
pub const DEFAULT_GPU_DRIVER: &str = "nvidia";

/// Validation error tied to a specific request/model field.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{field}: {message}")]
pub struct ContainerOptionError {
    /// API field name for RFC 9457 / 422 validation responses.
    pub field: &'static str,
    /// Human-readable reason.
    pub message: String,
}

impl ContainerOptionError {
    /// Construct a new field validation error.
    #[must_use]
    pub fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self { field, message: message.into() }
    }
}

/// Capabilities considered privileged because they allow host escape or kernel
/// tampering; adding any of these requires the explicit admin setting
/// `allow_privileged_container_options`.
const PRIVILEGED_CAPABILITIES: &[&str] = &[
    "ALL",
    "BPF",
    "CHECKPOINT_RESTORE",
    "DAC_READ_SEARCH",
    "MAC_ADMIN",
    "MAC_OVERRIDE",
    "NET_ADMIN",
    "PERFMON",
    "SYS_ADMIN",
    "SYS_BOOT",
    "SYS_MODULE",
    "SYS_PTRACE",
    "SYS_RAWIO",
];

// ---------------------------------------------------------------------------
// RUN-008: Swap, swappiness, cpuset, CPU shares
// ---------------------------------------------------------------------------

/// Parse a memory swap limit string into bytes.
///
/// Accepts `"-1"` (unlimited swap), `"0"` (unset/default), or any positive
/// value accepted by [`parse_memory_bytes`] (bare megabytes or `b`/`k`/`m`/`g`/`t`
/// suffixes).
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if the value is malformed or less than `-1`.
pub fn parse_memory_swap_bytes(raw: &str) -> Result<Option<i64>, ContainerOptionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "0" {
        return Ok(None);
    }
    if trimmed == "-1" {
        return Ok(Some(-1));
    }
    parse_memory_bytes(trimmed)
        .map(Some)
        .map_err(|msg| ContainerOptionError::new("limits_memory_swap", msg))
}

/// Validate `limits_memory_swappiness` (`0..=100`).
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if out of range.
pub fn validate_memory_swappiness(value: i32) -> Result<i32, ContainerOptionError> {
    if !(0..=100).contains(&value) {
        return Err(ContainerOptionError::new(
            "limits_memory_swappiness",
            format!("limits_memory_swappiness must be between 0 and 100 (got {value})"),
        ));
    }
    Ok(value)
}

/// Validate `limits_cpuset` (comma-separated CPU indices or `start-end` ranges,
/// e.g. `"0"`, `"0-3"`, `"0,2-3"`).
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if any segment is malformed or `start > end`.
pub fn validate_cpuset(raw: &str) -> Result<Option<String>, ContainerOptionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 256 {
        return Err(ContainerOptionError::new(
            "limits_cpuset",
            "limits_cpuset exceeds 256 characters",
        ));
    }
    for segment in trimmed.split(',') {
        let part = segment.trim();
        if part.is_empty() {
            return Err(ContainerOptionError::new(
                "limits_cpuset",
                format!("invalid limits_cpuset '{trimmed}': empty segment"),
            ));
        }
        if let Some((start_s, end_s)) = part.split_once('-') {
            let start = start_s.parse::<u32>().map_err(|_| {
                ContainerOptionError::new(
                    "limits_cpuset",
                    format!("invalid CPU index '{start_s}' in limits_cpuset '{trimmed}'"),
                )
            })?;
            let end = end_s.parse::<u32>().map_err(|_| {
                ContainerOptionError::new(
                    "limits_cpuset",
                    format!("invalid CPU index '{end_s}' in limits_cpuset '{trimmed}'"),
                )
            })?;
            if start > end {
                return Err(ContainerOptionError::new(
                    "limits_cpuset",
                    format!("invalid CPU range '{part}' in limits_cpuset: start > end"),
                ));
            }
        } else if part.parse::<u32>().is_err() {
            return Err(ContainerOptionError::new(
                "limits_cpuset",
                format!("invalid CPU index '{part}' in limits_cpuset '{trimmed}'"),
            ));
        }
    }
    Ok(Some(trimmed.to_owned()))
}

/// Validate `limits_cpu_shares` (`0` for default, or `2..=262144`).
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if outside `0` or `2..=262144`.
pub fn validate_cpu_shares(value: i32) -> Result<i32, ContainerOptionError> {
    if value != 0 && !(2..=262_144).contains(&value) {
        return Err(ContainerOptionError::new(
            "limits_cpu_shares",
            format!("limits_cpu_shares must be 0 (default) or between 2 and 262144 (got {value})"),
        ));
    }
    Ok(value)
}

// ---------------------------------------------------------------------------
// RUN-027: Custom labels
// ---------------------------------------------------------------------------

fn validate_label_key(field: &'static str, key: &str) -> Result<(), ContainerOptionError> {
    if key.is_empty() {
        return Err(ContainerOptionError::new(field, "label key cannot be empty"));
    }
    if key.len() > 256 {
        return Err(ContainerOptionError::new(
            field,
            format!("label key '{key}' exceeds 256 chars"),
        ));
    }
    if key.chars().any(|c| c.is_control() || c.is_whitespace() || c == '=') {
        return Err(ContainerOptionError::new(
            field,
            format!("label key '{key}' contains invalid whitespace, '=', or control characters"),
        ));
    }
    if key.starts_with("com.oxploy.") {
        return Err(ContainerOptionError::new(
            field,
            format!("label key '{key}' uses reserved prefix 'com.oxploy.'"),
        ));
    }
    Ok(())
}

/// Parse and validate `custom_labels` from either a JSON object (`{"k": "v"}`)
/// or a newline-separated `KEY=VALUE` string.
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if the shape is invalid, a value is not a
/// string, or any key is empty, malformed, or uses the reserved `com.oxploy.` prefix.
pub fn parse_custom_labels(
    val: &serde_json::Value,
) -> Result<BTreeMap<String, String>, ContainerOptionError> {
    let mut out = BTreeMap::new();
    match val {
        serde_json::Value::Null => Ok(out),
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                let key = k.trim();
                validate_label_key("custom_labels", key)?;
                let value = v.as_str().ok_or_else(|| {
                    ContainerOptionError::new(
                        "custom_labels",
                        format!("label '{key}' value must be a string"),
                    )
                })?;
                if value.contains('\0') {
                    return Err(ContainerOptionError::new(
                        "custom_labels",
                        format!("label '{key}' value cannot contain NUL bytes"),
                    ));
                }
                out.insert(key.to_owned(), value.to_owned());
            }
            Ok(out)
        }
        serde_json::Value::String(raw) => {
            for (idx, line) in raw.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let (k, v) = trimmed.split_once('=').ok_or_else(|| {
                    ContainerOptionError::new(
                        "custom_labels",
                        format!("line {} must be in KEY=VALUE format", idx + 1),
                    )
                })?;
                let key = k.trim();
                validate_label_key("custom_labels", key)?;
                if v.contains('\0') {
                    return Err(ContainerOptionError::new(
                        "custom_labels",
                        format!("label '{key}' value cannot contain NUL bytes"),
                    ));
                }
                out.insert(key.to_owned(), v.to_owned());
            }
            Ok(out)
        }
        _ => Err(ContainerOptionError::new(
            "custom_labels",
            "expected a JSON object of string labels or a newline-separated KEY=VALUE string",
        )),
    }
}

// ---------------------------------------------------------------------------
// RUN-028: Network aliases
// ---------------------------------------------------------------------------

fn is_valid_dns_alias(alias: &str) -> bool {
    if alias.is_empty() || alias.len() > 253 {
        return false;
    }
    for label in alias.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        let bytes = label.as_bytes();
        if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
            return false;
        }
        if !bytes.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_') {
            return false;
        }
    }
    true
}

/// Parse and validate `custom_network_aliases` from either a JSON array of
/// strings or a comma-separated string.
///
/// Deduplicates while preserving order.
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if any alias is not a valid DNS name/label.
pub fn parse_network_aliases(val: &serde_json::Value) -> Result<Vec<String>, ContainerOptionError> {
    let raw_items: Vec<String> = match val {
        serde_json::Value::Null => Vec::new(),
        serde_json::Value::Array(arr) => {
            let mut items = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| {
                    ContainerOptionError::new(
                        "custom_network_aliases",
                        "each network alias must be a string",
                    )
                })?;
                items.push(s.to_owned());
            }
            items
        }
        serde_json::Value::String(raw) => {
            raw.split(',').map(str::trim).filter(|s| !s.is_empty()).map(ToOwned::to_owned).collect()
        }
        _ => {
            return Err(ContainerOptionError::new(
                "custom_network_aliases",
                "expected a JSON array of alias strings or a comma-separated string",
            ));
        }
    };

    let mut out = Vec::with_capacity(raw_items.len());
    for raw in raw_items {
        let alias = raw.trim();
        if alias.is_empty() {
            continue;
        }
        if !is_valid_dns_alias(alias) {
            return Err(ContainerOptionError::new(
                "custom_network_aliases",
                format!(
                    "invalid network alias '{alias}': must be a valid DNS label/hostname (1-253 chars, alphanumeric, '-', '_', '.')"
                ),
            ));
        }
        if !out.iter().any(|existing| existing == alias) {
            out.push(alias.to_owned());
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// RUN-029: GPU access
// ---------------------------------------------------------------------------

/// Raw per-application GPU configuration inputs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuConfigInput {
    /// Whether GPU passthrough is enabled for the application.
    pub enabled: bool,
    /// Optional GPU driver (defaults to `"nvidia"` when enabled).
    pub driver: Option<String>,
    /// Optional GPU count: `"all"` or a positive integer string (e.g. `"1"`).
    pub count: Option<String>,
    /// Optional specific GPU device IDs (e.g. `["0", "1"]` or `["GPU-..."]`).
    pub device_ids: Vec<String>,
    /// Optional driver-specific `key=value` options (comma-separated).
    pub options: Option<String>,
}

/// Validated GPU count specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuCount {
    /// Request all GPUs on the host (`Count = -1` in Docker Engine API).
    All,
    /// Request an explicit positive number of GPUs.
    Exact(i64),
}

/// Validated per-application GPU passthrough specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedGpuConfig {
    /// Device driver name (e.g. `"nvidia"`).
    pub driver: String,
    /// Requested GPU count when `device_ids` is empty.
    pub count: Option<GpuCount>,
    /// Explicit GPU device IDs when selected instead of count.
    pub device_ids: Vec<String>,
    /// Parsed driver options.
    pub options: BTreeMap<String, String>,
}

/// Parse `gpu_device_ids` from a JSON array of strings or comma-separated string.
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if any device ID is invalid.
pub fn parse_gpu_device_ids(val: &serde_json::Value) -> Result<Vec<String>, ContainerOptionError> {
    let raw_items: Vec<String> = match val {
        serde_json::Value::Null => Vec::new(),
        serde_json::Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| {
                    ContainerOptionError::new(
                        "gpu_device_ids",
                        "each GPU device ID must be a string",
                    )
                })?;
                out.push(s.to_owned());
            }
            out
        }
        serde_json::Value::String(raw) => {
            raw.split(',').map(str::trim).filter(|s| !s.is_empty()).map(ToOwned::to_owned).collect()
        }
        _ => {
            return Err(ContainerOptionError::new(
                "gpu_device_ids",
                "expected a JSON array of device IDs or a comma-separated string",
            ));
        }
    };

    let mut out = Vec::with_capacity(raw_items.len());
    for raw in raw_items {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        if id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
        {
            return Err(ContainerOptionError::new(
                "gpu_device_ids",
                format!("invalid GPU device ID '{id}'"),
            ));
        }
        if !out.iter().any(|existing| existing == id) {
            out.push(id.to_owned());
        }
    }
    Ok(out)
}

/// Parse comma-separated `key=value` GPU driver options.
///
/// # Errors
///
/// Returns [`ContainerOptionError`] on malformed pairs.
pub fn parse_gpu_options(raw: &str) -> Result<BTreeMap<String, String>, ContainerOptionError> {
    let mut out = BTreeMap::new();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(out);
    }
    for entry in trimmed.split(',') {
        let pair = entry.trim();
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').ok_or_else(|| {
            ContainerOptionError::new(
                "gpu_options",
                format!("invalid gpu_options entry '{pair}': expected key=value"),
            )
        })?;
        let key = k.trim();
        let value = v.trim();
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(ContainerOptionError::new(
                "gpu_options",
                format!("invalid gpu_options key '{key}'"),
            ));
        }
        if value.contains('\0') {
            return Err(ContainerOptionError::new(
                "gpu_options",
                format!("gpu_options value for '{key}' cannot contain NUL bytes"),
            ));
        }
        out.insert(key.to_owned(), value.to_owned());
    }
    Ok(out)
}

/// Validate a per-application GPU configuration.
///
/// Returns `Ok(None)` when `enabled == false` (while still validating any
/// populated subfields so typos are caught on save).
///
/// # Errors
///
/// Returns [`ContainerOptionError`] when any field is invalid or conflicting.
pub fn validate_gpu_config(
    input: &GpuConfigInput,
) -> Result<Option<ValidatedGpuConfig>, ContainerOptionError> {
    let driver = match input.driver.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(d) => {
            if d.len() > 64
                || !d.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                return Err(ContainerOptionError::new(
                    "gpu_driver",
                    format!("invalid gpu_driver '{d}': expected alphanumeric, '-', '_', or '.'"),
                ));
            }
            d.to_owned()
        }
        None => DEFAULT_GPU_DRIVER.to_owned(),
    };

    let parsed_count = match input.count.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(c) if c.eq_ignore_ascii_case("all") => Some(GpuCount::All),
        Some(c) => {
            let n = c.parse::<i64>().ok().filter(|&v| (1..=1024).contains(&v)).ok_or_else(|| {
                ContainerOptionError::new(
                    "gpu_count",
                    format!("invalid gpu_count '{c}': expected 'all' or an integer between 1 and 1024"),
                )
            })?;
            Some(GpuCount::Exact(n))
        }
        None => None,
    };

    for id in &input.device_ids {
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
        {
            return Err(ContainerOptionError::new(
                "gpu_device_ids",
                format!("invalid GPU device ID '{id}'"),
            ));
        }
    }

    if !input.device_ids.is_empty() && parsed_count.is_some() {
        return Err(ContainerOptionError::new(
            "gpu_device_ids",
            "gpu_device_ids and gpu_count cannot both be set at the same time",
        ));
    }

    let options = match input.options.as_deref() {
        Some(raw) => parse_gpu_options(raw)?,
        None => BTreeMap::new(),
    };

    if !input.enabled {
        return Ok(None);
    }

    let effective_count = if input.device_ids.is_empty() {
        Some(parsed_count.unwrap_or(GpuCount::All))
    } else {
        None
    };

    Ok(Some(ValidatedGpuConfig {
        driver,
        count: effective_count,
        device_ids: input.device_ids.clone(),
        options,
    }))
}

// ---------------------------------------------------------------------------
// RUN-030: Container runtime (Sysbox / custom OCI runtime)
// ---------------------------------------------------------------------------

/// Validate an OCI runtime name (e.g. `runc`, `sysbox-runc`, `nvidia`).
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if the runtime name is malformed.
pub fn validate_container_runtime(raw: &str) -> Result<Option<String>, ContainerOptionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() > 64
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(ContainerOptionError::new(
            "container_runtime",
            format!(
                "invalid container_runtime '{trimmed}': expected 1-64 alphanumeric, '-', '_', or '.' characters"
            ),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

// ---------------------------------------------------------------------------
// RUN-031: Stable container names
// ---------------------------------------------------------------------------

/// Validate an explicit stable Docker container name (`[a-zA-Z0-9][a-zA-Z0-9_.-]{0,62}`).
///
/// # Errors
///
/// Returns [`ContainerOptionError`] if the container name is invalid.
pub fn validate_custom_container_name(raw: &str) -> Result<Option<String>, ContainerOptionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() > 63
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return Err(ContainerOptionError::new(
            "custom_container_name",
            format!(
                "invalid custom_container_name '{trimmed}': must start with an alphanumeric character and contain only letters, digits, '_', '.', or '-' (max 63 chars)"
            ),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

// ---------------------------------------------------------------------------
// RUN-026: Allow-listed custom Docker run options parser
// ---------------------------------------------------------------------------

/// A parsed `--device host:container[:permissions]` mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedDeviceMapping {
    /// Host device path (absolute).
    pub path_on_host: String,
    /// Container device path (absolute).
    pub path_in_container: String,
    /// Cgroup permissions (e.g. `"rwm"`).
    pub cgroup_permissions: String,
}

/// A parsed `--ulimit name=soft[:hard]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedUlimit {
    /// Limit name (e.g. `"nofile"`, `"nproc"`).
    pub name: String,
    /// Soft limit.
    pub soft: i64,
    /// Hard limit.
    pub hard: i64,
}

/// Structured representation of allow-listed Docker run options.
///
/// Produced exclusively by [`parse_custom_docker_run_options`]. Raw option
/// strings are never passed to a shell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedDockerRunOptions {
    /// `--init`
    pub init: Option<bool>,
    /// `--read-only`
    pub read_only: Option<bool>,
    /// `-t` / `--tty`
    pub tty: Option<bool>,
    /// `-i` / `--interactive`
    pub open_stdin: Option<bool>,
    /// `-u` / `--user`
    pub user: Option<String>,
    /// `-w` / `--workdir`
    pub workdir: Option<String>,
    /// `-h` / `--hostname`
    pub hostname: Option<String>,
    /// `--stop-signal`
    pub stop_signal: Option<String>,
    /// `--add-host host:ip` entries.
    pub extra_hosts: Vec<(String, String)>,
    /// `--dns` nameserver IP addresses.
    pub dns: Vec<String>,
    /// `--dns-search` domains.
    pub dns_search: Vec<String>,
    /// `--dns-opt` / `--dns-option` options.
    pub dns_options: Vec<String>,
    /// `--group-add` additional groups.
    pub group_add: Vec<String>,
    /// `--cap-add` kernel capabilities.
    pub cap_add: Vec<String>,
    /// `--cap-drop` kernel capabilities.
    pub cap_drop: Vec<String>,
    /// `--sysctl key=value` parameters.
    pub sysctls: BTreeMap<String, String>,
    /// `--security-opt` values.
    pub security_opt: Vec<String>,
    /// `-l` / `--label key=value` entries.
    pub labels: BTreeMap<String, String>,
    /// `--ulimit name=soft[:hard]` entries.
    pub ulimits: Vec<ParsedUlimit>,
    /// `--tmpfs /path[:opts]` entries.
    pub tmpfs: Vec<(String, String)>,
    /// `--oom-score-adj` (`-1000..=1000`).
    pub oom_score_adj: Option<i64>,
    /// `--pids-limit` (`>= -1`).
    pub pids_limit: Option<i64>,
    /// `--shm-size` in bytes (Standalone-only).
    pub shm_size: Option<i64>,
    /// `--ipc` mode (Standalone-only).
    pub ipc_mode: Option<String>,
    /// `--pid` mode (Standalone-only).
    pub pid_mode: Option<String>,
    /// `--uts` mode (Standalone-only).
    pub uts_mode: Option<String>,
    /// `--network` / `--net` mode (Standalone-only).
    pub network_mode: Option<String>,
    /// `--oom-kill-disable` (Standalone-only).
    pub oom_kill_disable: Option<bool>,
    /// `--privileged` (Standalone-only, admin-gated).
    pub privileged: Option<bool>,
    /// `--device` host device mappings (Standalone-only, admin-gated).
    pub devices: Vec<ParsedDeviceMapping>,
    /// `--runtime` OCI runtime override (Standalone-only).
    pub runtime: Option<String>,
    /// `--memory-swap` in bytes (Standalone-only).
    pub memory_swap: Option<i64>,
    /// `--memory-swappiness` `0..=100` (Standalone-only).
    pub memory_swappiness: Option<i64>,
    /// `--cpuset-cpus` (Standalone-only).
    pub cpuset_cpus: Option<String>,
    /// `--cpu-shares` (Standalone-only).
    pub cpu_shares: Option<i64>,
    /// Options parsed that cannot apply on Docker Swarm.
    pub swarm_incompatible: Vec<String>,
}

fn parse_bool_flag_value(flag: &str, inline: Option<&str>) -> Result<bool, ContainerOptionError> {
    match inline {
        None | Some("true" | "1") => Ok(true),
        Some("false" | "0") => Ok(false),
        Some(other) => Err(ContainerOptionError::new(
            "custom_docker_run_options",
            format!("invalid boolean value '{other}' for '{flag}': expected true or false"),
        )),
    }
}

fn require_flag_value<'a>(
    flag: &str,
    inline: Option<&'a str>,
    tokens: &'a [String],
    idx: &mut usize,
) -> Result<&'a str, ContainerOptionError> {
    if let Some(v) = inline {
        if v.is_empty() {
            return Err(ContainerOptionError::new(
                "custom_docker_run_options",
                format!("option '{flag}' requires a non-empty value"),
            ));
        }
        return Ok(v);
    }
    if *idx + 1 >= tokens.len() {
        return Err(ContainerOptionError::new(
            "custom_docker_run_options",
            format!("option '{flag}' requires a value"),
        ));
    }
    *idx += 1;
    let v = tokens[*idx].as_str();
    if v.is_empty() {
        return Err(ContainerOptionError::new(
            "custom_docker_run_options",
            format!("option '{flag}' requires a non-empty value"),
        ));
    }
    Ok(v)
}

fn require_privileged(
    allow_privileged: bool,
    option_desc: &str,
) -> Result<(), ContainerOptionError> {
    if !allow_privileged {
        return Err(ContainerOptionError::new(
            "custom_docker_run_options",
            format!(
                "'{option_desc}' is disallowed unless the admin setting 'allow_privileged_container_options' is enabled"
            ),
        ));
    }
    Ok(())
}

fn is_privileged_security_opt(opt: &str) -> bool {
    let lower = opt.to_ascii_lowercase();
    lower == "seccomp=unconfined"
        || lower == "seccomp:unconfined"
        || lower == "apparmor=unconfined"
        || lower == "apparmor:unconfined"
        || lower == "label=disable"
        || lower == "label:disable"
}

/// Extract `no-new-privileges` boolean from a `--security-opt` string if it is
/// a `no-new-privileges` directive; returns `None` for other security-opts.
#[must_use]
pub fn parse_no_new_privileges_opt(opt: &str) -> Option<bool> {
    let lower = opt.to_ascii_lowercase();
    match lower.as_str() {
        "no-new-privileges" | "no-new-privileges=true" | "no-new-privileges:true" => Some(true),
        "no-new-privileges=false" | "no-new-privileges:false" => Some(false),
        _ => None,
    }
}

fn parse_device_mapping(raw: &str) -> Result<ParsedDeviceMapping, ContainerOptionError> {
    let parts: Vec<&str> = raw.split(':').collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(ContainerOptionError::new(
            "custom_docker_run_options",
            format!("invalid --device '{raw}': expected /host/path[:/container/path[:rwm]]"),
        ));
    }
    let host = parts[0];
    let container = if parts.len() >= 2 && !parts[1].is_empty() { parts[1] } else { host };
    let perms = if parts.len() == 3 && !parts[2].is_empty() { parts[2] } else { "rwm" };

    for (label, path) in [("host", host), ("container", container)] {
        if !path.starts_with('/') || path.contains("..") || path.chars().any(char::is_control) {
            return Err(ContainerOptionError::new(
                "custom_docker_run_options",
                format!(
                    "invalid --device {label} path '{path}': must be an absolute path without '..'"
                ),
            ));
        }
    }
    if perms.len() > 3 || !perms.bytes().all(|b| matches!(b, b'r' | b'w' | b'm')) {
        return Err(ContainerOptionError::new(
            "custom_docker_run_options",
            format!("invalid --device permissions '{perms}': allowed letters are r, w, m"),
        ));
    }
    Ok(ParsedDeviceMapping {
        path_on_host: host.to_owned(),
        path_in_container: container.to_owned(),
        cgroup_permissions: perms.to_owned(),
    })
}

fn parse_ulimit_arg(raw: &str) -> Result<ParsedUlimit, ContainerOptionError> {
    let (name, limits) = raw.split_once('=').ok_or_else(|| {
        ContainerOptionError::new(
            "custom_docker_run_options",
            format!("invalid --ulimit '{raw}': expected name=soft[:hard]"),
        )
    })?;
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(ContainerOptionError::new(
            "custom_docker_run_options",
            format!("invalid --ulimit name '{name}'"),
        ));
    }
    let (soft_s, hard_s) = match limits.split_once(':') {
        Some((s, h)) => (s, h),
        None => (limits, limits),
    };
    let soft = soft_s.parse::<i64>().map_err(|_| {
        ContainerOptionError::new(
            "custom_docker_run_options",
            format!("invalid --ulimit soft limit '{soft_s}' in '{raw}'"),
        )
    })?;
    let hard = hard_s.parse::<i64>().map_err(|_| {
        ContainerOptionError::new(
            "custom_docker_run_options",
            format!("invalid --ulimit hard limit '{hard_s}' in '{raw}'"),
        )
    })?;
    if soft < -1 || hard < -1 || (hard != -1 && soft > hard) {
        return Err(ContainerOptionError::new(
            "custom_docker_run_options",
            format!(
                "invalid --ulimit range in '{raw}': require soft <= hard (or -1 for unlimited)"
            ),
        ));
    }
    Ok(ParsedUlimit { name: name.to_owned(), soft, hard })
}

/// Parse `custom_docker_run_options` using POSIX shell-word tokenization and a
/// strict flag allow-list.
///
/// Privileged flags (such as `--privileged`, `--device`, `--pid=host`,
/// `--ipc=host`, `--uts=host`, `--network=host`, unconfined `--security-opt`,
/// and privileged `--cap-add` values) are rejected unless `allow_privileged` is
/// `true`.
///
/// # Errors
///
/// Returns [`ContainerOptionError`] on unbalanced quotes, disallowed/unknown
/// flags, malformed flag values, or privileged options when `allow_privileged`
/// is `false`.
#[allow(clippy::too_many_lines)]
pub fn parse_custom_docker_run_options(
    raw: &str,
    allow_privileged: bool,
) -> Result<ParsedDockerRunOptions, ContainerOptionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(ParsedDockerRunOptions::default());
    }

    let tokens = parse_command(trimmed).map_err(|e| {
        ContainerOptionError::new(
            "custom_docker_run_options",
            format!("invalid option quoting: {e}"),
        )
    })?;

    let mut out = ParsedDockerRunOptions::default();
    let mut idx = 0usize;
    while idx < tokens.len() {
        let token = tokens[idx].as_str();
        if !token.starts_with('-') || token == "-" || token == "--" {
            return Err(ContainerOptionError::new(
                "custom_docker_run_options",
                format!(
                    "unexpected positional argument '{token}': only allow-listed Docker flags are accepted"
                ),
            ));
        }

        let (flag, inline) = match token.split_once('=') {
            Some((f, v)) => (f, Some(v)),
            None => (token, None),
        };

        match flag {
            "--init" => {
                out.init = Some(parse_bool_flag_value(flag, inline)?);
            }
            "--read-only" => {
                out.read_only = Some(parse_bool_flag_value(flag, inline)?);
            }
            "-t" | "--tty" => {
                out.tty = Some(parse_bool_flag_value(flag, inline)?);
            }
            "-i" | "--interactive" => {
                out.open_stdin = Some(parse_bool_flag_value(flag, inline)?);
            }
            "-u" | "--user" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val.chars().any(char::is_control) {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        "invalid --user value: contains control characters",
                    ));
                }
                out.user = Some(val.to_owned());
            }
            "-w" | "--workdir" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if !val.starts_with('/') || val.chars().any(char::is_control) {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --workdir '{val}': must be an absolute path"),
                    ));
                }
                out.workdir = Some(val.to_owned());
            }
            "-h" | "--hostname" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if !is_valid_dns_alias(val) {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --hostname '{val}'"),
                    ));
                }
                out.hostname = Some(val.to_owned());
            }
            "--stop-signal" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val.len() > 32
                    || !val.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-')
                {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --stop-signal '{val}'"),
                    ));
                }
                out.stop_signal = Some(val.to_owned());
            }
            "--add-host" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let (host, ip) = val.split_once(':').ok_or_else(|| {
                    ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --add-host '{val}': expected hostname:ip"),
                    )
                })?;
                if !is_valid_dns_alias(host) {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid hostname '{host}' in --add-host '{val}'"),
                    ));
                }
                if ip != "host-gateway" && ip.parse::<IpAddr>().is_err() {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!(
                            "invalid IP '{ip}' in --add-host '{val}': expected IP address or 'host-gateway'"
                        ),
                    ));
                }
                out.extra_hosts.push((host.to_owned(), ip.to_owned()));
            }
            "--dns" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val.parse::<IpAddr>().is_err() {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --dns '{val}': expected an IP address"),
                    ));
                }
                out.dns.push(val.to_owned());
            }
            "--dns-search" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val != "." && !is_valid_dns_alias(val) {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --dns-search '{val}'"),
                    ));
                }
                out.dns_search.push(val.to_owned());
            }
            "--dns-opt" | "--dns-option" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val.chars().any(|c| c.is_control() || c.is_whitespace()) {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid {flag} '{val}'"),
                    ));
                }
                out.dns_options.push(val.to_owned());
            }
            "--group-add" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val.len() > 64
                    || !val.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --group-add '{val}'"),
                    ));
                }
                out.group_add.push(val.to_owned());
            }
            "--cap-add" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let cap = val.to_ascii_uppercase();
                let normalized = cap.strip_prefix("CAP_").unwrap_or(&cap);
                if normalized.is_empty()
                    || !normalized
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --cap-add capability '{val}'"),
                    ));
                }
                if PRIVILEGED_CAPABILITIES.contains(&normalized) {
                    require_privileged(allow_privileged, &format!("--cap-add={normalized}"))?;
                }
                out.cap_add.push(normalized.to_owned());
            }
            "--cap-drop" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let cap = val.to_ascii_uppercase();
                let normalized = cap.strip_prefix("CAP_").unwrap_or(&cap);
                if normalized.is_empty()
                    || !normalized
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --cap-drop capability '{val}'"),
                    ));
                }
                out.cap_drop.push(normalized.to_owned());
            }
            "--sysctl" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let (k, v) = val.split_once('=').ok_or_else(|| {
                    ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --sysctl '{val}': expected key=value"),
                    )
                })?;
                if k.is_empty()
                    || !k.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/')
                    })
                    || v.is_empty()
                    || v.chars().any(char::is_control)
                {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --sysctl '{val}'"),
                    ));
                }
                out.sysctls.insert(k.to_owned(), v.to_owned());
            }
            "--security-opt" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val.chars().any(|c| c.is_control() || c.is_whitespace()) {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --security-opt '{val}'"),
                    ));
                }
                if is_privileged_security_opt(val) {
                    require_privileged(allow_privileged, &format!("--security-opt={val}"))?;
                }
                if parse_no_new_privileges_opt(val).is_none() {
                    out.swarm_incompatible.push(format!("--security-opt={val}"));
                }
                out.security_opt.push(val.to_owned());
            }
            "-l" | "--label" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let (k, v) = val.split_once('=').ok_or_else(|| {
                    ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid {flag} '{val}': expected KEY=VALUE"),
                    )
                })?;
                validate_label_key("custom_docker_run_options", k)?;
                if v.contains('\0') {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("label '{k}' value cannot contain NUL bytes"),
                    ));
                }
                out.labels.insert(k.to_owned(), v.to_owned());
            }
            "--ulimit" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                out.ulimits.push(parse_ulimit_arg(val)?);
            }
            "--tmpfs" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let (target, opts) = match val.split_once(':') {
                    Some((t, o)) => (t, o),
                    None => (val, ""),
                };
                if !target.starts_with('/')
                    || target.contains("..")
                    || target.chars().any(char::is_control)
                    || opts.chars().any(char::is_control)
                {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!(
                            "invalid --tmpfs '{val}': target must be an absolute path without '..'"
                        ),
                    ));
                }
                out.tmpfs.push((target.to_owned(), opts.to_owned()));
            }
            "--oom-score-adj" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let score = val.parse::<i64>().ok().filter(|&v| (-1000..=1000).contains(&v)).ok_or_else(|| {
                    ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --oom-score-adj '{val}': expected integer between -1000 and 1000"),
                    )
                })?;
                out.oom_score_adj = Some(score);
            }
            "--pids-limit" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let limit = val.parse::<i64>().ok().filter(|&v| v >= -1).ok_or_else(|| {
                    ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --pids-limit '{val}': expected integer >= -1"),
                    )
                })?;
                out.pids_limit = Some(limit);
            }
            "--shm-size" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let bytes = parse_memory_bytes(val).map_err(|msg| {
                    ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --shm-size '{val}': {msg}"),
                    )
                })?;
                out.shm_size = Some(bytes);
                out.swarm_incompatible.push("--shm-size".to_owned());
            }
            "--ipc" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                match val {
                    "none" | "private" | "shareable" => {}
                    "host" => require_privileged(allow_privileged, "--ipc=host")?,
                    _ => {
                        return Err(ContainerOptionError::new(
                            "custom_docker_run_options",
                            format!(
                                "invalid --ipc '{val}': expected none, private, shareable, or host"
                            ),
                        ));
                    }
                }
                out.ipc_mode = Some(val.to_owned());
                out.swarm_incompatible.push("--ipc".to_owned());
            }
            "--pid" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val != "host" {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --pid '{val}': only 'host' is supported"),
                    ));
                }
                require_privileged(allow_privileged, "--pid=host")?;
                out.pid_mode = Some(val.to_owned());
                out.swarm_incompatible.push("--pid".to_owned());
            }
            "--uts" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                if val != "host" {
                    return Err(ContainerOptionError::new(
                        "custom_docker_run_options",
                        format!("invalid --uts '{val}': only 'host' is supported"),
                    ));
                }
                require_privileged(allow_privileged, "--uts=host")?;
                out.uts_mode = Some(val.to_owned());
                out.swarm_incompatible.push("--uts".to_owned());
            }
            "--network" | "--net" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                match val {
                    "bridge" | "none" => {}
                    "host" => require_privileged(allow_privileged, &format!("{flag}=host"))?,
                    _ => {
                        return Err(ContainerOptionError::new(
                            "custom_docker_run_options",
                            format!(
                                "invalid {flag} '{val}': use network_id for managed networks; allowed modes here are bridge, none, host"
                            ),
                        ));
                    }
                }
                out.network_mode = Some(val.to_owned());
                out.swarm_incompatible.push(flag.to_owned());
            }
            "--oom-kill-disable" => {
                out.oom_kill_disable = Some(parse_bool_flag_value(flag, inline)?);
                out.swarm_incompatible.push("--oom-kill-disable".to_owned());
            }
            "--privileged" => {
                let enabled = parse_bool_flag_value(flag, inline)?;
                if enabled {
                    require_privileged(allow_privileged, "--privileged")?;
                }
                out.privileged = Some(enabled);
                if enabled {
                    out.swarm_incompatible.push("--privileged".to_owned());
                }
            }
            "--device" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                require_privileged(allow_privileged, "--device")?;
                out.devices.push(parse_device_mapping(val)?);
                out.swarm_incompatible.push("--device".to_owned());
            }
            "--runtime" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let valid = validate_container_runtime(val).map_err(|e| {
                    ContainerOptionError::new("custom_docker_run_options", e.message)
                })?;
                out.runtime = valid;
                out.swarm_incompatible.push("--runtime".to_owned());
            }
            "--memory-swap" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let parsed = parse_memory_swap_bytes(val).map_err(|e| {
                    ContainerOptionError::new("custom_docker_run_options", e.message)
                })?;
                out.memory_swap = parsed;
                out.swarm_incompatible.push("--memory-swap".to_owned());
            }
            "--memory-swappiness" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let parsed = val
                    .parse::<i32>()
                    .map_err(|_| {
                        ContainerOptionError::new(
                            "custom_docker_run_options",
                            format!("invalid --memory-swappiness '{val}': expected integer 0-100"),
                        )
                    })
                    .and_then(|v| {
                        validate_memory_swappiness(v).map_err(|e| {
                            ContainerOptionError::new("custom_docker_run_options", e.message)
                        })
                    })?;
                out.memory_swappiness = Some(i64::from(parsed));
                out.swarm_incompatible.push("--memory-swappiness".to_owned());
            }
            "--cpuset-cpus" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let parsed = validate_cpuset(val).map_err(|e| {
                    ContainerOptionError::new("custom_docker_run_options", e.message)
                })?;
                out.cpuset_cpus = parsed;
                out.swarm_incompatible.push("--cpuset-cpus".to_owned());
            }
            "--cpu-shares" => {
                let val = require_flag_value(flag, inline, &tokens, &mut idx)?;
                let parsed = val
                    .parse::<i32>()
                    .map_err(|_| {
                        ContainerOptionError::new(
                            "custom_docker_run_options",
                            format!("invalid --cpu-shares '{val}': expected integer 2-262144"),
                        )
                    })
                    .and_then(|v| {
                        validate_cpu_shares(v).map_err(|e| {
                            ContainerOptionError::new("custom_docker_run_options", e.message)
                        })
                    })?;
                out.cpu_shares = (parsed > 0).then_some(i64::from(parsed));
                out.swarm_incompatible.push("--cpu-shares".to_owned());
            }
            other => {
                return Err(ContainerOptionError::new(
                    "custom_docker_run_options",
                    format!("option '{other}' is not in the Docker run options allow-list"),
                ));
            }
        }

        idx += 1;
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// Whole-application container option bundle + RuntimeTarget compatibility check
// ---------------------------------------------------------------------------

/// All container option columns stored on an application, ready for runtime
/// compatibility validation.
#[derive(Debug, Clone, Default)]
pub struct AppContainerOptions<'a> {
    /// `limits_memory_swap` column.
    pub limits_memory_swap: Option<&'a str>,
    /// `limits_memory_swappiness` column.
    pub limits_memory_swappiness: Option<i32>,
    /// `limits_cpuset` column.
    pub limits_cpuset: Option<&'a str>,
    /// `limits_cpu_shares` column.
    pub limits_cpu_shares: Option<i32>,
    /// `custom_docker_run_options` column.
    pub custom_docker_run_options: Option<&'a str>,
    /// `custom_labels` column.
    pub custom_labels: Option<&'a serde_json::Value>,
    /// `custom_network_aliases` column.
    pub custom_network_aliases: Option<&'a serde_json::Value>,
    /// `gpu_enabled` column.
    pub gpu_enabled: bool,
    /// `gpu_driver` column.
    pub gpu_driver: Option<&'a str>,
    /// `gpu_count` column.
    pub gpu_count: Option<&'a str>,
    /// `gpu_device_ids` column.
    pub gpu_device_ids: Option<&'a serde_json::Value>,
    /// `gpu_options` column.
    pub gpu_options: Option<&'a str>,
    /// `container_runtime` column.
    pub container_runtime: Option<&'a str>,
    /// `is_consistent_container_name_enabled` column.
    pub is_consistent_container_name_enabled: bool,
    /// `custom_container_name` column.
    pub custom_container_name: Option<&'a str>,
}

/// Validated, parsed container options ready to apply to Swarm or Standalone specs.
#[derive(Debug, Clone, Default)]
pub struct ValidatedContainerOptions {
    /// Memory + swap limit in bytes (`-1` = unlimited).
    pub memory_swap: Option<i64>,
    /// Swappiness `0..=100`.
    pub memory_swappiness: Option<i64>,
    /// CPU set string.
    pub cpuset_cpus: Option<String>,
    /// CPU shares (`2..=262144`).
    pub cpu_shares: Option<i64>,
    /// Parsed allow-listed Docker run options.
    pub run_options: ParsedDockerRunOptions,
    /// Validated custom labels.
    pub custom_labels: BTreeMap<String, String>,
    /// Validated custom network aliases.
    pub custom_network_aliases: Vec<String>,
    /// Validated GPU config when `gpu_enabled == true`.
    pub gpu: Option<ValidatedGpuConfig>,
    /// Validated OCI container runtime override (e.g. `sysbox-runc`).
    pub container_runtime: Option<String>,
    /// Stable container naming enabled.
    pub is_consistent_container_name_enabled: bool,
    /// Optional explicit container name.
    pub custom_container_name: Option<String>,
}

/// Validate all application container options and enforce [`RuntimeTarget`]
/// compatibility.
///
/// Options that Docker Swarm cannot represent return field-level errors with a
/// clear reason so the API responds `422` instead of silently dropping them.
///
/// # Errors
///
/// Returns every validation or runtime-incompatibility error found.
pub fn validate_container_options_for_runtime(
    runtime: RuntimeTarget,
    opts: &AppContainerOptions<'_>,
    allow_privileged: bool,
) -> Result<ValidatedContainerOptions, Vec<ContainerOptionError>> {
    let mut errors = Vec::new();

    let memory_swap = opts.limits_memory_swap.and_then(|raw| match parse_memory_swap_bytes(raw) {
        Ok(v) => v,
        Err(e) => {
            errors.push(e);
            None
        }
    });

    let memory_swappiness =
        opts.limits_memory_swappiness.and_then(|v| match validate_memory_swappiness(v) {
            Ok(valid) => Some(i64::from(valid)),
            Err(e) => {
                errors.push(e);
                None
            }
        });

    let cpuset_cpus = opts.limits_cpuset.and_then(|raw| match validate_cpuset(raw) {
        Ok(v) => v,
        Err(e) => {
            errors.push(e);
            None
        }
    });

    let cpu_shares = opts.limits_cpu_shares.and_then(|v| match validate_cpu_shares(v) {
        Ok(0) => None,
        Ok(valid) => Some(i64::from(valid)),
        Err(e) => {
            errors.push(e);
            None
        }
    });

    let run_options =
        opts.custom_docker_run_options.map_or_else(ParsedDockerRunOptions::default, |raw| {
            match parse_custom_docker_run_options(raw, allow_privileged) {
                Ok(parsed) => parsed,
                Err(e) => {
                    errors.push(e);
                    ParsedDockerRunOptions::default()
                }
            }
        });

    let custom_labels =
        opts.custom_labels.map_or_else(BTreeMap::new, |val| match parse_custom_labels(val) {
            Ok(m) => m,
            Err(e) => {
                errors.push(e);
                BTreeMap::new()
            }
        });

    let custom_network_aliases =
        opts.custom_network_aliases.map_or_else(Vec::new, |val| match parse_network_aliases(val) {
            Ok(list) => list,
            Err(e) => {
                errors.push(e);
                Vec::new()
            }
        });

    let gpu_device_ids =
        opts.gpu_device_ids.map_or_else(Vec::new, |val| match parse_gpu_device_ids(val) {
            Ok(ids) => ids,
            Err(e) => {
                errors.push(e);
                Vec::new()
            }
        });

    let gpu_input = GpuConfigInput {
        enabled: opts.gpu_enabled,
        driver: opts.gpu_driver.map(ToOwned::to_owned),
        count: opts.gpu_count.map(ToOwned::to_owned),
        device_ids: gpu_device_ids,
        options: opts.gpu_options.map(ToOwned::to_owned),
    };
    let gpu = match validate_gpu_config(&gpu_input) {
        Ok(g) => g,
        Err(e) => {
            errors.push(e);
            None
        }
    };

    let container_runtime =
        opts.container_runtime.and_then(|raw| match validate_container_runtime(raw) {
            Ok(r) => r,
            Err(e) => {
                errors.push(e);
                None
            }
        });

    let custom_container_name =
        opts.custom_container_name.and_then(|raw| match validate_custom_container_name(raw) {
            Ok(n) => n,
            Err(e) => {
                errors.push(e);
                None
            }
        });

    // Enforce Swarm runtime incompatibilities with clear 422 reasons.
    if runtime == RuntimeTarget::Swarm {
        if memory_swap.is_some() {
            errors.push(ContainerOptionError::new(
                "limits_memory_swap",
                "limits_memory_swap is not supported on Docker Swarm; switch the target server to standalone runtime",
            ));
        }
        if memory_swappiness.is_some() {
            errors.push(ContainerOptionError::new(
                "limits_memory_swappiness",
                "limits_memory_swappiness is not supported on Docker Swarm; switch the target server to standalone runtime",
            ));
        }
        if cpuset_cpus.is_some() {
            errors.push(ContainerOptionError::new(
                "limits_cpuset",
                "limits_cpuset is not supported on Docker Swarm; switch the target server to standalone runtime",
            ));
        }
        if cpu_shares.is_some() {
            errors.push(ContainerOptionError::new(
                "limits_cpu_shares",
                "limits_cpu_shares is not supported on Docker Swarm; switch the target server to standalone runtime",
            ));
        }
        if !run_options.swarm_incompatible.is_empty() {
            let mut flags = run_options.swarm_incompatible.clone();
            flags.sort();
            flags.dedup();
            errors.push(ContainerOptionError::new(
                "custom_docker_run_options",
                format!(
                    "options [{}] are not supported on Docker Swarm; switch the target server to standalone runtime",
                    flags.join(", ")
                ),
            ));
        }
        if let Some(ref rt) = container_runtime {
            errors.push(ContainerOptionError::new(
                "container_runtime",
                format!(
                    "container_runtime '{rt}' cannot be overridden per service on Docker Swarm; switch the target server to standalone runtime"
                ),
            ));
        }
        if opts.is_consistent_container_name_enabled || custom_container_name.is_some() {
            errors.push(ContainerOptionError::new(
                "is_consistent_container_name_enabled",
                "consistent container names are not supported on Docker Swarm because Swarm names task containers <service>.<slot>.<task_id>; switch the target server to standalone runtime",
            ));
        }
        if let Some(ref g) = gpu {
            if !g.driver.eq_ignore_ascii_case(DEFAULT_GPU_DRIVER) {
                errors.push(ContainerOptionError::new(
                    "gpu_driver",
                    format!(
                        "gpu_driver '{}' is not supported on Docker Swarm (only 'nvidia' generic resources are supported on Swarm); switch to standalone runtime",
                        g.driver
                    ),
                ));
            }
            if !g.options.is_empty() {
                errors.push(ContainerOptionError::new(
                    "gpu_options",
                    "gpu_options is not supported on Docker Swarm generic resources; switch to standalone runtime",
                ));
            }
            if g.device_ids.is_empty() && matches!(g.count, None | Some(GpuCount::All)) {
                errors.push(ContainerOptionError::new(
                    "gpu_count",
                    "gpu_count='all' is not supported on Docker Swarm; specify a numeric gpu_count (e.g. '1') or gpu_device_ids for Swarm generic resources, or switch to standalone runtime",
                ));
            }
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    Ok(ValidatedContainerOptions {
        memory_swap,
        memory_swappiness,
        cpuset_cpus,
        cpu_shares,
        run_options,
        custom_labels,
        custom_network_aliases,
        gpu,
        container_runtime,
        is_consistent_container_name_enabled: opts.is_consistent_container_name_enabled,
        custom_container_name,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::types::RuntimeTarget;

    fn base() -> AppContainerOptions<'static> {
        AppContainerOptions {
            limits_memory_swap: None,
            limits_memory_swappiness: None,
            limits_cpuset: None,
            limits_cpu_shares: None,
            custom_docker_run_options: None,
            custom_labels: None,
            custom_network_aliases: None,
            gpu_enabled: false,
            gpu_driver: None,
            gpu_count: None,
            gpu_device_ids: None,
            gpu_options: None,
            container_runtime: None,
            is_consistent_container_name_enabled: false,
            custom_container_name: None,
        }
    }

    #[test]
    fn allow_listed_flags_parse_to_structured_options() {
        let parsed = parse_custom_docker_run_options(
            "--read-only --user 1000:1000 -w /app -h myhost --label team=platform --tmpfs /tmp:size=64m --pids-limit 128 --ulimit nofile=1024:2048",
            false,
        )
        .unwrap();
        assert_eq!(parsed.read_only, Some(true));
        assert_eq!(parsed.user.as_deref(), Some("1000:1000"));
        assert_eq!(parsed.workdir.as_deref(), Some("/app"));
        assert_eq!(parsed.hostname.as_deref(), Some("myhost"));
        assert_eq!(parsed.labels.get("team").map(String::as_str), Some("platform"));
        assert_eq!(parsed.tmpfs.len(), 1);
        assert_eq!(parsed.pids_limit, Some(128));
        assert_eq!(parsed.ulimits.len(), 1);
    }

    #[test]
    fn unknown_flags_and_positional_args_are_rejected() {
        for bad in ["--publish 80:80", "--rm", "sleep 1", "--unknown-flag", "-p 80:80"] {
            assert!(parse_custom_docker_run_options(bad, true).is_err(), "{bad}");
        }
    }

    #[test]
    fn privileged_flag_needs_the_admin_setting() {
        assert!(parse_custom_docker_run_options("--privileged", false).is_err());
        let allowed = parse_custom_docker_run_options("--privileged", true).unwrap();
        assert_eq!(allowed.privileged, Some(true));
        assert!(parse_custom_docker_run_options("--cap-add SYS_ADMIN", false).is_err());
        assert!(parse_custom_docker_run_options("--cap-add SYS_ADMIN", true).is_ok());
    }

    #[test]
    fn swarm_rejects_standalone_only_options_with_a_reason() {
        let mut opts = base();
        opts.limits_cpuset = Some("0-1");
        let errors =
            validate_container_options_for_runtime(RuntimeTarget::Swarm, &opts, false).unwrap_err();
        assert!(errors.iter().any(|e| e.field == "limits_cpuset"), "{errors:?}");
        assert!(
            validate_container_options_for_runtime(RuntimeTarget::Standalone, &opts, false).is_ok()
        );

        let mut opts = base();
        opts.custom_docker_run_options = Some("--privileged");
        let errors =
            validate_container_options_for_runtime(RuntimeTarget::Swarm, &opts, true).unwrap_err();
        assert!(errors.iter().any(|e| e.field == "custom_docker_run_options"), "{errors:?}");
        assert!(
            validate_container_options_for_runtime(RuntimeTarget::Standalone, &opts, true).is_ok()
        );

        let mut opts = base();
        opts.container_runtime = Some("sysbox-runc");
        assert!(
            validate_container_options_for_runtime(RuntimeTarget::Swarm, &opts, false).is_err()
        );
        let standalone =
            validate_container_options_for_runtime(RuntimeTarget::Standalone, &opts, false)
                .unwrap();
        assert_eq!(standalone.container_runtime.as_deref(), Some("sysbox-runc"));
    }

    #[test]
    fn labels_aliases_and_sizing_options_validate() {
        let labels = parse_custom_labels(&serde_json::json!({"team": "platform"})).unwrap();
        assert_eq!(labels.get("team").map(String::as_str), Some("platform"));
        assert!(parse_custom_labels(&serde_json::json!({"com.oxploy.managed": "false"})).is_err());
        let newline = parse_custom_labels(&serde_json::json!("a=1\nb=2")).unwrap();
        assert_eq!(newline.len(), 2);
        let aliases = parse_network_aliases(&serde_json::json!(["alias-one"])).unwrap();
        assert_eq!(aliases, vec!["alias-one".to_owned()]);
        assert!(parse_network_aliases(&serde_json::json!(["not a host!"])).is_err());
        assert!(validate_memory_swappiness(101).is_err());
        assert_eq!(validate_memory_swappiness(60).unwrap(), 60);
        assert!(validate_cpu_shares(1).is_err());
        assert_eq!(validate_cpuset("0-3").unwrap().as_deref(), Some("0-3"));
        assert!(validate_cpuset("banana").is_err());
    }

    #[test]
    fn gpu_validation_and_swarm_rules() {
        let mut opts = base();
        opts.gpu_enabled = true;
        opts.gpu_driver = Some("nvidia");
        opts.gpu_count = Some("1");
        let validated =
            validate_container_options_for_runtime(RuntimeTarget::Standalone, &opts, false)
                .unwrap();
        let gpu = validated.gpu.as_ref().unwrap();
        assert_eq!(gpu.driver, "nvidia");
        assert_eq!(gpu.count, Some(GpuCount::Exact(1)));
        assert!(validate_container_options_for_runtime(RuntimeTarget::Swarm, &opts, false).is_ok());

        opts.gpu_options = Some("capabilities=graphics");
        let errors =
            validate_container_options_for_runtime(RuntimeTarget::Swarm, &opts, false).unwrap_err();
        assert!(errors.iter().any(|e| e.field == "gpu_options"), "{errors:?}");
        assert!(
            validate_container_options_for_runtime(RuntimeTarget::Standalone, &opts, false).is_ok()
        );

        opts.gpu_options = None;
        opts.gpu_count = Some("all");
        assert!(
            validate_container_options_for_runtime(RuntimeTarget::Swarm, &opts, false).is_err()
        );
        opts.gpu_count = Some("banana");
        assert!(
            validate_container_options_for_runtime(RuntimeTarget::Standalone, &opts, false)
                .is_err()
        );
        opts.gpu_count = Some("1");
        let device_ids = serde_json::json!(["GPU-1"]);
        opts.gpu_device_ids = Some(&device_ids);
        assert!(
            validate_container_options_for_runtime(RuntimeTarget::Standalone, &opts, false)
                .is_err()
        );
    }
}
