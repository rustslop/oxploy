//! Build option validation and Dockerfile helpers for Coolify-parity build
//! settings (P05.S03: SRC-005, BLD-011, BLD-013..BLD-017).
//!
//! Pure domain logic with no I/O.

use std::collections::BTreeSet;
use std::fmt;

use crate::validate::validate_docker_image;

/// Default static web server base image when `static_image` is unset.
pub const DEFAULT_STATIC_IMAGE: &str = "nginx:alpine";

/// Maximum length of a Docker image reference for `static_image`.
const MAX_STATIC_IMAGE_LEN: usize = 256;

/// Maximum length of an install, build, or start command override.
const MAX_COMMAND_OVERRIDE_LEN: usize = 4096;

/// Maximum byte length of a custom nginx configuration.
const MAX_NGINX_CONFIG_BYTES: usize = 256 * 1024;

/// Maximum byte length of an inline Dockerfile.
const MAX_DOCKERFILE_CONTENT_BYTES: usize = 512 * 1024;

/// Validation error naming the offending request field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildOptionValidationError {
    /// Request field name in `snake_case`.
    pub field: &'static str,
    /// Human-readable validation message.
    pub message: String,
}

impl BuildOptionValidationError {
    /// Construct a new field validation error.
    #[must_use]
    pub fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self { field, message: message.into() }
    }
}

impl fmt::Display for BuildOptionValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for BuildOptionValidationError {}

/// Static web server family inferred from a `static_image` reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StaticServerKind {
    /// Nginx (default, e.g. `nginx:alpine`, `nginx:1.27-alpine`, custom nginx images).
    Nginx,
    /// Caddy (e.g. `caddy:alpine`, `caddy:2-alpine`).
    Caddy,
    /// Apache HTTP Server (e.g. `httpd:alpine`, `httpd:2.4-alpine`).
    Httpd,
}

/// Validate a `static_image` value.
///
/// An empty or whitespace-only string normalizes to `None` (meaning use
/// [`DEFAULT_STATIC_IMAGE`]). Non-empty values must be safe, single-token
/// Docker image references suitable for a `FROM` line without Dockerfile
/// injection.
///
/// # Errors
///
/// Returns [`BuildOptionValidationError`] when the image reference is too long,
/// contains forbidden characters, or fails [`validate_docker_image`].
pub fn validate_static_image(raw: &str) -> Result<Option<String>, BuildOptionValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_STATIC_IMAGE_LEN {
        return Err(BuildOptionValidationError::new(
            "static_image",
            format!("static_image must be at most {MAX_STATIC_IMAGE_LEN} characters"),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | ':' | '@'))
    {
        return Err(BuildOptionValidationError::new(
            "static_image",
            "static_image contains invalid characters (expected a Docker image reference like nginx:alpine)",
        ));
    }
    validate_docker_image(trimmed).map_err(|e| {
        BuildOptionValidationError::new("static_image", format!("invalid static_image: {e}"))
    })?;
    Ok(Some(trimmed.to_owned()))
}

/// Infer the static server family from a validated `static_image` reference.
#[must_use]
pub fn classify_static_image(image: &str) -> StaticServerKind {
    let without_digest = image.split('@').next().unwrap_or(image);
    let last_segment = without_digest.rsplit('/').next().unwrap_or(without_digest);
    let repo_name = match last_segment.split_once(':') {
        Some((name, _)) => name,
        None => last_segment,
    };
    match repo_name.to_ascii_lowercase().as_str() {
        "caddy" => StaticServerKind::Caddy,
        "httpd" | "apache" => StaticServerKind::Httpd,
        _ => StaticServerKind::Nginx,
    }
}

/// Validate `install_command`, `build_command`, or `start_command`.
///
/// Empty or whitespace-only values normalize to `None`.
///
/// # Errors
///
/// Returns [`BuildOptionValidationError`] when the command contains NUL bytes
/// or exceeds the maximum allowed length.
pub fn validate_build_command_override(
    field: &'static str,
    raw: &str,
) -> Result<Option<String>, BuildOptionValidationError> {
    if raw.contains('\0') {
        return Err(BuildOptionValidationError::new(
            field,
            format!("{field} must not contain NUL bytes"),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_COMMAND_OVERRIDE_LEN {
        return Err(BuildOptionValidationError::new(
            field,
            format!("{field} must be at most {MAX_COMMAND_OVERRIDE_LEN} characters"),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

/// Validate `custom_nginx_configuration`.
///
/// Empty or whitespace-only values normalize to `None`. Preserves internal
/// formatting and line breaks so `nginx -t` reports accurate line numbers.
///
/// # Errors
///
/// Returns [`BuildOptionValidationError`] when the configuration contains NUL
/// bytes or exceeds the size limit.
pub fn validate_custom_nginx_configuration(
    raw: &str,
) -> Result<Option<String>, BuildOptionValidationError> {
    if raw.contains('\0') {
        return Err(BuildOptionValidationError::new(
            "custom_nginx_configuration",
            "custom_nginx_configuration must not contain NUL bytes",
        ));
    }
    if raw.trim().is_empty() {
        return Ok(None);
    }
    if raw.len() > MAX_NGINX_CONFIG_BYTES {
        return Err(BuildOptionValidationError::new(
            "custom_nginx_configuration",
            format!("custom_nginx_configuration must be at most {MAX_NGINX_CONFIG_BYTES} bytes"),
        ));
    }
    Ok(Some(raw.to_owned()))
}

/// Validate `dockerfile_content` for inline Dockerfile deployments.
///
/// Empty or whitespace-only values normalize to `None`.
///
/// # Errors
///
/// Returns [`BuildOptionValidationError`] when the content contains NUL bytes
/// or exceeds the size limit.
pub fn validate_dockerfile_content(
    raw: &str,
) -> Result<Option<String>, BuildOptionValidationError> {
    if raw.contains('\0') {
        return Err(BuildOptionValidationError::new(
            "dockerfile_content",
            "dockerfile_content must not contain NUL bytes",
        ));
    }
    if raw.trim().is_empty() {
        return Ok(None);
    }
    if raw.len() > MAX_DOCKERFILE_CONTENT_BYTES {
        return Err(BuildOptionValidationError::new(
            "dockerfile_content",
            format!("dockerfile_content must be at most {MAX_DOCKERFILE_CONTENT_BYTES} bytes"),
        ));
    }
    Ok(Some(raw.to_owned()))
}

/// Ensure `custom_nginx_configuration` is only combined with an nginx-family
/// static server image.
///
/// # Errors
///
/// Returns [`BuildOptionValidationError`] on `custom_nginx_configuration` when
/// `static_image` selects Caddy or Apache httpd.
pub fn validate_static_config_compatibility(
    static_image: Option<&str>,
    custom_nginx_configuration: Option<&str>,
) -> Result<(), BuildOptionValidationError> {
    if custom_nginx_configuration.is_some_and(|c| !c.trim().is_empty()) {
        let image =
            static_image.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(DEFAULT_STATIC_IMAGE);
        if classify_static_image(image) != StaticServerKind::Nginx {
            return Err(BuildOptionValidationError::new(
                "custom_nginx_configuration",
                format!(
                    "custom_nginx_configuration requires an nginx static image (got '{image}')"
                ),
            ));
        }
    }
    Ok(())
}

/// Return `true` when `name` is a valid Dockerfile `ARG` identifier
/// (`[A-Za-z_][A-Za-z0-9_]*`).
#[must_use]
pub fn is_valid_dockerfile_arg_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Inject `ARG <name>` declarations right after every top-level `FROM`
/// instruction in a Dockerfile.
///
/// Invalid identifier names are skipped so arbitrary Dockerfile instructions
/// can never be injected. Keys are deduplicated and emitted in sorted order.
/// Multi-line `FROM` instructions (using `\` line continuation) and BuildKit
/// heredoc blocks are respected.
#[must_use]
pub fn inject_build_args_into_dockerfile(dockerfile: &str, arg_keys: &[String]) -> String {
    let valid_keys: BTreeSet<&str> =
        arg_keys.iter().map(String::as_str).filter(|k| is_valid_dockerfile_arg_name(k)).collect();
    if valid_keys.is_empty() {
        return dockerfile.to_owned();
    }

    let trailing_newline = dockerfile.ends_with('\n');
    let lines: Vec<&str> = dockerfile.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + valid_keys.len() * 2);

    let mut active_heredoc: Option<(String, bool)> = None;
    let mut in_from_continuation = false;

    for line in lines {
        if let Some((ref delimiter, strip_tabs)) = active_heredoc {
            out.push(line.to_owned());
            let candidate = if strip_tabs { line.trim_start_matches('\t') } else { line };
            if candidate.trim_end_matches('\r') == delimiter {
                active_heredoc = None;
            }
            continue;
        }

        out.push(line.to_owned());

        let clean = line.trim_end_matches('\r');
        let trimmed = clean.trim_start();
        let continues = clean.trim_end_matches([' ', '\t']).ends_with('\\');

        if in_from_continuation {
            if !continues {
                in_from_continuation = false;
                for key in &valid_keys {
                    out.push(format!("ARG {key}"));
                }
            }
            continue;
        }

        if is_from_instruction(trimmed) {
            if continues {
                in_from_continuation = true;
            } else {
                for key in &valid_keys {
                    out.push(format!("ARG {key}"));
                }
            }
            continue;
        }

        if !trimmed.starts_with('#')
            && let Some(heredoc) = detect_heredoc_opener(trimmed)
        {
            active_heredoc = Some(heredoc);
        }
    }

    if in_from_continuation {
        for key in &valid_keys {
            out.push(format!("ARG {key}"));
        }
    }

    let mut result = out.join("\n");
    if trailing_newline {
        result.push('\n');
    }
    result
}

/// Check whether a trimmed Dockerfile line starts a `FROM` instruction.
fn is_from_instruction(trimmed: &str) -> bool {
    if trimmed.len() < 5 {
        return false;
    }
    let Some(prefix) = trimmed.get(..4) else {
        return false;
    };
    let Some(next) = trimmed.as_bytes().get(4) else {
        return false;
    };
    prefix.eq_ignore_ascii_case("FROM") && next.is_ascii_whitespace()
}

/// Detect a BuildKit heredoc opener (`<<EOF`, `<<-EOF`, `<<'EOF'`, `<<"EOF"`)
/// on a Dockerfile instruction line.
fn detect_heredoc_opener(line: &str) -> Option<(String, bool)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'<' {
            let mut j = i + 2;
            let strip_tabs = if bytes.get(j) == Some(&b'-') {
                j += 1;
                true
            } else {
                false
            };
            let rest = line.get(j..)?;
            let delim = match (rest.strip_prefix('\''), rest.strip_prefix('"')) {
                (Some(inner), _) => inner.split('\'').next().unwrap_or(""),
                (_, Some(inner)) => inner.split('"').next().unwrap_or(""),
                (None, None) => {
                    rest.split(|c: char| c.is_ascii_whitespace() || c == ';').next().unwrap_or("")
                }
            };
            if !delim.is_empty()
                && delim.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                return Some((delim.to_owned(), strip_tabs));
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    fn ok<T>(result: Result<T, BuildOptionValidationError>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => {
                assert!(error.message.is_empty(), "{error}");
                unreachable!()
            }
        }
    }

    use super::*;

    #[test]
    fn build_options_static_image_validation_and_classification() {
        assert_eq!(ok(validate_static_image("  ")), None);
        assert_eq!(ok(validate_static_image("nginx:alpine")), Some("nginx:alpine".to_owned()));
        assert_eq!(classify_static_image("nginx:1.27-alpine"), StaticServerKind::Nginx);
        assert_eq!(classify_static_image("caddy:2-alpine"), StaticServerKind::Caddy);
        assert_eq!(classify_static_image("docker.io/library/httpd:2.4"), StaticServerKind::Httpd);
        assert_eq!(classify_static_image("ghcr.io/acme/my-nginx-fork:1"), StaticServerKind::Nginx);
        assert!(
            validate_static_image("nginx:alpine; rm -rf /").is_err(),
            "shell metacharacters are refused"
        );
        assert!(validate_static_image("UPPER:tag with space").is_err());
    }

    #[test]
    fn build_options_custom_nginx_needs_an_nginx_image() {
        let config = "server { listen 80; }";
        assert!(validate_static_config_compatibility(Some("nginx:alpine"), Some(config)).is_ok());
        assert!(
            validate_static_config_compatibility(None, Some(config)).is_ok(),
            "the default image is nginx"
        );
        let refused = validate_static_config_compatibility(Some("caddy:2"), Some(config));
        assert!(refused.is_err(), "caddy refuses nginx config");
        let error = match refused {
            Err(error) => error,
            Ok(()) => BuildOptionValidationError::new(
                "custom_nginx_configuration",
                "caddy refuses nginx config",
            ),
        };
        assert_eq!(error.field, "custom_nginx_configuration");
        assert!(validate_static_config_compatibility(Some("caddy:2"), None).is_ok());
    }

    #[test]
    fn build_options_command_overrides_and_contents_are_validated() {
        assert_eq!(
            ok(validate_build_command_override("build_command", "  make all ")),
            Some("make all".to_owned())
        );
        assert_eq!(ok(validate_build_command_override("build_command", "  ")), None);
        assert!(validate_build_command_override("build_command", "bad\0cmd").is_err());
        assert_eq!(
            ok(validate_dockerfile_content("FROM busybox\n")),
            Some("FROM busybox\n".to_owned())
        );
        assert_eq!(ok(validate_dockerfile_content("   ")), None);
        assert!(validate_dockerfile_content("bad\0content").is_err());
        assert_eq!(ok(validate_custom_nginx_configuration("  \n")), None);
    }

    #[test]
    fn build_options_inject_build_args_after_every_from() {
        let dockerfile = "FROM busybox:1.37 AS base\nRUN echo hi\nFROM alpine\nCMD [\"/bin/sh\"]\n";
        let injected = inject_build_args_into_dockerfile(
            dockerfile,
            &["TOKEN".to_owned(), "MODE".to_owned(), "TOKEN".to_owned()],
        );
        assert_eq!(
            injected.matches("ARG MODE\nARG TOKEN").count(),
            2,
            "both stages declare both args, sorted once: {injected}"
        );
        let plain = inject_build_args_into_dockerfile(dockerfile, &[]);
        assert_eq!(plain, dockerfile, "no keys, no change");
    }

    #[test]
    fn build_options_inject_skips_invalid_names_and_heredocs() {
        let dockerfile = "FROM busybox\nRUN <<EOF\nFROM not-a-stage\nEOF\n";
        let injected = inject_build_args_into_dockerfile(
            dockerfile,
            &["GOOD_KEY".to_owned(), "bad-key".to_owned(), "9BAD".to_owned()],
        );
        assert!(injected.contains("ARG GOOD_KEY"), "{injected}");
        assert!(!injected.contains("bad-key"));
        assert!(!injected.contains("9BAD"));
        assert_eq!(
            injected.matches("ARG GOOD_KEY").count(),
            1,
            "the heredoc FROM is not a stage: {injected}"
        );
    }

    #[test]
    fn build_options_inject_after_multiline_from() {
        let dockerfile = "FROM --platform=linux/amd64 busybox \\\n  AS base\nRUN echo hi\n";
        let injected = inject_build_args_into_dockerfile(dockerfile, &["TOKEN".to_owned()]);
        assert!(injected.contains("AS base\nARG TOKEN"), "{injected}");
    }
}
