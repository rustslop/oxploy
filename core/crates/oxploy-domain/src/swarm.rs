//! Maps to: dokploy/packages/server/src/utils/docker/types.ts
//!
//! Docker Swarm service specification types. These are pure domain types
//! used to generate Swarm service configs (UpdateConfig, RollbackConfig,
//! Placement, Resources, etc.) for zero-downtime deployments.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Full Swarm service specification for deployment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmServiceSpec {
    /// Number of replicas.
    pub replicas: u64,
    /// Update configuration for rolling updates.
    pub update_config: UpdateConfig,
    /// Rollback configuration.
    pub rollback_config: RollbackConfig,
    /// Placement constraints.
    pub placement: Placement,
    /// Resource limits and reservations.
    pub resources: ResourceSpec,
    /// Restart policy.
    pub restart_policy: RestartPolicy,
    /// Mode: replicated or global.
    pub mode: ServiceMode,
    /// Endpoint spec for port publishing.
    pub endpoint_spec: Option<EndpointSpec>,
}

impl Default for SwarmServiceSpec {
    fn default() -> Self {
        Self {
            replicas: 1,
            update_config: UpdateConfig::zero_downtime(),
            rollback_config: RollbackConfig::default(),
            placement: Placement::default(),
            resources: ResourceSpec::default(),
            restart_policy: RestartPolicy::default(),
            mode: ServiceMode::Replicated,
            endpoint_spec: None,
        }
    }
}

/// Rolling update configuration.
///
/// Per CLAUDE.md: `parallelism: 1, order: StartFirst, delay: 0,
/// failure_action: Pause, monitor: 5s, max_failure_ratio: 0.0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateConfig {
    /// Maximum number of tasks updated simultaneously.
    pub parallelism: u64,
    /// Update order: `"start-first"` for zero-downtime.
    pub order: String,
    /// Delay between update batches in nanoseconds.
    pub delay: u64,
    /// Action on failure: `"pause"`, `"continue"`, `"rollback"`.
    pub failure_action: String,
    /// Monitor duration after each task update in nanoseconds.
    pub monitor: u64,
    /// Failure ratio that triggers the failure action (0.0–1.0).
    pub max_failure_ratio: f64,
}

impl UpdateConfig {
    /// Zero-downtime update config per CLAUDE.md spec.
    #[must_use]
    pub fn zero_downtime() -> Self {
        Self {
            parallelism: 1,
            order: "start-first".into(),
            delay: 0,
            failure_action: "pause".into(),
            monitor: 5_000_000_000, // 5 seconds in nanoseconds
            max_failure_ratio: 0.0,
        }
    }
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self::zero_downtime()
    }
}

/// Rollback configuration. Same structure as [`UpdateConfig`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RollbackConfig {
    /// Maximum number of tasks rolled back simultaneously.
    pub parallelism: u64,
    /// Rollback order.
    pub order: String,
    /// Delay between rollback batches in nanoseconds.
    pub delay: u64,
    /// Action on rollback failure.
    pub failure_action: String,
    /// Monitor duration after each task rollback in nanoseconds.
    pub monitor: u64,
    /// Failure ratio that triggers the failure action.
    pub max_failure_ratio: f64,
}

impl Default for RollbackConfig {
    fn default() -> Self {
        Self {
            parallelism: 1,
            order: "start-first".into(),
            delay: 0,
            failure_action: "pause".into(),
            monitor: 5_000_000_000,
            max_failure_ratio: 0.0,
        }
    }
}

/// Placement constraints for task scheduling.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// Constraint expressions (e.g., `["node.role == manager"]`).
    pub constraints: Vec<String>,
    /// Preference expressions with spread weight.
    pub preferences: Vec<PlacementPreference>,
    /// Maximum replicas per node (0 = unlimited).
    pub max_replicas_per_node: u64,
}

/// Placement preference for spreading tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacementPreference {
    /// Spread descriptor (e.g., `spread` by node label).
    pub spread: SpreadDescriptor,
}

/// Spread descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpreadDescriptor {
    /// Descriptor string for spreading (e.g., a node label key).
    pub spread_descriptor: String,
}

/// Resource requirements (limits and reservations).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResourceSpec {
    /// Hard resource limits.
    pub limits: Option<ResourceLimits>,
    /// Soft resource reservations.
    pub reservations: Option<ResourceReservations>,
}

/// Hard resource limits for a task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceLimits {
    /// CPU limit in nanoseconds.
    pub nano_cpus: Option<i64>,
    /// Memory limit in bytes.
    pub memory_bytes: Option<i64>,
    /// PIDs limit.
    pub pids: Option<i64>,
}

/// Soft resource reservations for a task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceReservations {
    /// CPU reservation in nanoseconds.
    pub nano_cpus: Option<i64>,
    /// Memory reservation in bytes.
    pub memory_bytes: Option<i64>,
    /// Generic resources (e.g., GPUs).
    pub generic_resources: Vec<GenericResource>,
}

/// Generic resource (e.g., GPU).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenericResource {
    /// Discrete resource kind.
    pub discrete_resource_spec: Option<DiscreteResourceSpec>,
}

/// Discrete resource specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscreteResourceSpec {
    /// Resource kind (e.g., `"VRAM"`).
    pub kind: String,
    /// Resource value.
    pub value: i64,
}

/// Service restart policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestartPolicy {
    /// Condition: `"none"`, `"on-failure"`, `"any"`.
    pub condition: String,
    /// Delay between restart attempts in nanoseconds.
    pub delay: u64,
    /// Maximum number of restart attempts (0 = unlimited).
    pub max_attempts: u64,
    /// Window for evaluating max_attempts in nanoseconds (0 = unlimited).
    pub window: u64,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            condition: "any".into(),
            delay: 5_000_000_000, // 5 seconds
            max_attempts: 0,
            window: 0,
        }
    }
}

/// Service mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceMode {
    /// Replicated: run N replicas.
    Replicated,
    /// Global: run one task per node.
    Global,
}

/// Endpoint specification for port publishing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndpointSpec {
    /// Port configurations.
    pub ports: Vec<PortConfig>,
}

/// Port configuration for Swarm service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortConfig {
    /// Protocol: `"tcp"` or `"udp"`.
    pub protocol: String,
    /// Target port inside the container.
    pub target_port: u32,
    /// Published port on the Swarm (0 = ephemeral).
    pub published_port: u32,
    /// Publish mode: `"ingress"` or `"host"`.
    pub publish_mode: String,
}

/// Mount kind for a service container mount.
///
/// Maps to: dokploy `mechanizeDockerContainer` mount handling
/// (utils/builders/index.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountKind {
    /// Bind-mount a host path into the container.
    Bind,
    /// Mount a named Docker volume.
    Volume,
    /// Bind-mount a file whose content oxploy materializes on the host.
    File,
}

/// A single container mount specification (pure form — converted to the
/// Docker API mount type at the infra layer).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MountSpec {
    /// Kind of mount (bind / volume / file).
    pub kind: MountKind,
    /// Path inside the container.
    pub target: String,
    /// Host path (bind) or volume name (volume). `None` for file mounts
    /// before the content is materialized.
    pub source: Option<String>,
}

/// Health check configuration for a service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthCheck {
    /// Disable health check.
    pub disable: bool,
    /// Test command.
    pub test: Option<Vec<String>>,
    /// Interval between checks in nanoseconds.
    pub interval: Option<u64>,
    /// Timeout for each check in nanoseconds.
    pub timeout: Option<u64>,
    /// Number of consecutive failures before unhealthy.
    pub retries: Option<u64>,
    /// Start period in nanoseconds.
    pub start_period: Option<u64>,
}

/// Logging configuration for a service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoggingConfig {
    /// Logging driver (e.g., `"json-file"`, `"local"`).
    pub driver: String,
    /// Driver-specific options (key-value pairs).
    pub options: HashMap<String, String>,
}

// ---------------------------------------------------------------------------
// Resource limit parsing (cores -> NanoCPUs, megabytes / Docker units -> bytes)
// ---------------------------------------------------------------------------

/// Convert a CPU limit or reservation string in cores (for example `"0.5"`,
/// `"1"`, `"2.000000001"`) to Docker's `NanoCPUs` (`10^-9` CPUs).
///
/// Rejects negative numbers, scientific notation, whitespace, empty strings,
/// more than 9 fractional digits, and values that overflow `i64`.
///
/// # Errors
///
/// Returns a human-readable validation message if `raw` is not a valid
/// non-negative decimal core count.
pub fn parse_cpu_nano_cpus(raw: &str) -> Result<i64, String> {
    if raw.is_empty() {
        return Err("CPU value cannot be empty".to_owned());
    }
    let (whole, fraction) = match raw.split_once('.') {
        Some((w, f)) => {
            if w.is_empty() || f.is_empty() {
                return Err(format!(
                    "invalid CPU value '{raw}': expected decimal cores like '0.5'"
                ));
            }
            (w, f)
        }
        None => (raw, ""),
    };
    if !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > 9
    {
        return Err(format!(
            "invalid CPU value '{raw}': expected non-negative cores with at most 9 decimal places"
        ));
    }
    let whole_num =
        whole.parse::<i64>().map_err(|_| format!("CPU value '{raw}' overflows supported range"))?;
    let frac_padded = format!("{fraction:0<9}");
    let frac_num =
        frac_padded.parse::<i64>().map_err(|_| format!("invalid fractional CPU value '{raw}'"))?;
    whole_num
        .checked_mul(1_000_000_000)
        .and_then(|n| n.checked_add(frac_num))
        .ok_or_else(|| format!("CPU value '{raw}' overflows NanoCPUs"))
}

/// Convert a memory limit or reservation string to bytes.
///
/// Bare positive integers (for example `"256"`) are interpreted as megabytes
/// (`MiB`, `1024 * 1024` bytes), matching the admin form labels. Standard
/// Docker-style unit suffixes (`b`, `k`/`kb`/`ki`/`kib`, `m`/`mb`/`mi`/`mib`,
/// `g`/`gb`/`gi`/`gib`, `t`/`tb`/`ti`/`tib`, case-insensitive) are also
/// accepted so database limit strings such as `"512m"` or `"1g"` convert
/// cleanly.
///
/// # Errors
///
/// Returns a human-readable validation message if `raw` is empty, non-positive,
/// malformed, uses an unknown suffix, or overflows `i64`.
pub fn parse_memory_bytes(raw: &str) -> Result<i64, String> {
    if raw.is_empty() {
        return Err("memory value cannot be empty".to_owned());
    }
    let split_idx = raw.bytes().take_while(u8::is_ascii_digit).count();
    if split_idx == 0 {
        return Err(format!(
            "invalid memory value '{raw}': expected positive megabytes (e.g. '256') or unit suffix (e.g. '512m', '1g')"
        ));
    }
    let (digits, suffix) = raw.split_at(split_idx);
    let amount = digits
        .parse::<i64>()
        .ok()
        .filter(|&v| v > 0)
        .ok_or_else(|| format!("invalid memory value '{raw}': must be a positive integer"))?;
    let multiplier: i64 = match suffix.to_ascii_lowercase().as_str() {
        "" | "m" | "mb" | "mi" | "mib" => 1024 * 1024,
        "b" => 1,
        "k" | "kb" | "ki" | "kib" => 1024,
        "g" | "gb" | "gi" | "gib" => 1024 * 1024 * 1024,
        "t" | "tb" | "ti" | "tib" => 1024 * 1024 * 1024 * 1024,
        _ => {
            return Err(format!(
                "invalid memory unit '{suffix}' in '{raw}': expected bare MB or b/k/m/g/t suffix"
            ));
        }
    };
    amount
        .checked_mul(multiplier)
        .ok_or_else(|| format!("memory value '{raw}' overflows supported byte range"))
}

// ---------------------------------------------------------------------------
// Stored Swarm column schemas & validation (RUN-009 .. RUN-019)
// ---------------------------------------------------------------------------

/// Stored `health_check_swarm` JSON shape (accepts both snake_case and Docker
/// PascalCase keys).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmHealthCheck {
    /// Health check command (e.g. `["CMD-SHELL", "curl -f http://localhost/"]`).
    #[serde(default, alias = "Test")]
    pub test: Option<Vec<String>>,
    /// Interval between checks in nanoseconds (0 or >= 1_000_000).
    #[serde(default, alias = "Interval")]
    pub interval: Option<i64>,
    /// Timeout per check in nanoseconds (0 or >= 1_000_000).
    #[serde(default, alias = "Timeout")]
    pub timeout: Option<i64>,
    /// Start period before retries count, in nanoseconds.
    #[serde(default, alias = "StartPeriod")]
    pub start_period: Option<i64>,
    /// Interval between checks during the start period, in nanoseconds.
    #[serde(default, alias = "StartInterval")]
    pub start_interval: Option<i64>,
    /// Consecutive failures before marking unhealthy.
    #[serde(default, alias = "Retries")]
    pub retries: Option<i64>,
}

/// Stored `restart_policy_swarm` JSON shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmRestartPolicy {
    /// Restart condition: `"none"`, `"on-failure"`, or `"any"`.
    #[serde(default, alias = "Condition")]
    pub condition: Option<String>,
    /// Delay between restart attempts in nanoseconds.
    #[serde(default, alias = "Delay")]
    pub delay: Option<i64>,
    /// Maximum restart attempts (0 = unlimited).
    #[serde(default, alias = "MaxAttempts")]
    pub max_attempts: Option<i64>,
    /// Window for evaluating `max_attempts`, in nanoseconds.
    #[serde(default, alias = "Window")]
    pub window: Option<i64>,
}

/// Spread descriptor inside a Swarm placement preference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmPlacementSpread {
    /// Label descriptor, e.g. `"node.labels.zone"`.
    #[serde(alias = "SpreadDescriptor")]
    pub spread_descriptor: String,
}

/// Single Swarm placement preference entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmPlacementPreference {
    /// Spread preference.
    #[serde(default, alias = "Spread")]
    pub spread: Option<SwarmPlacementSpread>,
}

/// Platform constraint entry inside `placement_swarm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmPlatform {
    /// CPU architecture, e.g. `"amd64"` or `"arm64"`.
    #[serde(alias = "Architecture")]
    pub architecture: String,
    /// Operating system, e.g. `"linux"`.
    #[serde(alias = "OS")]
    pub os: String,
}

/// Stored `placement_swarm` JSON shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmPlacement {
    /// Constraint expressions (e.g. `["node.role == manager"]`).
    #[serde(default, alias = "Constraints")]
    pub constraints: Option<Vec<String>>,
    /// Spread preferences in priority order.
    #[serde(default, alias = "Preferences")]
    pub preferences: Option<Vec<SwarmPlacementPreference>>,
    /// Maximum number of replicas per node (0 = unlimited).
    #[serde(default, alias = "MaxReplicas")]
    pub max_replicas: Option<i64>,
    /// Supported target platforms.
    #[serde(default, alias = "Platforms")]
    pub platforms: Option<Vec<SwarmPlatform>>,
}

/// Stored `update_config_swarm` JSON shape.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmUpdateConfig {
    /// Maximum number of tasks updated simultaneously.
    #[serde(default, alias = "Parallelism")]
    pub parallelism: Option<i64>,
    /// Delay between update batches in nanoseconds.
    #[serde(default, alias = "Delay")]
    pub delay: Option<i64>,
    /// Action on failure: `"continue"`, `"pause"`, or `"rollback"`.
    #[serde(default, alias = "FailureAction")]
    pub failure_action: Option<String>,
    /// Monitor duration after each task update in nanoseconds.
    #[serde(default, alias = "Monitor")]
    pub monitor: Option<i64>,
    /// Failure ratio threshold between 0.0 and 1.0.
    #[serde(default, alias = "MaxFailureRatio")]
    pub max_failure_ratio: Option<f64>,
    /// Update order: `"stop-first"` or `"start-first"`.
    #[serde(default, alias = "Order")]
    pub order: Option<String>,
}

/// Stored `rollback_config_swarm` JSON shape.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmRollbackConfig {
    /// Maximum number of tasks rolled back simultaneously.
    #[serde(default, alias = "Parallelism")]
    pub parallelism: Option<i64>,
    /// Delay between rollback batches in nanoseconds.
    #[serde(default, alias = "Delay")]
    pub delay: Option<i64>,
    /// Action on rollback failure: `"continue"` or `"pause"`.
    #[serde(default, alias = "FailureAction")]
    pub failure_action: Option<String>,
    /// Monitor duration after each rolled-back task in nanoseconds.
    #[serde(default, alias = "Monitor")]
    pub monitor: Option<i64>,
    /// Failure ratio threshold between 0.0 and 1.0.
    #[serde(default, alias = "MaxFailureRatio")]
    pub max_failure_ratio: Option<f64>,
    /// Rollback order: `"stop-first"` or `"start-first"`.
    #[serde(default, alias = "Order")]
    pub order: Option<String>,
}

/// Replicated mode payload inside `mode_swarm`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmReplicatedMode {
    /// Number of replicas.
    #[serde(default, alias = "Replicas")]
    pub replicas: Option<i64>,
}

/// ReplicatedJob mode payload inside `mode_swarm`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmReplicatedJobMode {
    /// Maximum number of tasks running concurrently.
    #[serde(default, alias = "MaxConcurrent")]
    pub max_concurrent: Option<i64>,
    /// Total number of task completions required.
    #[serde(default, alias = "TotalCompletions")]
    pub total_completions: Option<i64>,
}

/// Stored `mode_swarm` JSON shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmServiceMode {
    /// Replicated service mode.
    #[serde(default, alias = "Replicated")]
    pub replicated: Option<SwarmReplicatedMode>,
    /// Global service mode (must be an empty object `{}`).
    #[serde(default, alias = "Global")]
    pub global: Option<serde_json::Map<String, serde_json::Value>>,
    /// Replicated job service mode.
    #[serde(default, alias = "ReplicatedJob")]
    pub replicated_job: Option<SwarmReplicatedJobMode>,
    /// Global job service mode (must be an empty object `{}`).
    #[serde(default, alias = "GlobalJob")]
    pub global_job: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Single network attachment entry inside `network_swarm`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmNetworkAttachment {
    /// Network name or ID.
    #[serde(default, alias = "Target")]
    pub target: Option<String>,
    /// Discoverable network aliases.
    #[serde(default, alias = "Aliases")]
    pub aliases: Option<Vec<String>>,
    /// Driver attachment options.
    #[serde(default, alias = "DriverOpts")]
    pub driver_opts: Option<HashMap<String, String>>,
}

/// Single ulimit entry inside `ulimits_swarm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmUlimit {
    /// Limit name (e.g. `"nofile"`).
    #[serde(alias = "Name")]
    pub name: String,
    /// Soft limit (`-1` for unlimited).
    #[serde(alias = "Soft")]
    pub soft: i64,
    /// Hard limit (`-1` for unlimited).
    #[serde(alias = "Hard")]
    pub hard: i64,
}

/// Port entry inside `endpoint_spec_swarm`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmEndpointPortConfig {
    /// Optional port name.
    #[serde(default, alias = "Name")]
    pub name: Option<String>,
    /// Protocol: `"tcp"`, `"udp"`, or `"sctp"`.
    #[serde(default, alias = "Protocol")]
    pub protocol: Option<String>,
    /// Container target port.
    #[serde(default, alias = "TargetPort")]
    pub target_port: Option<i64>,
    /// Swarm host published port.
    #[serde(default, alias = "PublishedPort")]
    pub published_port: Option<i64>,
    /// Publish mode: `"ingress"` or `"host"`.
    #[serde(default, alias = "PublishMode")]
    pub publish_mode: Option<String>,
}

/// Stored `endpoint_spec_swarm` JSON shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwarmEndpointSpec {
    /// Resolution mode: `"vip"` or `"dnsrr"`.
    #[serde(default, alias = "Mode")]
    pub mode: Option<String>,
    /// Published port overrides.
    #[serde(default, alias = "Ports")]
    pub ports: Option<Vec<SwarmEndpointPortConfig>>,
}

/// Normalize an API JSON field that may be provided either as a structured JSON
/// value (object/array) or as a raw JSON string.
///
/// Returns `Ok(None)` when `raw` is `null` or a blank string (clearing the
/// stored column), `Ok(Some(value))` when parsed, and `Err` when a string is
/// malformed JSON or decodes to another string.
///
/// # Errors
///
/// Returns an error message when a JSON string cannot be parsed.
pub fn normalize_swarm_json_input(
    raw: serde_json::Value,
) -> Result<Option<serde_json::Value>, String> {
    match raw {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            let parsed: serde_json::Value =
                serde_json::from_str(trimmed).map_err(|e| format!("malformed JSON: {e}"))?;
            if parsed.is_null() {
                return Ok(None);
            }
            if parsed.is_string() {
                return Err("expected a JSON object or array, not a JSON string".to_owned());
            }
            Ok(Some(parsed))
        }
        other => Ok(Some(other)),
    }
}

/// Parse and validate `health_check_swarm`.
///
/// # Errors
///
/// Returns a validation error if the JSON does not match [`SwarmHealthCheck`]
/// or contains negative durations/retries.
pub fn parse_health_check_swarm(value: &serde_json::Value) -> Result<SwarmHealthCheck, String> {
    let hc: SwarmHealthCheck = serde_json::from_value(value.clone())
        .map_err(|e| format!("invalid health_check_swarm: {e}"))?;
    for (name, val) in [
        ("interval", hc.interval),
        ("timeout", hc.timeout),
        ("start_period", hc.start_period),
        ("start_interval", hc.start_interval),
        ("retries", hc.retries),
    ] {
        if let Some(v) = val
            && v < 0
        {
            return Err(format!("health_check_swarm.{name} must be >= 0"));
        }
    }
    Ok(hc)
}

/// Parse and validate `restart_policy_swarm`.
///
/// # Errors
///
/// Returns a validation error if the JSON does not match [`SwarmRestartPolicy`]
/// or specifies an unknown condition or negative numeric field.
pub fn parse_restart_policy_swarm(value: &serde_json::Value) -> Result<SwarmRestartPolicy, String> {
    let rp: SwarmRestartPolicy = serde_json::from_value(value.clone())
        .map_err(|e| format!("invalid restart_policy_swarm: {e}"))?;
    if let Some(ref cond) = rp.condition
        && !matches!(cond.as_str(), "none" | "on-failure" | "any")
    {
        return Err(format!(
            "invalid restart_policy_swarm.condition '{cond}' (expected one of none, on-failure, any)"
        ));
    }
    for (name, val) in
        [("delay", rp.delay), ("max_attempts", rp.max_attempts), ("window", rp.window)]
    {
        if let Some(v) = val
            && v < 0
        {
            return Err(format!("restart_policy_swarm.{name} must be >= 0"));
        }
    }
    Ok(rp)
}

/// Parse and validate `placement_swarm`.
///
/// # Errors
///
/// Returns a validation error if the JSON does not match [`SwarmPlacement`] or
/// has a negative `max_replicas`.
pub fn parse_placement_swarm(value: &serde_json::Value) -> Result<SwarmPlacement, String> {
    let placement: SwarmPlacement = serde_json::from_value(value.clone())
        .map_err(|e| format!("invalid placement_swarm: {e}"))?;
    if let Some(max_replicas) = placement.max_replicas
        && max_replicas < 0
    {
        return Err("placement_swarm.max_replicas must be >= 0".to_owned());
    }
    Ok(placement)
}

/// Parse and validate `update_config_swarm`.
///
/// # Errors
///
/// Returns a validation error if the JSON does not match [`SwarmUpdateConfig`]
/// or contains invalid enum/numeric values.
pub fn parse_update_config_swarm(value: &serde_json::Value) -> Result<SwarmUpdateConfig, String> {
    let cfg: SwarmUpdateConfig = serde_json::from_value(value.clone())
        .map_err(|e| format!("invalid update_config_swarm: {e}"))?;
    for (name, val) in
        [("parallelism", cfg.parallelism), ("delay", cfg.delay), ("monitor", cfg.monitor)]
    {
        if let Some(v) = val
            && v < 0
        {
            return Err(format!("update_config_swarm.{name} must be >= 0"));
        }
    }
    if let Some(ref action) = cfg.failure_action
        && !matches!(action.as_str(), "continue" | "pause" | "rollback")
    {
        return Err(format!(
            "invalid update_config_swarm.failure_action '{action}' (expected one of continue, pause, rollback)"
        ));
    }
    if let Some(ref order) = cfg.order
        && !matches!(order.as_str(), "stop-first" | "start-first")
    {
        return Err(format!(
            "invalid update_config_swarm.order '{order}' (expected one of stop-first, start-first)"
        ));
    }
    if let Some(ratio) = cfg.max_failure_ratio
        && (!ratio.is_finite() || !(0.0..=1.0).contains(&ratio))
    {
        return Err("update_config_swarm.max_failure_ratio must be between 0.0 and 1.0".to_owned());
    }
    Ok(cfg)
}

/// Parse and validate `rollback_config_swarm`.
///
/// # Errors
///
/// Returns a validation error if the JSON does not match [`SwarmRollbackConfig`]
/// or contains invalid enum/numeric values.
pub fn parse_rollback_config_swarm(
    value: &serde_json::Value,
) -> Result<SwarmRollbackConfig, String> {
    let cfg: SwarmRollbackConfig = serde_json::from_value(value.clone())
        .map_err(|e| format!("invalid rollback_config_swarm: {e}"))?;
    for (name, val) in
        [("parallelism", cfg.parallelism), ("delay", cfg.delay), ("monitor", cfg.monitor)]
    {
        if let Some(v) = val
            && v < 0
        {
            return Err(format!("rollback_config_swarm.{name} must be >= 0"));
        }
    }
    if let Some(ref action) = cfg.failure_action
        && !matches!(action.as_str(), "continue" | "pause")
    {
        return Err(format!(
            "invalid rollback_config_swarm.failure_action '{action}' (expected one of continue, pause)"
        ));
    }
    if let Some(ref order) = cfg.order
        && !matches!(order.as_str(), "stop-first" | "start-first")
    {
        return Err(format!(
            "invalid rollback_config_swarm.order '{order}' (expected one of stop-first, start-first)"
        ));
    }
    if let Some(ratio) = cfg.max_failure_ratio
        && (!ratio.is_finite() || !(0.0..=1.0).contains(&ratio))
    {
        return Err(
            "rollback_config_swarm.max_failure_ratio must be between 0.0 and 1.0".to_owned()
        );
    }
    Ok(cfg)
}

/// Parse and validate `mode_swarm`.
///
/// # Errors
///
/// Returns a validation error if the JSON does not match [`SwarmServiceMode`],
/// sets zero or more than one mode variant, puts fields inside `global`/
/// `global_job`, or uses negative counts.
pub fn parse_mode_swarm(value: &serde_json::Value) -> Result<SwarmServiceMode, String> {
    let mode: SwarmServiceMode =
        serde_json::from_value(value.clone()).map_err(|e| format!("invalid mode_swarm: {e}"))?;
    let set_count = usize::from(mode.replicated.is_some())
        + usize::from(mode.global.is_some())
        + usize::from(mode.replicated_job.is_some())
        + usize::from(mode.global_job.is_some());
    if set_count != 1 {
        return Err(
            "mode_swarm must specify exactly one of replicated, global, replicated_job, or global_job"
                .to_owned(),
        );
    }
    if let Some(ref g) = mode.global
        && !g.is_empty()
    {
        return Err("mode_swarm.global must be an empty object {}".to_owned());
    }
    if let Some(ref gj) = mode.global_job
        && !gj.is_empty()
    {
        return Err("mode_swarm.global_job must be an empty object {}".to_owned());
    }
    if let Some(ref r) = mode.replicated
        && let Some(replicas) = r.replicas
        && replicas < 0
    {
        return Err("mode_swarm.replicated.replicas must be >= 0".to_owned());
    }
    if let Some(ref rj) = mode.replicated_job {
        if let Some(v) = rj.max_concurrent
            && v < 0
        {
            return Err("mode_swarm.replicated_job.max_concurrent must be >= 0".to_owned());
        }
        if let Some(v) = rj.total_completions
            && v < 0
        {
            return Err("mode_swarm.replicated_job.total_completions must be >= 0".to_owned());
        }
    }
    Ok(mode)
}

/// Parse and validate `labels_swarm` (a string-to-string map).
///
/// # Errors
///
/// Returns a validation error if the JSON is not an object of string values.
pub fn parse_labels_swarm(value: &serde_json::Value) -> Result<HashMap<String, String>, String> {
    serde_json::from_value::<HashMap<String, String>>(value.clone())
        .map_err(|e| format!("invalid labels_swarm: {e}"))
}

/// Parse and validate `network_swarm` (an array of [`SwarmNetworkAttachment`]).
///
/// # Errors
///
/// Returns a validation error if the JSON does not match an array of network
/// attachments or specifies an empty target name.
pub fn parse_network_swarm(
    value: &serde_json::Value,
) -> Result<Vec<SwarmNetworkAttachment>, String> {
    let nets: Vec<SwarmNetworkAttachment> =
        serde_json::from_value(value.clone()).map_err(|e| format!("invalid network_swarm: {e}"))?;
    for net in &nets {
        if let Some(ref target) = net.target
            && target.trim().is_empty()
        {
            return Err("network_swarm target cannot be blank".to_owned());
        }
    }
    Ok(nets)
}

/// Validate `stop_grace_period_swarm` (nanoseconds, must be >= 0).
///
/// # Errors
///
/// Returns a validation error when `ns` is negative.
pub fn validate_stop_grace_period_swarm(ns: i64) -> Result<i64, String> {
    if ns < 0 {
        return Err("stop_grace_period_swarm must be >= 0".to_owned());
    }
    Ok(ns)
}

/// Parse and validate `ulimits_swarm` (an array of [`SwarmUlimit`]).
///
/// # Errors
///
/// Returns a validation error if any entry has an empty name, values `< -1`, or
/// a finite soft limit greater than its finite hard limit.
pub fn parse_ulimits_swarm(value: &serde_json::Value) -> Result<Vec<SwarmUlimit>, String> {
    let ulimits: Vec<SwarmUlimit> =
        serde_json::from_value(value.clone()).map_err(|e| format!("invalid ulimits_swarm: {e}"))?;
    for u in &ulimits {
        if u.name.trim().is_empty() {
            return Err("ulimits_swarm entry name cannot be empty".to_owned());
        }
        if u.soft < -1 || u.hard < -1 {
            return Err(format!("ulimits_swarm '{}' soft/hard must be >= -1", u.name));
        }
        if u.soft >= 0 && u.hard >= 0 && u.soft > u.hard {
            return Err(format!("ulimits_swarm '{}' soft limit cannot exceed hard limit", u.name));
        }
    }
    Ok(ulimits)
}

/// Parse and validate `endpoint_spec_swarm`.
///
/// # Errors
///
/// Returns a validation error if the JSON does not match [`SwarmEndpointSpec`]
/// or contains invalid mode, protocol, publish mode, or port numbers.
pub fn parse_endpoint_spec_swarm(value: &serde_json::Value) -> Result<SwarmEndpointSpec, String> {
    let spec: SwarmEndpointSpec = serde_json::from_value(value.clone())
        .map_err(|e| format!("invalid endpoint_spec_swarm: {e}"))?;
    if let Some(ref mode) = spec.mode
        && !matches!(mode.as_str(), "vip" | "dnsrr")
    {
        return Err(format!(
            "invalid endpoint_spec_swarm.mode '{mode}' (expected one of vip, dnsrr)"
        ));
    }
    if let Some(ref ports) = spec.ports {
        for p in ports {
            if let Some(ref proto) = p.protocol
                && !matches!(proto.as_str(), "tcp" | "udp" | "sctp")
            {
                return Err(format!(
                    "invalid endpoint_spec_swarm port protocol '{proto}' (expected one of tcp, udp, sctp)"
                ));
            }
            if let Some(ref pm) = p.publish_mode
                && !matches!(pm.as_str(), "ingress" | "host")
            {
                return Err(format!(
                    "invalid endpoint_spec_swarm publish_mode '{pm}' (expected one of ingress, host)"
                ));
            }
            if let Some(tp) = p.target_port
                && !(0..=65535).contains(&tp)
            {
                return Err(format!("endpoint_spec_swarm target_port {tp} out of range 0..=65535"));
            }
            if let Some(pp) = p.published_port
                && !(0..=65535).contains(&pp)
            {
                return Err(format!(
                    "endpoint_spec_swarm published_port {pp} out of range 0..=65535"
                ));
            }
        }
    }
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mount_spec_serialization_roundtrip() {
        let mount = MountSpec {
            kind: MountKind::Bind,
            target: "/app/data".to_owned(),
            source: Some("/host/data".to_owned()),
        };
        let json = serde_json::to_string(&mount).unwrap_or_default();
        assert!(json.contains("\"bind\""), "kind should serialize snake_case: {json}");
        let parsed: Result<MountSpec, _> = serde_json::from_str(&json);
        assert!(parsed.is_ok());
        assert_eq!(parsed.unwrap_or_else(|_| mount.clone()), mount);
    }

    #[test]
    fn test_mount_spec_volume_kind_serializes_snake_case() {
        let mount = MountSpec { kind: MountKind::Volume, target: "/data".to_owned(), source: None };
        let json = serde_json::to_string(&mount).unwrap_or_default();
        assert!(json.contains("\"volume\""), "expected volume kind: {json}");
    }

    #[test]
    fn test_default_spec_is_zero_downtime() {
        let spec = SwarmServiceSpec::default();
        assert_eq!(spec.replicas, 1);
        assert_eq!(spec.update_config.order, "start-first");
        assert_eq!(spec.update_config.parallelism, 1);
        assert_eq!(spec.update_config.failure_action, "pause");
        assert_eq!(spec.mode, ServiceMode::Replicated);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_update_config_serialization() {
        let cfg = UpdateConfig::zero_downtime();
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains("\"start-first\""));
        assert!(json.contains("\"pause\""));
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_resource_spec_with_limits() {
        let spec = ResourceSpec {
            limits: Some(ResourceLimits {
                nano_cpus: Some(1_000_000_000),
                memory_bytes: Some(512 * 1024 * 1024),
                pids: Some(100),
            }),
            reservations: None,
        };
        let limits = spec.limits.as_ref().unwrap();
        assert_eq!(limits.nano_cpus, Some(1_000_000_000));
        assert_eq!(limits.memory_bytes, Some(536_870_912));
    }

    #[test]
    fn cpu_strings_become_nanocpus_and_bad_cpu_is_rejected() {
        assert_eq!(parse_cpu_nano_cpus("0.5"), Ok(500_000_000));
        assert_eq!(parse_cpu_nano_cpus("1"), Ok(1_000_000_000));
        assert_eq!(parse_cpu_nano_cpus("0.25"), Ok(250_000_000));
        assert_eq!(parse_cpu_nano_cpus("2.000000001"), Ok(2_000_000_001));
        for bad in ["", "-1", "half", "1e3", " 1", "0.1234567891", ".5", "1."] {
            assert!(parse_cpu_nano_cpus(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn memory_strings_become_bytes_and_bad_memory_is_rejected() {
        assert_eq!(parse_memory_bytes("256"), Ok(268_435_456));
        assert_eq!(parse_memory_bytes("512m"), Ok(536_870_912));
        assert_eq!(parse_memory_bytes("1g"), Ok(1_073_741_824));
        for bad in ["", "0", "-5", "1.5", "1x", " 8"] {
            assert!(parse_memory_bytes(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn test_port_config() {
        let port = PortConfig {
            protocol: "tcp".into(),
            target_port: 8080,
            published_port: 80,
            publish_mode: "ingress".into(),
        };
        assert_eq!(port.target_port, 8080);
    }

    #[test]
    fn test_restart_policy_default() {
        let policy = RestartPolicy::default();
        assert_eq!(policy.condition, "any");
        assert_eq!(policy.max_attempts, 0);
    }

    #[test]
    fn test_placement_constraints() {
        let placement = Placement {
            constraints: vec!["node.role == manager".into()],
            preferences: vec![],
            max_replicas_per_node: 0,
        };
        assert_eq!(placement.constraints.len(), 1);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_service_mode_serde() {
        let mode = ServiceMode::Replicated;
        let json = serde_json::to_string(&mode).unwrap();
        assert_eq!(json, "\"replicated\"");
        let parsed: ServiceMode = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, mode);
    }
}
