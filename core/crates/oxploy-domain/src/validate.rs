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
// URL validation (http/https only)
// ---------------------------------------------------------------------------

/// Validate that a URL string uses either `http://` or `https://` scheme.
///
/// Empty strings are accepted (treated as "not set" / `None`). Non-empty strings
/// that do not start with `http://` or `https://` are rejected.
///
/// Matches Dokploy's `safeUrl` Zod refinement in
/// `dokploy/packages/server/src/db/schema/web-server-settings.ts`.
#[instrument(skip_all)]
pub fn validate_safe_url(url: &str) -> Result<(), DomainError> {
    if url.is_empty() {
        return Ok(());
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Ok(())
    } else {
        Err(DomainError::InvalidUrl(url.into()))
    }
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

    // -- validate_safe_url tests --

    #[test]
    fn valid_safe_urls() {
        assert!(validate_safe_url("").is_ok());
        assert!(validate_safe_url("https://example.com/logo.svg").is_ok());
        assert!(validate_safe_url("http://example.com/favicon.ico").is_ok());
        assert!(validate_safe_url("HTTPS://UPPERCASE.COM").is_ok());
    }

    #[test]
    fn invalid_safe_urls() {
        assert!(validate_safe_url("ftp://files.example.com").is_err());
        assert!(validate_safe_url("javascript:alert(1)").is_err());
        assert!(validate_safe_url("//no-scheme.com").is_err());
        assert!(validate_safe_url("data:text/html,<h1>hi</h1>").is_err());
    }

    // -- WebSocket log parameter validation (mirrors dokploy wss/utils.ts) --

    /// Validate the `tail` parameter for docker logs.
    ///
    /// Only allows non-negative integers up to 10000. Prevents command injection.
    ///
    /// Maps to: dokploy/apps/dokploy/server/wss/utils.ts `isValidTail`
    #[must_use]
    pub fn is_valid_tail(tail: &str) -> bool {
        tail.parse::<u32>().is_ok_and(|n| n <= 10000)
    }

    /// Validate the `since` parameter for docker logs.
    ///
    /// Accepts `"all"` or a duration string like `5s`, `10m`, `1h`, `2d`.
    /// Prevents command injection.
    ///
    /// Maps to: dokploy/apps/dokploy/server/wss/utils.ts `isValidSince`
    #[must_use]
    pub fn is_valid_since(since: &str) -> bool {
        since == "all" || regex_pattern_duration(since)
    }

    fn regex_pattern_duration(s: &str) -> bool {
        let bytes = s.as_bytes();
        if bytes.len() < 2 {
            return false;
        }
        let suffix = bytes[bytes.len() - 1];
        if !matches!(suffix, b's' | b'm' | b'h' | b'd') {
            return false;
        }
        bytes[..bytes.len() - 1].iter().all(|b| b.is_ascii_digit())
    }

    /// Validate the `search` parameter for log filtering.
    ///
    /// Only allows alphanumeric, space, dot, underscore, hyphen (max 500 chars).
    /// Rejects shell metacharacters (`$`, `` ` ``, `'`, `"`, `;`, `|`, `&`).
    ///
    /// Maps to: dokploy/apps/dokploy/server/wss/utils.ts `isValidSearch`
    #[must_use]
    pub fn is_valid_search(search: &str) -> bool {
        search.len() <= 500 && search.bytes().all(|b| {
            b.is_ascii_alphanumeric() || b == b' ' || b == b'.' || b == b'_' || b == b'-'
        })
    }

    /// Validate a Docker container ID or name.
    ///
    /// Accepts hex strings (12-64 chars) or container names
    /// (alphanumeric, underscore, hyphen, dot; max 128 chars).
    ///
    /// Maps to: dokploy/apps/dokploy/server/wss/utils.ts `isValidContainerId`
    #[must_use]
    pub fn is_valid_container_id(id: &str) -> bool {
        if id.len() >= 12 && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return true;
        }
        if id.is_empty() || id.len() > 128 {
            return false;
        }
        let mut chars = id.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !first.is_ascii_alphanumeric() {
            return false;
        }
        chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
    }

    // -- isValidTail tests --

    #[test]
    fn valid_tail_numeric() {
        assert!(is_valid_tail("0"));
        assert!(is_valid_tail("1"));
        assert!(is_valid_tail("100"));
        assert!(is_valid_tail("10000"));
    }

    #[test]
    fn invalid_tail_above_max() {
        assert!(!is_valid_tail("10001"));
        assert!(!is_valid_tail("99999"));
    }

    #[test]
    fn invalid_tail_non_numeric() {
        assert!(!is_valid_tail(""));
        assert!(!is_valid_tail("abc"));
        assert!(!is_valid_tail("10a"));
        assert!(!is_valid_tail("-1"));
    }

    #[test]
    fn invalid_tail_command_injection() {
        assert!(!is_valid_tail("10; whoami; #"));
        assert!(!is_valid_tail("100 | cat /etc/passwd"));
        assert!(!is_valid_tail("$(id)"));
        assert!(!is_valid_tail("`id`"));
        assert!(!is_valid_tail("100\nid"));
        assert!(!is_valid_tail("100 && id"));
        assert!(!is_valid_tail("100; env | grep DATABASE"));
    }

    // -- isValidSince tests --

    #[test]
    fn valid_since_all() {
        assert!(is_valid_since("all"));
    }

    #[test]
    fn valid_since_duration() {
        assert!(is_valid_since("5s"));
        assert!(is_valid_since("10m"));
        assert!(is_valid_since("1h"));
        assert!(is_valid_since("2d"));
        assert!(is_valid_since("0s"));
        assert!(is_valid_since("999d"));
    }

    #[test]
    fn invalid_since_format() {
        assert!(!is_valid_since(""));
        assert!(!is_valid_since("5"));
        assert!(!is_valid_since("s"));
        assert!(!is_valid_since("5x"));
        assert!(!is_valid_since("5sec"));
        assert!(!is_valid_since("5 m"));
    }

    #[test]
    fn invalid_since_command_injection() {
        assert!(!is_valid_since("5s; whoami"));
        assert!(!is_valid_since("all; id"));
        assert!(!is_valid_since("1m$(id)"));
        assert!(!is_valid_since("1m | cat /etc/passwd"));
    }

    // -- isValidSearch tests --

    #[test]
    fn valid_search_empty() {
        assert!(is_valid_search(""));
    }

    #[test]
    fn valid_search_alphanumeric_and_special() {
        assert!(is_valid_search("error"));
        assert!(is_valid_search("foo bar"));
        assert!(is_valid_search("a-zA-Z0-9_.-"));
    }

    #[test]
    fn invalid_search_too_long() {
        assert!(!is_valid_search(&"a".repeat(501)));
        assert!(is_valid_search(&"a".repeat(500)));
    }

    #[test]
    fn invalid_search_control_characters() {
        assert!(!is_valid_search("foo\nbar"));
        assert!(!is_valid_search("foo\rbar"));
        assert!(!is_valid_search("\x00"));
        assert!(!is_valid_search("a\x19b"));
    }

    #[test]
    fn invalid_search_command_injection() {
        assert!(!is_valid_search("$(whoami)"));
        assert!(!is_valid_search("`id`"));
        assert!(!is_valid_search("'$(whoami)'"));
        assert!(!is_valid_search("error'"));
        assert!(!is_valid_search("'; whoami; #"));
        assert!(!is_valid_search("error; id"));
        assert!(!is_valid_search("a|b"));
        assert!(!is_valid_search("error\""));
        assert!(!is_valid_search("a&b"));
    }

    // -- isValidContainerId tests --

    #[test]
    fn valid_container_id_hex() {
        assert!(is_valid_container_id(&"a".repeat(12)));
        assert!(is_valid_container_id("abc123def456"));
        assert!(is_valid_container_id(&"a".repeat(64)));
    }

    #[test]
    fn valid_container_id_names() {
        assert!(is_valid_container_id("my-container"));
        assert!(is_valid_container_id("app_1"));
        assert!(is_valid_container_id("service.name"));
    }

    #[test]
    fn invalid_container_id_command_injection() {
        assert!(!is_valid_container_id("dummy; whoami"));
        assert!(!is_valid_container_id("$(id)"));
        assert!(!is_valid_container_id("`id`"));
        assert!(!is_valid_container_id("container|cat /etc/passwd"));
        assert!(!is_valid_container_id("x; env | grep DATABASE"));
    }
}
