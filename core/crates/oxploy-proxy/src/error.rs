//! Reverse proxy error types.

use std::path::PathBuf;

use crate::ProxyType;

/// Errors produced by reverse proxy operations.
#[derive(Debug, thiserror::Error)]
pub enum ProxyError {
    /// An I/O error occurred.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A YAML serialization/deserialization error.
    #[error("YAML error: {0}")]
    Yaml(String),
    /// A config file was not found.
    #[error("Config not found: {0}")]
    ConfigNotFound(PathBuf),
    /// An invalid domain or path was provided.
    #[error("Invalid proxy config: {0}")]
    InvalidConfig(String),
    /// The proxy cannot honour an option of the routes it was asked to render.
    #[error("{1} does not support {0}")]
    Unsupported(&'static str, ProxyType),
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;

    // ── Variant construction ──────────────────────────────────────────────

    #[test]
    fn io_variant_wraps_io_error() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file missing");
        let proxy_err = ProxyError::Io(io_err);
        assert!(matches!(proxy_err, ProxyError::Io(_)));
    }

    #[test]
    fn yaml_variant_stores_message() {
        let err = ProxyError::Yaml("bad mapping".into());
        assert!(matches!(err, ProxyError::Yaml(ref msg) if msg == "bad mapping"));
    }

    #[test]
    fn config_not_found_variant_stores_path() {
        let path = PathBuf::from("/etc/oxploy/traefik/traefik.yml");
        let err = ProxyError::ConfigNotFound(path.clone());
        assert!(matches!(err, ProxyError::ConfigNotFound(ref p) if p == &path));
    }

    #[test]
    fn invalid_config_variant_stores_message() {
        let err = ProxyError::InvalidConfig("empty domain".into());
        assert!(matches!(err, ProxyError::InvalidConfig(ref msg) if msg == "empty domain"));
    }

    // ── Display impl ──────────────────────────────────────────────────────

    #[test]
    fn display_io() {
        let io_err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access denied");
        let err = ProxyError::Io(io_err);
        let msg = format!("{err}");
        assert!(msg.contains("I/O error"), "got: {msg}");
        assert!(msg.contains("access denied"), "got: {msg}");
    }

    #[test]
    fn display_yaml() {
        let err = ProxyError::Yaml("unexpected token".into());
        let msg = format!("{err}");
        assert_eq!(msg, "YAML error: unexpected token");
    }

    #[test]
    fn display_config_not_found() {
        let err = ProxyError::ConfigNotFound(PathBuf::from("/tmp/missing.yml"));
        let msg = format!("{err}");
        assert_eq!(msg, "Config not found: /tmp/missing.yml");
    }

    #[test]
    fn display_invalid_config() {
        let err = ProxyError::InvalidConfig("bad port".into());
        let msg = format!("{err}");
        assert_eq!(msg, "Invalid proxy config: bad port");
    }

    #[test]
    fn display_empty_messages() {
        let yaml_err = ProxyError::Yaml(String::new());
        assert_eq!(format!("{yaml_err}"), "YAML error: ");

        let cfg_err = ProxyError::InvalidConfig(String::new());
        assert_eq!(format!("{cfg_err}"), "Invalid proxy config: ");
    }

    // ── From<std::io::Error> ─────────────────────────────────────────────

    #[test]
    fn from_io_error_converts() {
        let io_err = std::io::Error::new(std::io::ErrorKind::BrokenPipe, "pipe broke");
        let proxy_err: ProxyError = io_err.into();
        assert!(matches!(proxy_err, ProxyError::Io(_)));
        let msg = format!("{proxy_err}");
        assert!(msg.contains("pipe broke"));
    }

    #[test]
    fn from_io_error_kind_preserved() {
        let io_err = std::io::Error::new(std::io::ErrorKind::AlreadyExists, "exists");
        let proxy_err: ProxyError = io_err.into();
        if let ProxyError::Io(inner) = proxy_err {
            assert_eq!(inner.kind(), std::io::ErrorKind::AlreadyExists);
        } else {
            panic!("expected Io variant");
        }
    }

    // ── Debug impl ────────────────────────────────────────────────────────

    #[test]
    fn debug_output_contains_variant_name() {
        let err = ProxyError::Yaml("test".into());
        let dbg = format!("{err:?}");
        assert!(dbg.contains("Yaml"));
    }

    #[test]
    fn debug_io_shows_kind() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        let err = ProxyError::Io(io_err);
        let dbg = format!("{err:?}");
        assert!(dbg.contains("Io"));
        assert!(dbg.contains("NotFound"));
    }

    // ── Edge cases ────────────────────────────────────────────────────────

    #[test]
    fn config_not_found_empty_path() {
        let err = ProxyError::ConfigNotFound(PathBuf::new());
        let msg = format!("{err}");
        assert_eq!(msg, "Config not found: ");
    }

    #[test]
    fn config_not_found_with_special_chars() {
        let path = PathBuf::from("/tmp/config (copy).yml");
        let err = ProxyError::ConfigNotFound(path);
        assert!(
            matches!(err, ProxyError::ConfigNotFound(ref p) if p.to_string_lossy().contains("(copy)"))
        );
    }

    #[test]
    fn yaml_message_with_unicode() {
        let err = ProxyError::Yaml("yaml \u{2713} is ok".into());
        let msg = format!("{err}");
        assert!(msg.contains("\u{2713}"));
    }

    #[test]
    fn invalid_config_long_message() {
        let long_msg = "x".repeat(10_000);
        let err = ProxyError::InvalidConfig(long_msg.clone());
        let msg = format!("{err}");
        assert!(msg.contains(&long_msg));
    }
}
