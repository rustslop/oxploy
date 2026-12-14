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
pub fn auth_config_from_entity(
    registry: &crate::db::entities::registry::Model,
) -> DockerCredentials {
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
    let encoded =
        base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"));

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

/// The name Docker logs into Docker Hub by.
const DOCKER_HUB: &str = "docker.io";

/// The registry host a stored registry names.
///
/// It is the address without the scheme, lowercased, with the names Docker
/// Hub is stored under brought back to `docker.io`, so two registries that
/// lead to the same place are told apart from those that do not.
#[must_use]
pub fn registry_host(registry_url: &str) -> String {
    let address = normalize_registry_address(registry_url).to_ascii_lowercase();
    let address = address.strip_suffix("/v1").unwrap_or(&address);
    match address {
        "index.docker.io" | "registry-1.docker.io" | "registry.hub.docker.com" => {
            DOCKER_HUB.to_owned()
        }
        _ => address.to_owned(),
    }
}

/// The registry an image comes from, by the rule Docker pulls by (SRV-023).
///
/// The first part of its name is the registry when it has a dot or a port,
/// or is `localhost`; every other image comes from Docker Hub.
#[must_use]
pub fn registry_of_image(image: &str) -> String {
    let image = image.trim();
    match image.split_once('/') {
        Some((first, _)) if first.contains('.') || first.contains(':') || first == "localhost" => {
            first.to_ascii_lowercase()
        }
        _ => DOCKER_HUB.to_owned(),
    }
}

/// Returns `true` when the registry `registry_url` names is the one `image`
/// comes from.
#[must_use]
pub fn registry_serves_image(registry_url: &str, image: &str) -> bool {
    registry_host(registry_url) == registry_of_image(image)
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
        let entry =
            docker_config_auth_entry("registry.example.com", "user@email.com", "p@ss:w0rd!");
        let auth = entry["registry.example.com"]["auth"].as_str().unwrap();
        let decoded = base64::engine::general_purpose::STANDARD.decode(auth).unwrap();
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
        assert_eq!(normalize_registry_address("registry.example.com"), "registry.example.com");
    }

    #[test]
    fn test_normalize_registry_address_trailing_slash() {
        assert_eq!(
            normalize_registry_address("https://registry.example.com/"),
            "registry.example.com"
        );
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod serves_image_tests {
    use super::*;

    #[test]
    fn registry_serves_image_matches_docker_rules() {
        assert!(registry_serves_image(
            "https://registry.example.com",
            "registry.example.com/my/img:1"
        ));
        assert!(registry_serves_image("registry.example.com/", "registry.example.com/my/img"));
        assert!(!registry_serves_image("registry.example.com", "docker.io/library/nginx"));
        assert!(registry_serves_image("https://index.docker.io/v1/", "nginx:latest"));
        assert!(registry_serves_image("docker.io", "myuser/app"));
        assert!(registry_serves_image("ghcr.io", "ghcr.io/owner/app"));
        assert!(!registry_serves_image("ghcr.io", "owner/app"));
        assert!(registry_serves_image("localhost:5000", "localhost:5000/img"));
        assert!(registry_serves_image("https://Registry.Example.COM", "registry.example.com/img"));
        assert_eq!(registry_host("https://Registry.Example.COM/"), "registry.example.com");
        assert_eq!(registry_of_image("nginx"), "docker.io");
        assert_eq!(registry_of_image("quay.io/org/img"), "quay.io");
    }
}
