//! Maps to: dokploy/packages/server/src/utils/docker/compose/
//!
//! Docker Compose file parsing, suffix randomization, and validation.
//!
//! Handles: parsing compose YAML, applying 8-hex-char suffix to
//! services/volumes/networks/configs/secrets (preserving `dokploy-network`),
//! and validating compose files.

pub mod configs;
pub mod network;
pub mod randomize;
pub mod root;
pub mod root_network;
pub mod secrets;
pub mod service;
pub mod validation;
pub mod volume;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::instrument;

/// Docker Compose specification parsed from YAML.
///
/// Maps to: dokploy `ComposeSpecification`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ComposeSpecification {
    /// Compose file version (e.g., "3.8")
    #[serde(rename = "version")]
    pub version: Option<String>,

    /// Service definitions
    #[serde(rename = "services")]
    pub services: Option<HashMap<String, ServiceDefinition>>,

    /// Volume definitions
    #[serde(rename = "volumes")]
    pub volumes: Option<HashMap<String, VolumeDefinition>>,

    /// Network definitions
    #[serde(rename = "networks")]
    pub networks: Option<HashMap<String, NetworkDefinition>>,

    /// Config definitions
    #[serde(rename = "configs")]
    pub configs: Option<HashMap<String, ConfigDefinition>>,

    /// Secret definitions
    #[serde(rename = "secrets")]
    pub secrets: Option<HashMap<String, SecretDefinition>>,
}

/// A single service definition within a compose file.
///
/// Maps to: dokploy `DefinitionsService`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ServiceDefinition {
    /// Docker image
    #[serde(rename = "image")]
    pub image: Option<String>,

    /// Build configuration
    #[serde(rename = "build")]
    pub build: Option<serde_yaml::Value>,

    /// Container name override
    #[serde(rename = "container_name")]
    pub container_name: Option<String>,

    /// Service dependencies
    #[serde(rename = "depends_on")]
    pub depends_on: Option<serde_yaml::Value>,

    /// Environment variables
    #[serde(rename = "environment")]
    pub environment: Option<serde_yaml::Value>,

    /// `env_file` references
    #[serde(rename = "env_file")]
    pub env_file: Option<serde_yaml::Value>,

    /// Port mappings
    #[serde(rename = "ports")]
    pub ports: Option<Vec<serde_yaml::Value>>,

    /// Volume mounts
    #[serde(rename = "volumes")]
    pub volumes: Option<Vec<serde_yaml::Value>>,

    /// Network references
    #[serde(rename = "networks")]
    pub networks: Option<serde_yaml::Value>,

    /// Config references
    #[serde(rename = "configs")]
    pub configs: Option<serde_yaml::Value>,

    /// Secret references
    #[serde(rename = "secrets")]
    pub secrets: Option<serde_yaml::Value>,

    /// Command override
    #[serde(rename = "command")]
    pub command: Option<serde_yaml::Value>,

    /// Entry point override
    #[serde(rename = "entrypoint")]
    pub entrypoint: Option<serde_yaml::Value>,

    /// Restart policy
    #[serde(rename = "restart")]
    pub restart: Option<String>,

    /// Docker labels
    #[serde(rename = "labels")]
    pub labels: Option<serde_yaml::Value>,

    /// Health check configuration
    #[serde(rename = "healthcheck")]
    pub healthcheck: Option<serde_yaml::Value>,

    /// Deploy configuration (for Swarm/stack)
    #[serde(rename = "deploy")]
    pub deploy: Option<serde_yaml::Value>,

    /// Links (legacy)
    #[serde(rename = "links")]
    pub links: Option<Vec<String>>,

    /// Extends another service
    #[serde(rename = "extends")]
    pub extends: Option<serde_yaml::Value>,

    /// Volumes from another service
    #[serde(rename = "volumes_from")]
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
    #[serde(rename = "driver")]
    pub driver: Option<String>,

    /// Driver options
    #[serde(rename = "driver_opts")]
    pub driver_opts: Option<HashMap<String, String>>,

    /// Labels
    #[serde(rename = "labels")]
    pub labels: Option<serde_yaml::Value>,

    /// External flag
    #[serde(rename = "external")]
    pub external: Option<serde_yaml::Value>,

    /// Name override
    #[serde(rename = "name")]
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
    #[serde(rename = "driver")]
    pub driver: Option<String>,

    /// Driver options
    #[serde(rename = "driver_opts")]
    pub driver_opts: Option<HashMap<String, String>>,

    /// External flag
    #[serde(rename = "external")]
    pub external: Option<serde_yaml::Value>,

    /// Whether the network is attachable
    #[serde(rename = "attachable")]
    pub attachable: Option<bool>,

    /// Internal flag
    #[serde(rename = "internal")]
    pub internal: Option<bool>,

    /// Labels
    #[serde(rename = "labels")]
    pub labels: Option<serde_yaml::Value>,

    /// Name override
    #[serde(rename = "name")]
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
    #[serde(rename = "file")]
    pub file: Option<String>,

    /// External flag
    #[serde(rename = "external")]
    pub external: Option<serde_yaml::Value>,

    /// Name override
    #[serde(rename = "name")]
    pub name: Option<String>,

    /// Environment variable source
    #[serde(rename = "environment")]
    pub environment: Option<String>,

    /// Content as string
    #[serde(rename = "content")]
    pub content: Option<String>,

    /// Template driver
    #[serde(rename = "template_driver")]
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
    #[serde(rename = "file")]
    pub file: Option<String>,

    /// External flag
    #[serde(rename = "external")]
    pub external: Option<serde_yaml::Value>,

    /// Name override
    #[serde(rename = "name")]
    pub name: Option<String>,

    /// Environment variable source
    #[serde(rename = "environment")]
    pub environment: Option<String>,

    /// Template driver
    #[serde(rename = "template_driver")]
    pub template_driver: Option<String>,

    /// Additional properties
    #[serde(flatten)]
    pub extra: HashMap<String, serde_yaml::Value>,
}

/// The special network name that is never suffixed.
pub const DOKPLOY_NETWORK: &str = "dokploy-network";

/// Parse a Docker Compose YAML string into a [`ComposeSpecification`].
///
/// # Errors
///
/// Returns `DomainError::InvalidComposeYaml` if parsing fails.
#[instrument(skip_all)]
pub fn parse_compose(yaml: &str) -> Result<ComposeSpecification, crate::DomainError> {
    serde_yaml::from_str(yaml).map_err(|e| crate::DomainError::InvalidComposeYaml(e.to_string()))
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
