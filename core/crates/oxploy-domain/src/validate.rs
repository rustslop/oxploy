//! Domain validation functions for user-supplied values.
//!
//! Pure predicates that return `Result<(), DomainError>`. No I/O.

use crate::error::DomainError;
use tracing::instrument;

// ---------------------------------------------------------------------------
// Hostname / Domain
// ---------------------------------------------------------------------------

/// Validate a hostname per RFC 1123 (letters, digits, hyphens; no leading/trailing hyphen).
#[instrument(skip_all)]
pub fn validate_hostname(host: &str) -> Result<(), DomainError> {
    if host.is_empty() || host.len() > 253 {
        return Err(DomainError::InvalidDomain(host.into()));
    }
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(DomainError::InvalidDomain(host.into()));
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err(DomainError::InvalidDomain(host.into()));
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(DomainError::InvalidDomain(host.into()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Application name (Docker-safe slug)
// ---------------------------------------------------------------------------

/// Validate an application/service name: lowercase alphanumeric, hyphens, dots.
/// Must start with a letter or digit.
#[instrument(skip_all)]
pub fn validate_app_name(name: &str) -> Result<(), DomainError> {
    if name.is_empty() || name.len() > 128 {
        return Err(DomainError::InvalidAppName(name.into()));
    }
    if !name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return Err(DomainError::InvalidAppName(name.into()));
    }
    if !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.') {
        return Err(DomainError::InvalidAppName(name.into()));
    }
    if is_panel_container(name) {
        return Err(DomainError::ReservedAppName(name.into()));
    }
    Ok(())
}

const PANEL_CONTAINERS: [&str; 9] = [
    "oxploy",
    "oxploy-agent",
    "oxploy-caddy",
    "oxploy-cloudflared",
    "oxploy-forward-auth",
    "oxploy-log-drain",
    "oxploy-postgres",
    "oxploy-telemetry",
    "oxploy-traefik",
];

/// Whether `name` is a container or compose project of the panel itself.
#[must_use]
pub fn is_panel_container(name: &str) -> bool {
    PANEL_CONTAINERS.contains(&name)
}

// ---------------------------------------------------------------------------
// Docker network name
// ---------------------------------------------------------------------------

/// Built-in Docker daemon system networks that cannot be managed or targeted.
pub const SYSTEM_DOCKER_NETWORKS: &[&str] = &["bridge", "host", "none", "docker_gwbridge"];

/// Return `true` when `name` is one of Docker's built-in system networks.
#[must_use]
pub fn is_system_docker_network(name: &str) -> bool {
    SYSTEM_DOCKER_NETWORKS.contains(&name)
}

/// Validate a Docker network name: 1–100 chars, starts with ASCII alphanumeric,
/// contains only ASCII alphanumeric, `.`, `-`, or `_`, and is not a built-in
/// system network.
///
/// # Errors
///
/// Returns a human-readable validation message when the name is invalid.
pub fn validate_docker_network_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 100 {
        return Err("Docker network name must be between 1 and 100 characters".to_owned());
    }
    if !name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return Err("Docker network name must start with an alphanumeric character".to_owned());
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Err(
            "Docker network name may only contain letters, digits, '.', '-', and '_'".to_owned()
        );
    }
    if is_system_docker_network(name) {
        return Err(format!("'{name}' is a built-in Docker system network and cannot be targeted"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Port
// ---------------------------------------------------------------------------

/// Validate a TCP/UDP port number (1–65535).
#[instrument(skip_all)]
pub fn validate_port(port: u16) -> Result<(), DomainError> {
    if port == 0 {
        return Err(DomainError::InvalidDomain(format!("port {port} is out of range")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Cron expression (basic sanity check)
// ---------------------------------------------------------------------------

/// Validate a 5-field cron expression (minute hour day-of-month month day-of-week).
#[instrument(skip_all)]
pub fn validate_cron(expr: &str) -> Result<(), DomainError> {
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(DomainError::InvalidCronExpression(format!(
            "expected 5 fields, got {}: {expr}",
            fields.len()
        )));
    }
    let ranges: [(u32, u32); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 6)];
    for (i, (field, (lo, hi))) in fields.iter().zip(ranges).enumerate() {
        validate_cron_field(field, lo, hi, i == 4).map_err(|e| {
            DomainError::InvalidCronExpression(format!("field {i}: {e} in \"{expr}\""))
        })?;
    }
    Ok(())
}

/// Validate a single cron field. Allows `*`, ranges `a-b`, steps `a/b`, and lists `a,b`.
fn validate_cron_field(field: &str, lo: u32, hi: u32, is_dow: bool) -> Result<(), String> {
    if field == "*" {
        return Ok(());
    }
    for part in field.split(',') {
        let step_parts: Vec<&str> = part.split('/').collect();
        if step_parts.len() > 2 {
            return Err(format!("too many '/' in \"{part}\""));
        }
        let range_str = step_parts[0];
        if range_str != "*" {
            let bounds: Vec<&str> = range_str.split('-').collect();
            match bounds.len() {
                1 => {
                    let v = parse_cron_value(bounds[0], is_dow)?;
                    cron_value_in_range(v, lo, hi)?;
                }
                2 => {
                    let a = parse_cron_value(bounds[0], is_dow)?;
                    let b = parse_cron_value(bounds[1], is_dow)?;
                    cron_value_in_range(a, lo, hi)?;
                    cron_value_in_range(b, lo, hi)?;
                    if a > b {
                        return Err(format!("range start {a} > end {b}"));
                    }
                }
                _ => return Err(format!("invalid range \"{range_str}\"")),
            }
        }
        if step_parts.len() == 2 {
            let step: u32 =
                step_parts[1].parse().map_err(|_| format!("invalid step \"{}\"", step_parts[1]))?;
            if step == 0 {
                return Err("step cannot be 0".into());
            }
        }
    }
    Ok(())
}

/// Parse a cron field value, handling day-of-week names (sun–sat).
fn parse_cron_value(s: &str, is_dow: bool) -> Result<u32, String> {
    if is_dow {
        let lower = s.to_ascii_lowercase();
        let dow_map =
            [("sun", 0), ("mon", 1), ("tue", 2), ("wed", 3), ("thu", 4), ("fri", 5), ("sat", 6)];
        for (name, val) in dow_map {
            if lower == name {
                return Ok(val);
            }
        }
    }
    s.parse().map_err(|_| format!("invalid value \"{s}\""))
}

fn cron_value_in_range(v: u32, lo: u32, hi: u32) -> Result<(), String> {
    if v < lo || v > hi { Err(format!("value {v} out of range {lo}-{hi}")) } else { Ok(()) }
}

// ---------------------------------------------------------------------------
// Email (basic structural check)
// ---------------------------------------------------------------------------

/// Validate an email address has exactly one `@` with non-empty local and domain parts.
#[instrument(skip_all)]
pub fn validate_email(email: &str) -> Result<(), DomainError> {
    let parts: Vec<&str> = email.rsplitn(2, '@').collect();
    if parts.len() != 2 {
        return Err(DomainError::InvalidDomain(format!("invalid email: {email}")));
    }
    let (domain, local) = (parts[0], parts[1]);
    if local.is_empty() || domain.is_empty() {
        return Err(DomainError::InvalidDomain(format!("invalid email: {email}")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Docker image reference
// ---------------------------------------------------------------------------

/// Validate a Docker image reference: `[registry/]name[:tag][@digest]`.
#[instrument(skip_all)]
pub fn validate_docker_image(image: &str) -> Result<(), DomainError> {
    if image.is_empty() {
        return Err(DomainError::InvalidDomain("empty image reference".into()));
    }
    // Strip digest
    let without_digest = image.split('@').next().unwrap_or(image);
    // Strip tag
    let (name_part, tag) = match without_digest.rsplit_once(':') {
        Some((n, t)) if !t.contains('/') => (n, Some(t)),
        _ => (without_digest, None),
    };
    if let Some(t) = tag
        && (t.is_empty() || t.len() > 128)
    {
        return Err(DomainError::InvalidDomain(format!("invalid tag in: {image}")));
    }
    // Validate name components (registry/path:port/name)
    let components: Vec<&str> = name_part.split('/').collect();
    for comp in &components {
        if comp.is_empty() || comp.len() > 128 {
            return Err(DomainError::InvalidDomain(format!("invalid image: {image}")));
        }
        if !comp
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' || c == ':')
        {
            return Err(DomainError::InvalidDomain(format!("invalid image: {image}")));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_hostnames() {
        assert!(validate_hostname("example.com").is_ok());
        assert!(validate_hostname("sub.domain.example.com").is_ok());
        assert!(validate_hostname("a.io").is_ok());
        assert!(validate_hostname("my-host.local").is_ok());
    }

    #[test]
    fn invalid_hostnames() {
        assert!(validate_hostname("").is_err());
        assert!(validate_hostname("-leading.com").is_err());
        assert!(validate_hostname("trailing-.com").is_err());
        assert!(validate_hostname("has space.com").is_err());
        assert!(validate_hostname("a".repeat(254).leak()).is_err());
    }

    #[test]
    fn valid_app_names() {
        assert!(validate_app_name("my-app").is_ok());
        assert!(validate_app_name("app.v2").is_ok());
        assert!(validate_app_name("web").is_ok());
    }

    #[test]
    fn invalid_app_names() {
        assert!(validate_app_name("").is_err());
        assert!(validate_app_name("-start").is_err());
        assert!(validate_app_name("UPPER").is_err());
        assert!(validate_app_name("has space").is_err());
        assert!(validate_app_name("a/b").is_err());
        assert!(validate_app_name("oxploy").is_err());
        assert!(validate_app_name("oxploy-postgres").is_err());
        assert!(validate_app_name("oxploy-docs").is_ok());
    }

    #[test]
    fn valid_ports() {
        assert!(validate_port(1).is_ok());
        assert!(validate_port(80).is_ok());
        assert!(validate_port(443).is_ok());
        assert!(validate_port(65535).is_ok());
    }

    #[test]
    fn invalid_port() {
        assert!(validate_port(0).is_err());
    }

    #[test]
    fn valid_cron_expressions() {
        assert!(validate_cron("* * * * *").is_ok());
        assert!(validate_cron("0 2 * * *").is_ok());
        assert!(validate_cron("*/5 * * * *").is_ok());
        assert!(validate_cron("0 0 1,15 * *").is_ok());
        assert!(validate_cron("0 0 * * mon-fri").is_ok());
        assert!(validate_cron("30 4 1-15/2 * sun").is_ok());
    }

    #[test]
    fn invalid_cron_expressions() {
        assert!(validate_cron("* * *").is_err());
        assert!(validate_cron("60 * * * *").is_err());
        assert!(validate_cron("0 24 * * *").is_err());
        assert!(validate_cron("* * * * * *").is_err());
        assert!(validate_cron("abc * * * *").is_err());
    }

    #[test]
    fn valid_emails() {
        assert!(validate_email("user@example.com").is_ok());
        assert!(validate_email("a@b.io").is_ok());
        assert!(validate_email("user+tag@domain.org").is_ok());
    }

    #[test]
    fn invalid_emails() {
        assert!(validate_email("").is_err());
        assert!(validate_email("no-at-sign").is_err());
        assert!(validate_email("@domain.com").is_err());
        assert!(validate_email("user@").is_err());
    }

    #[test]
    fn valid_docker_images() {
        assert!(validate_docker_image("nginx").is_ok());
        assert!(validate_docker_image("nginx:latest").is_ok());
        assert!(validate_docker_image("registry.io/nginx:1.25").is_ok());
        assert!(validate_docker_image("my-registry:5000/app:v2").is_ok());
        assert!(validate_docker_image("nginx@sha256:abc123").is_ok());
    }

    #[test]
    fn invalid_docker_images() {
        assert!(validate_docker_image("").is_err());
        assert!(validate_docker_image("has space:v1").is_err());
    }
}
