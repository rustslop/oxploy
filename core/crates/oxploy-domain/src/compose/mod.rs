//! Maps to: dokploy/packages/server/src/utils/docker/compose/
//!
//! Docker Compose file parsing, suffix randomization, and validation.
//!
//! Handles: parsing compose YAML, applying 8-hex-char suffix to
//! services/volumes/networks/configs/secrets (preserving `oxploy-network`),
//! and validating compose files.

pub mod configs;
pub mod network;
pub mod policy;
pub mod randomize;
pub mod root;
pub mod root_network;
pub mod secrets;
pub mod service;
pub mod service_database;
pub mod validation;
pub mod volume;

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use tracing::instrument;

/// Docker Compose specification parsed from YAML.
///
/// Maps to: dokploy `ComposeSpecification`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ComposeSpecification {
    /// Compose file version (e.g., "3.8")
    #[serde(rename = "version", skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,

    /// Service definitions
    #[serde(rename = "services", skip_serializing_if = "Option::is_none")]
    pub services: Option<HashMap<String, ServiceDefinition>>,

    /// Volume definitions
    #[serde(rename = "volumes", skip_serializing_if = "Option::is_none")]
    pub volumes: Option<HashMap<String, VolumeDefinition>>,

    /// Network definitions
    #[serde(rename = "networks", skip_serializing_if = "Option::is_none")]
    pub networks: Option<HashMap<String, NetworkDefinition>>,

    /// Config definitions
    #[serde(rename = "configs", skip_serializing_if = "Option::is_none")]
    pub configs: Option<HashMap<String, ConfigDefinition>>,

    /// Secret definitions
    #[serde(rename = "secrets", skip_serializing_if = "Option::is_none")]
    pub secrets: Option<HashMap<String, SecretDefinition>>,
}

/// A single service definition within a compose file.
///
/// Maps to: dokploy `DefinitionsService`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ServiceDefinition {
    /// Docker image
    #[serde(rename = "image", skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,

    /// Build configuration
    #[serde(rename = "build", skip_serializing_if = "Option::is_none")]
    pub build: Option<serde_yaml::Value>,

    /// Container name override
    #[serde(rename = "container_name", skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,

    /// Service dependencies
    #[serde(rename = "depends_on", skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<serde_yaml::Value>,

    /// Environment variables
    #[serde(rename = "environment", skip_serializing_if = "Option::is_none")]
    pub environment: Option<serde_yaml::Value>,

    /// `env_file` references
    #[serde(rename = "env_file", skip_serializing_if = "Option::is_none")]
    pub env_file: Option<serde_yaml::Value>,

    /// Port mappings
    #[serde(rename = "ports", skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<serde_yaml::Value>>,

    /// Volume mounts
    #[serde(rename = "volumes", skip_serializing_if = "Option::is_none")]
    pub volumes: Option<Vec<serde_yaml::Value>>,

    /// Network references
    #[serde(rename = "networks", skip_serializing_if = "Option::is_none")]
    pub networks: Option<serde_yaml::Value>,

    /// Config references
    #[serde(rename = "configs", skip_serializing_if = "Option::is_none")]
    pub configs: Option<serde_yaml::Value>,

    /// Secret references
    #[serde(rename = "secrets", skip_serializing_if = "Option::is_none")]
    pub secrets: Option<serde_yaml::Value>,

    /// Command override
    #[serde(rename = "command", skip_serializing_if = "Option::is_none")]
    pub command: Option<serde_yaml::Value>,

    /// Entry point override
    #[serde(rename = "entrypoint", skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<serde_yaml::Value>,

    /// Restart policy
    #[serde(rename = "restart", skip_serializing_if = "Option::is_none")]
    pub restart: Option<String>,

    /// Docker labels
    #[serde(rename = "labels", skip_serializing_if = "Option::is_none")]
    pub labels: Option<serde_yaml::Value>,

    /// Logging driver of the service and its options: what the file says,
    /// or the block a deploy gives a service that opted into the log drain
    /// of its server (OBS-014, P12.S04)
    #[serde(rename = "logging", skip_serializing_if = "Option::is_none")]
    pub logging: Option<serde_yaml::Value>,

    /// Health check configuration
    #[serde(rename = "healthcheck", skip_serializing_if = "Option::is_none")]
    pub healthcheck: Option<serde_yaml::Value>,

    /// Deploy configuration (for Swarm/stack)
    #[serde(rename = "deploy", skip_serializing_if = "Option::is_none")]
    pub deploy: Option<serde_yaml::Value>,

    /// Links (legacy)
    #[serde(rename = "links", skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<String>>,

    /// Extends another service
    #[serde(rename = "extends", skip_serializing_if = "Option::is_none")]
    pub extends: Option<serde_yaml::Value>,

    /// Volumes from another service
    #[serde(rename = "volumes_from", skip_serializing_if = "Option::is_none")]
    pub volumes_from: Option<Vec<String>>,

    /// Additional properties not explicitly modeled
    #[serde(flatten)]
    pub extra: HashMap<String, serde_yaml::Value>,
}

/// Volume definition.
///
/// Maps to: dokploy `DefinitionsVolume`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VolumeDefinition {
    /// Driver name (e.g., "local")
    #[serde(rename = "driver", skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,

    /// Driver options
    #[serde(rename = "driver_opts", skip_serializing_if = "Option::is_none")]
    pub driver_opts: Option<HashMap<String, String>>,

    /// Labels
    #[serde(rename = "labels", skip_serializing_if = "Option::is_none")]
    pub labels: Option<serde_yaml::Value>,

    /// External flag
    #[serde(rename = "external", skip_serializing_if = "Option::is_none")]
    pub external: Option<serde_yaml::Value>,

    /// Name override
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    /// Additional properties
    #[serde(flatten)]
    pub extra: HashMap<String, serde_yaml::Value>,
}

/// Network definition.
///
/// Maps to: dokploy `DefinitionsNetwork`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct NetworkDefinition {
    /// Driver name (e.g., "bridge", "overlay")
    #[serde(rename = "driver", skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,

    /// Driver options
    #[serde(rename = "driver_opts", skip_serializing_if = "Option::is_none")]
    pub driver_opts: Option<HashMap<String, String>>,

    /// External flag
    #[serde(rename = "external", skip_serializing_if = "Option::is_none")]
    pub external: Option<serde_yaml::Value>,

    /// Whether the network is attachable
    #[serde(rename = "attachable", skip_serializing_if = "Option::is_none")]
    pub attachable: Option<bool>,

    /// Internal flag
    #[serde(rename = "internal", skip_serializing_if = "Option::is_none")]
    pub internal: Option<bool>,

    /// Labels
    #[serde(rename = "labels", skip_serializing_if = "Option::is_none")]
    pub labels: Option<serde_yaml::Value>,

    /// Name override
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    /// Additional properties
    #[serde(flatten)]
    pub extra: HashMap<String, serde_yaml::Value>,
}

/// Config definition.
///
/// Maps to: dokploy `DefinitionsConfig`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ConfigDefinition {
    /// File path for the config
    #[serde(rename = "file", skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,

    /// External flag
    #[serde(rename = "external", skip_serializing_if = "Option::is_none")]
    pub external: Option<serde_yaml::Value>,

    /// Name override
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    /// Environment variable source
    #[serde(rename = "environment", skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,

    /// Content as string
    #[serde(rename = "content", skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,

    /// Template driver
    #[serde(rename = "template_driver", skip_serializing_if = "Option::is_none")]
    pub template_driver: Option<String>,

    /// Additional properties
    #[serde(flatten)]
    pub extra: HashMap<String, serde_yaml::Value>,
}

/// Secret definition.
///
/// Maps to: dokploy `DefinitionsSecret`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SecretDefinition {
    /// File path for the secret
    #[serde(rename = "file", skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,

    /// External flag
    #[serde(rename = "external", skip_serializing_if = "Option::is_none")]
    pub external: Option<serde_yaml::Value>,

    /// Name override
    #[serde(rename = "name", skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,

    /// Environment variable source
    #[serde(rename = "environment", skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,

    /// Template driver
    #[serde(rename = "template_driver", skip_serializing_if = "Option::is_none")]
    pub template_driver: Option<String>,

    /// Additional properties
    #[serde(flatten)]
    pub extra: HashMap<String, serde_yaml::Value>,
}

/// The special network name that is never suffixed.
pub const OXPLOY_NETWORK: &str = "oxploy-network";

/// Parse a Docker Compose YAML string into a [`ComposeSpecification`], after resolving every merge key (`<<: *anchor`, CMP-029), so a service that takes a field from an anchor keeps it.
///
/// Returns `DomainError::InvalidComposeYaml` when parsing fails or a merge key cannot be resolved.
#[instrument(skip_all)]
pub fn parse_compose(yaml: &str) -> Result<ComposeSpecification, crate::DomainError> {
    let mut document: serde_yaml::Value = serde_yaml::from_str(yaml)
        .map_err(|e| crate::DomainError::InvalidComposeYaml(e.to_string()))?;
    let text = if merge_keys_in(&document) == 0 {
        Cow::Borrowed(yaml)
    } else {
        resolve_merge_keys(&mut document)?;
        // Read back from text, not from the Value: serde_yaml's Value deserializer refuses a plain
        // `version: 3.8` as a float, where its text reader takes any scalar for a string.
        let merged = serde_yaml::to_string(&document)
            .map_err(|e| crate::DomainError::InvalidComposeYaml(e.to_string()))?;
        Cow::Owned(merged)
    };
    serde_yaml::from_str(&text).map_err(|e| crate::DomainError::InvalidComposeYaml(e.to_string()))
}

const MERGE_KEY: &str = "<<";

/// Resolve every merge key (`<<`) of `document`, a mapping's own keys winning over the merged ones, or answer `InvalidComposeYaml` for a merge key that is not a mapping or a list of mappings.
pub(crate) fn resolve_merge_keys(
    document: &mut serde_yaml::Value,
) -> Result<(), crate::DomainError> {
    let merge_keys = merge_keys_in(document);
    for _ in 0..=merge_keys {
        document.apply_merge().map_err(|e| {
            crate::DomainError::InvalidComposeYaml(format!(
                "the compose file has a merge key that cannot be resolved: {e}"
            ))
        })?;
        if merge_keys_in(document) == 0 {
            return Ok(());
        }
    }
    Err(crate::DomainError::InvalidComposeYaml(
        "the compose file chains its merge keys too deeply to resolve".to_owned(),
    ))
}

fn merge_keys_in(value: &serde_yaml::Value) -> usize {
    match value {
        serde_yaml::Value::Mapping(mapping) => {
            mapping.iter().map(|(_, item)| merge_keys_in(item)).sum::<usize>()
                + usize::from(mapping.contains_key(MERGE_KEY))
        }
        serde_yaml::Value::Sequence(items) => items.iter().map(merge_keys_in).sum(),
        serde_yaml::Value::Tagged(tagged) => merge_keys_in(&tagged.value),
        _ => 0,
    }
}

/// Serialize a [`ComposeSpecification`] back to YAML.
///
/// # Errors
///
/// Returns `DomainError::InvalidComposeYaml` if serialization fails.
#[instrument(skip_all)]
pub fn serialize_compose(spec: &ComposeSpecification) -> Result<String, crate::DomainError> {
    serde_yaml::to_string(spec).map_err(|e| crate::DomainError::InvalidComposeYaml(e.to_string()))
}

/// Apply a suffix to all properties in the compose specification.
///
/// Order: services, volumes, networks, configs, secrets.
/// Maps to: dokploy `addSuffixToAllProperties`
#[instrument(skip_all)]
pub fn apply_suffix(spec: &mut ComposeSpecification, suffix: &str) {
    service::apply_suffix_to_all_services(spec, suffix);
    volume::apply_suffix_to_all_volumes(spec, suffix);
    network::apply_suffix_to_all_networks(spec, suffix);
    configs::apply_suffix_to_all_configs(spec, suffix);
    secrets::apply_suffix_to_all_secrets(spec, suffix);
}

#[cfg(test)]
mod network_const_tests {
    use super::OXPLOY_NETWORK;

    /// J-57 (run 6): every module now references the const instead of
    /// repeating the literal — this test is the single place that still pins
    /// the concrete value (`oxploy-network`, our name for the shared proxy
    /// overlay that upstream Dokploy calls `dokploy-network`) that compose
    /// randomization must never suffix.
    #[test]
    fn oxploy_network_const_pins_value() {
        assert_eq!(OXPLOY_NETWORK, "oxploy-network");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod merge_key_tests {
    use super::{parse_compose, serialize_compose};
    use crate::compose::validation::validate_compose;

    fn image_of(yaml: &str, service: &str) -> Option<String> {
        parse_compose(yaml).unwrap().services.unwrap().remove(service).and_then(|svc| svc.image)
    }

    #[test]
    fn merge_key_service_keeps_the_anchor_image() {
        let yaml = "x-base: &base\n  image: busybox:1.37\nservices:\n  web:\n    <<: *base\n";
        assert_eq!(image_of(yaml, "web").as_deref(), Some("busybox:1.37"));
        let spec = parse_compose(yaml).unwrap();
        validate_compose(&spec).unwrap();
        let written = serialize_compose(&spec).unwrap();
        assert!(written.contains("busybox:1.37"), "{written}");
        assert!(!written.contains("<<"), "{written}");
    }

    #[test]
    fn merge_key_own_keys_win_and_anchors_chain() {
        let yaml = "x-root: &root\n  image: alpine:3\n  restart: always\nx-base: &base\n  <<: *root\n  image: busybox:1.37\nservices:\n  web:\n    <<: *base\n    command: [\"sleep\", \"10\"]\n";
        let spec = parse_compose(yaml).unwrap();
        let web = &spec.services.as_ref().unwrap()["web"];
        assert_eq!(web.image.as_deref(), Some("busybox:1.37"));
        validate_compose(&spec).unwrap();
    }

    #[test]
    fn merge_key_list_and_bad_merge_are_refused() {
        let listed = "x-a: &a\n  image: busybox:1.37\nx-b: &b\n  restart: always\nservices:\n  web:\n    <<: [*a, *b]\n";
        assert_eq!(image_of(listed, "web").as_deref(), Some("busybox:1.37"));
        let bad = "services:\n  web:\n    <<: 42\n";
        assert!(parse_compose(bad).is_err());
    }

    #[test]
    fn merge_key_with_unquoted_version_parses() {
        let yaml = "version: 3.8\nx-base: &base\n  image: busybox:1.37\nservices:\n  web:\n    <<: *base\n";
        assert_eq!(image_of(yaml, "web").as_deref(), Some("busybox:1.37"));
    }
}
