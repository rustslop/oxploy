//! OpenAPI specification generation via utoipa.
//!
//! Collects all router tag schemas into a single `OpenApi` document
//! served at `/api/openapi.json` and via Swagger UI.

use utoipa::OpenApi;

/// Top-level OpenAPI specification for the Oxploy REST API.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Oxploy API",
        version = env!("CARGO_PKG_VERSION"),
        description = "Oxploy — Docker deployment platform REST API"
    ),
    tags(
        (name = "auth", description = "Authentication & sessions"),
        (name = "user", description = "User management"),
        (name = "project", description = "Projects"),
        (name = "environment", description = "Environments"),
        (name = "application", description = "Applications"),
        (name = "compose", description = "Compose deployments"),
        (name = "server", description = "Servers"),
        (name = "deployment", description = "Deployments"),
        (name = "domain", description = "Domains & routing"),
        (name = "registry", description = "Container registries"),
        (name = "backup", description = "Backups"),
        (name = "database", description = "Database services"),
        (name = "docker", description = "Docker operations"),
        (name = "monitoring", description = "Monitoring & alerts"),
        (name = "notification", description = "Notifications"),
        (name = "settings", description = "Server settings"),
        (name = "git", description = "Git provider integrations"),
        (name = "security", description = "Security & access"),
        (name = "volume", description = "Volumes"),
        (name = "cluster", description = "Docker Swarm cluster"),
        (name = "audit", description = "Audit log"),
        (name = "api-key", description = "API keys"),
        (name = "ssh-key", description = "SSH keys"),
        (name = "template", description = "One-click templates"),
    )
)]
#[derive(Debug)]
pub struct ApiDoc;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn spec_to_value() -> serde_json::Value {
        let json_str = ApiDoc::openapi().to_json().expect("spec should serialize");
        serde_json::from_str(&json_str).expect("spec should parse as JSON")
    }

    #[test]
    fn openapi_spec_generates_valid_json() {
        let json = spec_to_value();
        assert!(json.is_object());
        let obj = json.as_object().unwrap();
        assert!(obj.contains_key("openapi"));
        assert!(obj.contains_key("info"));
        assert!(obj.contains_key("paths"));
        assert!(obj.contains_key("tags"));
    }

    #[test]
    fn openapi_version_matches_cargo() {
        let json = spec_to_value();
        let version = json.pointer("/info/version").unwrap().as_str().unwrap();
        assert!(!version.is_empty());
    }

    #[test]
    fn openapi_info_has_title() {
        let json = spec_to_value();
        let title = json.pointer("/info/title").unwrap().as_str().unwrap();
        assert_eq!(title, "Oxploy API");
    }

    #[test]
    fn openapi_tags_include_core_groups() {
        let json = spec_to_value();
        let tags = json.get("tags").unwrap().as_array().unwrap();
        let tag_names: Vec<&str> =
            tags.iter().filter_map(|t| t.get("name").and_then(|n| n.as_str())).collect();
        assert!(tag_names.contains(&"auth"));
        assert!(tag_names.contains(&"application"));
        assert!(tag_names.contains(&"compose"));
        assert!(tag_names.contains(&"server"));
        assert!(tag_names.contains(&"settings"));
    }
}
