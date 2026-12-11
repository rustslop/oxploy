//! Pure application container health check validation and Docker `HealthConfig`
//! generation (RUN-021, P04.S03).
//!
//! Converts stored `health_check_*` columns on an application into a POSIX
//! `CMD-SHELL` probe (for HTTP or command checks) plus nanosecond timings for
//! Docker Swarm / standalone containers.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Nanoseconds per second for Docker `HealthConfig` and Swarm `UpdateConfig` durations.
const NANOS_PER_SEC: i64 = 1_000_000_000;

/// Default Swarm update monitor duration (5 seconds in nanoseconds).
pub const DEFAULT_SWARM_MONITOR_NS: i64 = 5 * NANOS_PER_SEC;

/// Minimum deploy readiness wait timeout in seconds.
pub const MIN_DEPLOY_READINESS_TIMEOUT_SECS: u64 = 120;

/// Maximum deploy readiness wait timeout in seconds.
pub const MAX_DEPLOY_READINESS_TIMEOUT_SECS: u64 = 900;

/// Allowed HTTP probe methods.
const ALLOWED_METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

/// Health check probe type (`http` or `cmd`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthCheckType {
    /// HTTP probe against a local endpoint inside the container.
    #[default]
    Http,
    /// Shell command executed inside the container (`CMD-SHELL`).
    Cmd,
}

impl HealthCheckType {
    /// Canonical lowercase wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Cmd => "cmd",
        }
    }
}

impl fmt::Display for HealthCheckType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Validation error for a single `health_check_*` field.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{field}: {message}")]
pub struct HealthCheckValidationError {
    /// API field name that failed validation.
    pub field: &'static str,
    /// Human-readable reason for the 422 response.
    pub message: String,
}

impl HealthCheckValidationError {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self { field, message: message.into() }
    }
}

/// Application health check configuration read from the `application` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppHealthCheckConfig {
    /// Whether the structured health check is active.
    pub enabled: bool,
    /// Probe kind (`http` or `cmd`).
    pub check_type: HealthCheckType,
    /// Shell command used when `check_type == HealthCheckType::Cmd`.
    pub command: Option<String>,
    /// HTTP method (`GET`, `HEAD`, `POST`, ...).
    pub method: String,
    /// URL scheme (`http` or `https`).
    pub scheme: String,
    /// Target host inside the container (default `localhost`).
    pub host: String,
    /// Target port inside the container (`None` falls back to app internal port or 80).
    pub port: Option<i32>,
    /// Request path starting with `/` (default `/`).
    pub path: String,
    /// Expected HTTP status code (default `200`).
    pub return_code: i32,
    /// Optional substring that must appear in the HTTP response body.
    pub response_text: Option<String>,
    /// Seconds between health check runs (default `5`).
    pub interval: i32,
    /// Seconds before a single probe times out (default `5`).
    pub timeout: i32,
    /// Consecutive failures before marking the container unhealthy (default `10`).
    pub retries: i32,
    /// Startup grace period in seconds before failures count toward `retries` (default `5`).
    pub start_period: i32,
}

impl Default for AppHealthCheckConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            check_type: HealthCheckType::Http,
            command: None,
            method: "GET".to_owned(),
            scheme: "http".to_owned(),
            host: "localhost".to_owned(),
            port: None,
            path: "/".to_owned(),
            return_code: 200,
            response_text: None,
            interval: 5,
            timeout: 5,
            retries: 10,
            start_period: 5,
        }
    }
}

/// Generated container health check ready to map onto Docker `HealthConfig`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedHealthCheck {
    /// Docker `HealthConfig.Test` vector (e.g. `["CMD-SHELL", "..."]`).
    pub test: Vec<String>,
    /// Interval between probes in nanoseconds.
    pub interval_ns: i64,
    /// Probe timeout in nanoseconds.
    pub timeout_ns: i64,
    /// Consecutive failures before unhealthy.
    pub retries: i64,
    /// Startup grace period in nanoseconds.
    pub start_period_ns: i64,
}

/// Parse and validate `health_check_type` (`"http"`, `"cmd"`, or alias `"command"`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] for unknown values.
pub fn validate_health_check_type(
    raw: &str,
) -> Result<HealthCheckType, HealthCheckValidationError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "http" => Ok(HealthCheckType::Http),
        "cmd" | "command" => Ok(HealthCheckType::Cmd),
        other => Err(HealthCheckValidationError::new(
            "health_check_type",
            format!("unknown health_check_type '{other}' (expected 'http' or 'cmd')"),
        )),
    }
}

/// Validate `health_check_command` (empty/whitespace clears it to `None`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] if the command contains NUL/newlines or exceeds 2000 bytes.
pub fn validate_health_check_command(
    raw: &str,
) -> Result<Option<String>, HealthCheckValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 2000 {
        return Err(HealthCheckValidationError::new(
            "health_check_command",
            "health_check_command must be at most 2000 characters",
        ));
    }
    if trimmed.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err(HealthCheckValidationError::new(
            "health_check_command",
            "health_check_command must be a single line without NUL bytes",
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

/// Validate and normalize `health_check_method` to uppercase.
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] for unsupported HTTP methods.
pub fn validate_health_check_method(raw: &str) -> Result<String, HealthCheckValidationError> {
    let upper = raw.trim().to_ascii_uppercase();
    if ALLOWED_METHODS.contains(&upper.as_str()) {
        Ok(upper)
    } else {
        Err(HealthCheckValidationError::new(
            "health_check_method",
            format!(
                "unsupported health_check_method '{raw}' (expected one of {})",
                ALLOWED_METHODS.join(", ")
            ),
        ))
    }
}

/// Validate and normalize `health_check_scheme` (`"http"` or `"https"`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] for schemes other than `http`/`https`.
pub fn validate_health_check_scheme(raw: &str) -> Result<String, HealthCheckValidationError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "http" => Ok("http".to_owned()),
        "https" => Ok("https".to_owned()),
        other => Err(HealthCheckValidationError::new(
            "health_check_scheme",
            format!("invalid health_check_scheme '{other}' (expected 'http' or 'https')"),
        )),
    }
}

/// Validate `health_check_host`.
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] if empty, too long, or containing unsafe characters.
pub fn validate_health_check_host(raw: &str) -> Result<String, HealthCheckValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 255 {
        return Err(HealthCheckValidationError::new(
            "health_check_host",
            "health_check_host must be between 1 and 255 characters",
        ));
    }
    let valid = trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']'));
    if !valid {
        return Err(HealthCheckValidationError::new(
            "health_check_host",
            "health_check_host contains invalid characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validate `health_check_port` (`1..=65535`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] when outside `1..=65535`.
pub fn validate_health_check_port(port: i32) -> Result<i32, HealthCheckValidationError> {
    if (1..=65535).contains(&port) {
        Ok(port)
    } else {
        Err(HealthCheckValidationError::new(
            "health_check_port",
            "health_check_port must be between 1 and 65535",
        ))
    }
}

/// Validate `health_check_path` (must start with `/` and contain no whitespace or control bytes).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] if invalid.
pub fn validate_health_check_path(raw: &str) -> Result<String, HealthCheckValidationError> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('/') {
        return Err(HealthCheckValidationError::new(
            "health_check_path",
            "health_check_path must start with '/'",
        ));
    }
    if trimmed.len() > 2048 {
        return Err(HealthCheckValidationError::new(
            "health_check_path",
            "health_check_path must be at most 2048 characters",
        ));
    }
    if trimmed.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(HealthCheckValidationError::new(
            "health_check_path",
            "health_check_path must not contain whitespace or control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validate `health_check_return_code` (`100..=599`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] when outside `100..=599`.
pub fn validate_health_check_return_code(code: i32) -> Result<i32, HealthCheckValidationError> {
    if (100..=599).contains(&code) {
        Ok(code)
    } else {
        Err(HealthCheckValidationError::new(
            "health_check_return_code",
            "health_check_return_code must be a valid HTTP status code (100-599)",
        ))
    }
}

/// Validate `health_check_response_text` (empty string clears to `None`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] if it contains NUL bytes or exceeds 1024 bytes.
pub fn validate_health_check_response_text(
    raw: &str,
) -> Result<Option<String>, HealthCheckValidationError> {
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.len() > 1024 {
        return Err(HealthCheckValidationError::new(
            "health_check_response_text",
            "health_check_response_text must be at most 1024 characters",
        ));
    }
    if raw.bytes().any(|b| b == 0) {
        return Err(HealthCheckValidationError::new(
            "health_check_response_text",
            "health_check_response_text must not contain NUL bytes",
        ));
    }
    Ok(Some(raw.to_owned()))
}

/// Validate `health_check_interval` in seconds (`1..=3600`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] when out of range.
pub fn validate_health_check_interval(secs: i32) -> Result<i32, HealthCheckValidationError> {
    if (1..=3600).contains(&secs) {
        Ok(secs)
    } else {
        Err(HealthCheckValidationError::new(
            "health_check_interval",
            "health_check_interval must be between 1 and 3600 seconds",
        ))
    }
}

/// Validate `health_check_timeout` in seconds (`1..=3600`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] when out of range.
pub fn validate_health_check_timeout(secs: i32) -> Result<i32, HealthCheckValidationError> {
    if (1..=3600).contains(&secs) {
        Ok(secs)
    } else {
        Err(HealthCheckValidationError::new(
            "health_check_timeout",
            "health_check_timeout must be between 1 and 3600 seconds",
        ))
    }
}

/// Validate `health_check_retries` (`1..=100`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] when out of range.
pub fn validate_health_check_retries(retries: i32) -> Result<i32, HealthCheckValidationError> {
    if (1..=100).contains(&retries) {
        Ok(retries)
    } else {
        Err(HealthCheckValidationError::new(
            "health_check_retries",
            "health_check_retries must be between 1 and 100",
        ))
    }
}

/// Validate `health_check_start_period` in seconds (`0..=3600`).
///
/// # Errors
///
/// Returns [`HealthCheckValidationError`] when out of range.
pub fn validate_health_check_start_period(secs: i32) -> Result<i32, HealthCheckValidationError> {
    if (0..=3600).contains(&secs) {
        Ok(secs)
    } else {
        Err(HealthCheckValidationError::new(
            "health_check_start_period",
            "health_check_start_period must be between 0 and 3600 seconds",
        ))
    }
}

/// Validate an entire [`AppHealthCheckConfig`], including cross-field rules.
///
/// # Errors
///
/// Returns the first [`HealthCheckValidationError`] encountered.
pub fn validate_health_check_config(
    cfg: &AppHealthCheckConfig,
) -> Result<(), HealthCheckValidationError> {
    validate_health_check_method(&cfg.method)?;
    validate_health_check_scheme(&cfg.scheme)?;
    validate_health_check_host(&cfg.host)?;
    if let Some(port) = cfg.port {
        validate_health_check_port(port)?;
    }
    validate_health_check_path(&cfg.path)?;
    validate_health_check_return_code(cfg.return_code)?;
    if let Some(ref text) = cfg.response_text {
        validate_health_check_response_text(text)?;
    }
    if let Some(ref cmd) = cfg.command {
        validate_health_check_command(cmd)?;
    }
    validate_health_check_interval(cfg.interval)?;
    validate_health_check_timeout(cfg.timeout)?;
    validate_health_check_retries(cfg.retries)?;
    validate_health_check_start_period(cfg.start_period)?;

    if cfg.enabled
        && cfg.check_type == HealthCheckType::Cmd
        && cfg.command.as_deref().map(str::trim).is_none_or(str::is_empty)
    {
        return Err(HealthCheckValidationError::new(
            "health_check_command",
            "health_check_command is required when health_check_enabled is true and health_check_type is 'cmd'",
        ));
    }

    Ok(())
}

/// Single-quote a string for POSIX `sh` so arbitrary characters cannot be
/// interpreted by the shell.
fn sh_single_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Format a host for embedding in a URL (wrapping bare IPv6 literals in `[...]`).
fn format_host_for_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "localhost".to_owned();
    }
    if trimmed.contains(':') && !trimmed.starts_with('[') && !trimmed.ends_with(']') {
        format!("[{trimmed}]")
    } else {
        trimmed.to_owned()
    }
}

/// Generate a Docker container health check from stored application settings.
///
/// Returns `None` when `cfg.enabled` is `false` (or when `check_type == Cmd`
/// has no command). `fallback_port` is used when `cfg.port` is `None`; if both
/// are unset, port `80` is probed.
#[must_use]
pub fn generate_health_check(
    cfg: &AppHealthCheckConfig,
    fallback_port: Option<i32>,
) -> Option<GeneratedHealthCheck> {
    if !cfg.enabled {
        return None;
    }

    let interval_ns = i64::from(cfg.interval.max(1)).saturating_mul(NANOS_PER_SEC);
    let timeout_ns = i64::from(cfg.timeout.max(1)).saturating_mul(NANOS_PER_SEC);
    let retries = i64::from(cfg.retries.max(1));
    let start_period_ns = i64::from(cfg.start_period.max(0)).saturating_mul(NANOS_PER_SEC);

    let script = match cfg.check_type {
        HealthCheckType::Cmd => {
            let cmd = cfg.command.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
            cmd.to_owned()
        }
        HealthCheckType::Http => {
            let port =
                cfg.port.or(fallback_port).filter(|&p| (1..=65535).contains(&p)).unwrap_or(80);
            let scheme =
                if cfg.scheme.trim().eq_ignore_ascii_case("https") { "https" } else { "http" };
            let host = format_host_for_url(&cfg.host);
            let path_trimmed = cfg.path.trim();
            let path = if path_trimmed.starts_with('/') { path_trimmed } else { "/" };
            let url = format!("{scheme}://{host}:{port}{path}");

            let method_upper = cfg.method.trim().to_ascii_uppercase();
            let method = if ALLOWED_METHODS.contains(&method_upper.as_str()) {
                method_upper.as_str()
            } else {
                "GET"
            };
            let code = cfg.return_code.clamp(100, 599).to_string();
            let response_text = cfg.response_text.as_deref().filter(|s| !s.is_empty());

            build_http_probe_script(&url, method, scheme == "https", &code, response_text)
        }
    };

    Some(GeneratedHealthCheck {
        test: vec!["CMD-SHELL".to_owned(), script],
        interval_ns,
        timeout_ns,
        retries,
        start_period_ns,
    })
}

/// Build a POSIX `sh` HTTP probe script that checks exact status code and
/// optional response body substring using `curl` with a `wget` fallback.
fn build_http_probe_script(
    url: &str,
    method: &str,
    is_https: bool,
    expected_code: &str,
    response_text: Option<&str>,
) -> String {
    let q_url = sh_single_quote(url);
    let q_code = sh_single_quote(expected_code);
    let curl_tls = if is_https { " -k" } else { "" };
    let curl_method =
        if method == "HEAD" { "-I".to_owned() } else { format!("-X {}", sh_single_quote(method)) };
    let wget_tls = if is_https { " --no-check-certificate" } else { "" };
    let wget_method = if method == "HEAD" { " --spider" } else { "" };

    let (curl_cmd, wget_cmd) = response_text.map_or_else(
        || {
            (
                format!(
                    "code=$(curl -sS{curl_tls} {curl_method} -o /dev/null -w '%{{http_code}}' {q_url}) && [ \"$code\" = {q_code} ]"
                ),
                format!(
                    "code=$(wget -q -S{wget_tls}{wget_method} -O /dev/null {q_url} 2>&1 | awk '/^[[:space:]]*HTTP\\/[0-9.]+[[:space:]]+[0-9]+/{{c=$2}} END{{print c}}'); [ \"$code\" = {q_code} ]"
                ),
            )
        },
        |text| {
            let q_text = sh_single_quote(text);
            (
                format!(
                    "out=$(curl -sS{curl_tls} {curl_method} -w '\\n%{{http_code}}' {q_url}) || exit 1; code=$(printf '%s\\n' \"$out\" | tail -n 1); body=$(printf '%s\\n' \"$out\" | sed '$d'); [ \"$code\" = {q_code} ] && printf '%s\\n' \"$body\" | grep -F -q -e {q_text}"
                ),
                format!(
                    "body=$( (code=$(wget -q -S{wget_tls}{wget_method} -O - {q_url} 2>&1 1>&3 | awk '/^[[:space:]]*HTTP\\/[0-9.]+[[:space:]]+[0-9]+/{{c=$2}} END{{print c}}'); [ \"$code\" = {q_code} ]) 3>&1 ) && printf '%s\\n' \"$body\" | grep -F -q -e {q_text}"
                ),
            )
        },
    );

    format!(
        "if command -v curl >/dev/null 2>&1; then {curl_cmd}; elif command -v wget >/dev/null 2>&1; then {wget_cmd}; else exit 1; fi"
    )
}

/// Compute the Swarm `UpdateConfig.Monitor` window (in nanoseconds) for an
/// application with structured health checks enabled.
///
/// Ensures Swarm observes at least one post-healthy probe interval (and never
/// less than the 5-second baseline) before declaring a rolling update complete.
#[must_use]
pub fn swarm_update_monitor_ns(cfg: &AppHealthCheckConfig) -> i64 {
    i64::from(cfg.interval.max(1)).saturating_mul(NANOS_PER_SEC).max(DEFAULT_SWARM_MONITOR_NS)
}

/// Compute the overall deploy readiness wait timeout (in seconds) from an
/// optional Docker health check's nanosecond timings and retry count.
#[must_use]
pub fn deploy_readiness_timeout_secs(
    interval_ns: Option<i64>,
    timeout_ns: Option<i64>,
    retries: Option<i64>,
    start_period_ns: Option<i64>,
) -> u64 {
    let to_secs = |ns: Option<i64>, default: u64| -> u64 {
        ns.and_then(|v| u64::try_from(v.max(0) / NANOS_PER_SEC).ok()).unwrap_or(default)
    };
    let interval_secs = to_secs(interval_ns, 5).max(1);
    let timeout_secs = to_secs(timeout_ns, 5).max(1);
    let start_secs = to_secs(start_period_ns, 0);
    let retry_count = retries.and_then(|r| u64::try_from(r.max(1)).ok()).unwrap_or(3);

    let probe_budget = start_secs
        .saturating_add(retry_count.saturating_mul(interval_secs.saturating_add(timeout_secs)));
    probe_budget
        .saturating_add(MIN_DEPLOY_READINESS_TIMEOUT_SECS)
        .clamp(MIN_DEPLOY_READINESS_TIMEOUT_SECS, MAX_DEPLOY_READINESS_TIMEOUT_SECS)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn enabled_http() -> AppHealthCheckConfig {
        AppHealthCheckConfig { enabled: true, ..AppHealthCheckConfig::default() }
    }

    #[test]
    fn disabled_health_check_generates_nothing() {
        let cfg = AppHealthCheckConfig::default();
        assert!(generate_health_check(&cfg, Some(80)).is_none());
    }

    #[test]
    fn http_probe_checks_url_code_and_response_text() {
        let mut cfg = enabled_http();
        cfg.path = "/healthz".to_owned();
        cfg.port = Some(8080);
        cfg.return_code = 200;
        cfg.response_text = Some("ok".to_owned());
        cfg.interval = 7;
        cfg.timeout = 3;
        cfg.retries = 4;
        cfg.start_period = 9;
        let generated = generate_health_check(&cfg, Some(80)).unwrap();
        assert_eq!(generated.test[0], "CMD-SHELL");
        let script = &generated.test[1];
        assert!(script.contains("http://localhost:8080/healthz"), "{script}");
        assert!(script.contains("'200'"), "{script}");
        assert!(script.contains("grep -F -q -e 'ok'"), "{script}");
        assert_eq!(generated.interval_ns, 7_000_000_000);
        assert_eq!(generated.timeout_ns, 3_000_000_000);
        assert_eq!(generated.retries, 4);
        assert_eq!(generated.start_period_ns, 9_000_000_000);
    }

    #[test]
    fn http_probe_falls_back_to_the_internal_port_then_80() {
        let cfg = enabled_http();
        let with_fallback = generate_health_check(&cfg, Some(3000)).unwrap();
        assert!(
            with_fallback.test[1].contains("http://localhost:3000/"),
            "{}",
            with_fallback.test[1]
        );
        let bare = generate_health_check(&cfg, None).unwrap();
        assert!(bare.test[1].contains("http://localhost:80/"), "{}", bare.test[1]);
    }

    #[test]
    fn cmd_probe_uses_the_saved_command_verbatim() {
        let mut cfg = enabled_http();
        cfg.check_type = HealthCheckType::Cmd;
        cfg.command = Some("test -f /tmp/ready".to_owned());
        let generated = generate_health_check(&cfg, Some(80)).unwrap();
        assert_eq!(generated.test, vec!["CMD-SHELL".to_owned(), "test -f /tmp/ready".to_owned()]);
        cfg.command = None;
        assert!(generate_health_check(&cfg, Some(80)).is_none());
    }

    #[test]
    fn validation_rejects_bad_method_scheme_port_path_and_cmd_without_command() {
        let mut cfg = enabled_http();
        cfg.method = "FETCH".to_owned();
        assert_eq!(validate_health_check_config(&cfg).unwrap_err().field, "health_check_method");
        cfg = enabled_http();
        cfg.scheme = "ftp".to_owned();
        assert_eq!(validate_health_check_config(&cfg).unwrap_err().field, "health_check_scheme");
        cfg = enabled_http();
        cfg.port = Some(70_000);
        assert_eq!(validate_health_check_config(&cfg).unwrap_err().field, "health_check_port");
        cfg = enabled_http();
        cfg.path = "healthz".to_owned();
        assert_eq!(validate_health_check_config(&cfg).unwrap_err().field, "health_check_path");
        cfg = enabled_http();
        cfg.return_code = 99;
        assert_eq!(
            validate_health_check_config(&cfg).unwrap_err().field,
            "health_check_return_code"
        );
        cfg = enabled_http();
        cfg.check_type = HealthCheckType::Cmd;
        assert_eq!(validate_health_check_config(&cfg).unwrap_err().field, "health_check_command");
        cfg.command = Some("true".to_owned());
        assert!(validate_health_check_config(&cfg).is_ok());
    }

    #[test]
    fn swarm_monitor_and_readiness_timeout_cover_a_probe_round() {
        let mut cfg = enabled_http();
        cfg.interval = 30;
        assert_eq!(swarm_update_monitor_ns(&cfg), 30_000_000_000);
        cfg.interval = 1;
        assert_eq!(swarm_update_monitor_ns(&cfg), DEFAULT_SWARM_MONITOR_NS);
        let timeout = deploy_readiness_timeout_secs(
            Some(5_000_000_000),
            Some(5_000_000_000),
            Some(3),
            Some(5_000_000_000),
        );
        assert!(timeout >= MIN_DEPLOY_READINESS_TIMEOUT_SECS, "{timeout}");
    }
}
