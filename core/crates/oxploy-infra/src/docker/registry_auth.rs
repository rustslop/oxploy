//! Docker registry authentication helpers.
//!
//! Maps to: dokploy/packages/server/src/utils/docker/buildImage.ts (auth portions)
//!
//! Provides functions to build Docker [`AuthConfig`] structs from stored registry
//! entities, and to generate `~/.docker/config.json`-compatible auth entries for
//! builds that need registry pull/push credentials.

use base64::Engine;
use bollard::auth::DockerCredentials;

/// Build a Docker auth config from stored registry credentials.
///
/// The returned [`DockerCredentials`] can be passed to bollard's `create_image`,
/// `push_image`, or `build_image` calls to authenticate against private registries.
#[must_use]
pub fn auth_config_from_registry(
    registry_url: &str,
    username: Option<&str>,
    password: Option<&str>,
) -> DockerCredentials {
    DockerCredentials {
        serveraddress: Some(registry_url.to_string()),
        username: username.map(String::from),
        password: password.map(String::from),
        ..Default::default()
    }
}

/// Build a Docker auth config from a registry entity model.
///
/// Convenience wrapper that takes the stored entity fields directly.
#[must_use]
pub fn auth_config_from_entity(registry: &crate::db::entities::registry::Model) -> DockerCredentials {
    auth_config_from_registry(
        &registry.registry_url,
        Some(&registry.username),
        Some(&registry.password),
    )
}

/// Create a Docker `config.json` auth entry for a registry.
///
/// Returns a JSON value with the format expected by Docker's
/// `~/.docker/config.json`:
///
/// ```json
/// {
///   "https://registry.example.com": {
///     "auth": "base64-encoded-user:pass"
///   }
/// }
/// ```
///
/// # Examples
///
/// ```
/// use oxploy_infra::docker::registry_auth::docker_config_auth_entry;
/// let entry = docker_config_auth_entry("registry.example.com", "user", "pass");
/// let auth = entry["registry.example.com"]["auth"].as_str().unwrap();
/// // "dXNlcjpwYXNz" == base64("user:pass")
/// assert_eq!(auth, "dXNlcjpwYXNz");
/// ```
#[must_use]
pub fn docker_config_auth_entry(
    registry_url: &str,
    username: &str,
    password: &str,
) -> serde_json::Value {
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"));

    serde_json::json!({
        registry_url: { "auth": encoded }
    })
}

/// Build a complete `~/.docker/config.json` document from a single registry entry.
///
/// The output can be written to a temporary file and mounted into build
/// containers via `--config` or buildkit's `--build-arg BUILDKIT_PROGRESS`.
#[must_use]
pub fn docker_config_json(registry_url: &str, username: &str, password: &str) -> serde_json::Value {
    serde_json::json!({
        "auths": docker_config_auth_entry(registry_url, username, password)
    })
}

/// Determine the normalized registry server address for Docker auth.
///
/// Docker expects the registry address without a scheme prefix for some
/// operations. This strips `http://` and `https://` prefixes if present.
#[must_use]
pub fn normalize_registry_address(url: &str) -> String {
    url.trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn test_auth_config_from_registry_full() {
        let config = auth_config_from_registry(
            "https://registry.example.com",
            Some("deploy-user"),
            Some("s3cret"),
        );
        assert_eq!(config.serveraddress.as_deref(), Some("https://registry.example.com"));
        assert_eq!(config.username.as_deref(), Some("deploy-user"));
        assert_eq!(config.password.as_deref(), Some("s3cret"));
    }

    #[test]
    fn test_auth_config_from_registry_no_credentials() {
        let config = auth_config_from_registry("https://registry.example.com", None, None);
        assert_eq!(config.serveraddress.as_deref(), Some("https://registry.example.com"));
        assert!(config.username.is_none());
        assert!(config.password.is_none());
    }

    #[test]
    fn test_docker_config_auth_entry_encoding() {
        let entry = docker_config_auth_entry("registry.example.com", "user", "pass");
        let auth = entry["registry.example.com"]["auth"].as_str().unwrap();
        assert_eq!(auth, "dXNlcjpwYXNz");
    }

    #[test]
    fn test_docker_config_auth_entry_with_special_chars() {
        let entry = docker_config_auth_entry("registry.example.com", "user@email.com", "p@ss:w0rd!");
        let auth = entry["registry.example.com"]["auth"].as_str().unwrap();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(auth)
            .unwrap();
        assert_eq!(String::from_utf8(decoded).unwrap(), "user@email.com:p@ss:w0rd!");
    }

    #[test]
    fn test_docker_config_json_structure() {
        let json = docker_config_json("registry.example.com", "user", "pass");
        assert!(json.get("auths").is_some());
        assert!(json["auths"]["registry.example.com"]["auth"].is_string());
    }

    #[test]
    fn test_normalize_registry_address_https() {
        assert_eq!(
            normalize_registry_address("https://registry.example.com"),
            "registry.example.com"
        );
    }

    #[test]
    fn test_normalize_registry_address_http() {
        assert_eq!(
            normalize_registry_address("http://registry.example.com"),
            "registry.example.com"
        );
    }

    #[test]
    fn test_normalize_registry_address_plain() {
        assert_eq!(
            normalize_registry_address("registry.example.com"),
            "registry.example.com"
        );
    }

    #[test]
    fn test_normalize_registry_address_trailing_slash() {
        assert_eq!(
            normalize_registry_address("https://registry.example.com/"),
            "registry.example.com"
        );
    }
}
