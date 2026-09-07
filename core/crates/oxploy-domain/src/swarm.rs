//! Maps to: dokploy/packages/server/src/utils/docker/types.ts
//!
//! Docker Swarm service specification types. These are pure domain types
//! used to generate Swarm service configs (UpdateConfig, RollbackConfig,
//! Placement, Resources, etc.) for zero-downtime deployments.

use serde::{Deserialize, Serialize};

/// Full Swarm service specification for deployment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwarmServiceSpec {
    /// Number of replicas.
    pub replicas: u64,
    /// Update configuration for rolling updates.
    pub update_config: UpdateConfig,
    /// Rollback configuration.
    pub rollback_config: RollbackConfig,
    /// Placement constraints.
    pub placement: Placement,
    /// Resource limits and reservations.
    pub resources: ResourceSpec,
    /// Restart policy.
    pub restart_policy: RestartPolicy,
    /// Mode: replicated or global.
    pub mode: ServiceMode,
    /// Endpoint spec for port publishing.
    pub endpoint_spec: Option<EndpointSpec>,
}

impl Default for SwarmServiceSpec {
    fn default() -> Self {
        Self {
            replicas: 1,
            update_config: UpdateConfig::zero_downtime(),
            rollback_config: RollbackConfig::default(),
            placement: Placement::default(),
            resources: ResourceSpec::default(),
            restart_policy: RestartPolicy::default(),
            mode: ServiceMode::Replicated,
            endpoint_spec: None,
        }
    }
}

/// Rolling update configuration.
///
/// Per CLAUDE.md: `parallelism: 1, order: StartFirst, delay: 0,
/// failure_action: Pause, monitor: 5s, max_failure_ratio: 0.0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateConfig {
    /// Maximum number of tasks updated simultaneously.
    pub parallelism: u64,
    /// Update order: `"start-first"` for zero-downtime.
    pub order: String,
    /// Delay between update batches in nanoseconds.
    pub delay: u64,
    /// Action on failure: `"pause"`, `"continue"`, `"rollback"`.
    pub failure_action: String,
    /// Monitor duration after each task update in nanoseconds.
    pub monitor: u64,
    /// Failure ratio that triggers the failure action (0.0–1.0).
    pub max_failure_ratio: f64,
}

impl UpdateConfig {
    /// Zero-downtime update config per CLAUDE.md spec.
    #[must_use]
    pub fn zero_downtime() -> Self {
        Self {
            parallelism: 1,
            order: "start-first".into(),
            delay: 0,
            failure_action: "pause".into(),
            monitor: 5_000_000_000, // 5 seconds in nanoseconds
            max_failure_ratio: 0.0,
        }
    }
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self::zero_downtime()
    }
}

/// Rollback configuration. Same structure as [`UpdateConfig`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RollbackConfig {
    /// Maximum number of tasks rolled back simultaneously.
    pub parallelism: u64,
    /// Rollback order.
    pub order: String,
    /// Delay between rollback batches in nanoseconds.
    pub delay: u64,
    /// Action on rollback failure.
    pub failure_action: String,
    /// Monitor duration after each task rollback in nanoseconds.
    pub monitor: u64,
    /// Failure ratio that triggers the failure action.
    pub max_failure_ratio: f64,
}

impl Default for RollbackConfig {
    fn default() -> Self {
        Self {
            parallelism: 1,
            order: "start-first".into(),
            delay: 0,
            failure_action: "pause".into(),
            monitor: 5_000_000_000,
            max_failure_ratio: 0.0,
        }
    }
}

/// Placement constraints for task scheduling.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// Constraint expressions (e.g., `["node.role == manager"]`).
    pub constraints: Vec<String>,
    /// Preference expressions with spread weight.
    pub preferences: Vec<PlacementPreference>,
    /// Maximum replicas per node (0 = unlimited).
    pub max_replicas_per_node: u64,
}

/// Placement preference for spreading tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacementPreference {
    /// Spread descriptor (e.g., `spread` by node label).
    pub spread: SpreadDescriptor,
}

/// Spread descriptor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpreadDescriptor {
    /// Descriptor string for spreading (e.g., a node label key).
    pub spread_descriptor: String,
}

/// Resource requirements (limits and reservations).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ResourceSpec {
    /// Hard resource limits.
    pub limits: Option<ResourceLimits>,
    /// Soft resource reservations.
    pub reservations: Option<ResourceReservations>,
}

/// Hard resource limits for a task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceLimits {
    /// CPU limit in nanoseconds.
    pub nano_cpus: Option<i64>,
    /// Memory limit in bytes.
    pub memory_bytes: Option<i64>,
    /// PIDs limit.
    pub pids: Option<i64>,
}

/// Soft resource reservations for a task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceReservations {
    /// CPU reservation in nanoseconds.
    pub nano_cpus: Option<i64>,
    /// Memory reservation in bytes.
    pub memory_bytes: Option<i64>,
    /// Generic resources (e.g., GPUs).
    pub generic_resources: Vec<GenericResource>,
}

/// Generic resource (e.g., GPU).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenericResource {
    /// Discrete resource kind.
    pub discrete_resource_spec: Option<DiscreteResourceSpec>,
}

/// Discrete resource specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscreteResourceSpec {
    /// Resource kind (e.g., `"VRAM"`).
    pub kind: String,
    /// Resource value.
    pub value: i64,
}

/// Service restart policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestartPolicy {
    /// Condition: `"none"`, `"on-failure"`, `"any"`.
    pub condition: String,
    /// Delay between restart attempts in nanoseconds.
    pub delay: u64,
    /// Maximum number of restart attempts (0 = unlimited).
    pub max_attempts: u64,
    /// Window for evaluating max_attempts in nanoseconds (0 = unlimited).
    pub window: u64,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            condition: "any".into(),
            delay: 5_000_000_000, // 5 seconds
            max_attempts: 0,
            window: 0,
        }
    }
}

/// Service mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceMode {
    /// Replicated: run N replicas.
    Replicated,
    /// Global: run one task per node.
    Global,
}

/// Endpoint specification for port publishing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndpointSpec {
    /// Port configurations.
    pub ports: Vec<PortConfig>,
}

/// Port configuration for Swarm service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortConfig {
    /// Protocol: `"tcp"` or `"udp"`.
    pub protocol: String,
    /// Target port inside the container.
    pub target_port: u32,
    /// Published port on the Swarm (0 = ephemeral).
    pub published_port: u32,
    /// Publish mode: `"ingress"` or `"host"`.
    pub publish_mode: String,
}

/// Mount kind for a service container mount.
///
/// Maps to: dokploy `mechanizeDockerContainer` mount handling
/// (utils/builders/index.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MountKind {
    /// Bind-mount a host path into the container.
    Bind,
    /// Mount a named Docker volume.
    Volume,
    /// Bind-mount a file whose content oxploy materializes on the host.
    File,
}

/// A single container mount specification (pure form — converted to the
/// Docker API mount type at the infra layer).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MountSpec {
    /// Kind of mount (bind / volume / file).
    pub kind: MountKind,
    /// Path inside the container.
    pub target: String,
    /// Host path (bind) or volume name (volume). `None` for file mounts
    /// before the content is materialized.
    pub source: Option<String>,
}

/// Health check configuration for a service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthCheck {
    /// Disable health check.
    pub disable: bool,
    /// Test command.
    pub test: Option<Vec<String>>,
    /// Interval between checks in nanoseconds.
    pub interval: Option<u64>,
    /// Timeout for each check in nanoseconds.
    pub timeout: Option<u64>,
    /// Number of consecutive failures before unhealthy.
    pub retries: Option<u64>,
    /// Start period in nanoseconds.
    pub start_period: Option<u64>,
}

/// Logging configuration for a service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoggingConfig {
    /// Logging driver (e.g., `"json-file"`, `"local"`).
    pub driver: String,
    /// Driver-specific options (key-value pairs).
    pub options: std::collections::HashMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mount_spec_serialization_roundtrip() {
        let mount = MountSpec {
            kind: MountKind::Bind,
            target: "/app/data".to_owned(),
            source: Some("/host/data".to_owned()),
        };
        let json = serde_json::to_string(&mount).unwrap_or_default();
        assert!(json.contains("\"bind\""), "kind should serialize snake_case: {json}");
        let parsed: Result<MountSpec, _> = serde_json::from_str(&json);
        assert!(parsed.is_ok());
        assert_eq!(parsed.unwrap_or_else(|_| mount.clone()), mount);
    }

    #[test]
    fn test_mount_spec_volume_kind_serializes_snake_case() {
        let mount = MountSpec { kind: MountKind::Volume, target: "/data".to_owned(), source: None };
        let json = serde_json::to_string(&mount).unwrap_or_default();
        assert!(json.contains("\"volume\""), "expected volume kind: {json}");
    }

    #[test]
    fn test_default_spec_is_zero_downtime() {
        let spec = SwarmServiceSpec::default();
        assert_eq!(spec.replicas, 1);
        assert_eq!(spec.update_config.order, "start-first");
        assert_eq!(spec.update_config.parallelism, 1);
        assert_eq!(spec.update_config.failure_action, "pause");
        assert_eq!(spec.mode, ServiceMode::Replicated);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_update_config_serialization() {
        let cfg = UpdateConfig::zero_downtime();
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains("\"start-first\""));
        assert!(json.contains("\"pause\""));
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_resource_spec_with_limits() {
        let spec = ResourceSpec {
            limits: Some(ResourceLimits {
                nano_cpus: Some(1_000_000_000),
                memory_bytes: Some(512 * 1024 * 1024),
                pids: Some(100),
            }),
            reservations: None,
        };
        let limits = spec.limits.as_ref().unwrap();
        assert_eq!(limits.nano_cpus, Some(1_000_000_000));
        assert_eq!(limits.memory_bytes, Some(536_870_912));
    }

    #[test]
    fn test_port_config() {
        let port = PortConfig {
            protocol: "tcp".into(),
            target_port: 8080,
            published_port: 80,
            publish_mode: "ingress".into(),
        };
        assert_eq!(port.target_port, 8080);
    }

    #[test]
    fn test_restart_policy_default() {
        let policy = RestartPolicy::default();
        assert_eq!(policy.condition, "any");
        assert_eq!(policy.max_attempts, 0);
    }

    #[test]
    fn test_placement_constraints() {
        let placement = Placement {
            constraints: vec!["node.role == manager".into()],
            preferences: vec![],
            max_replicas_per_node: 0,
        };
        assert_eq!(placement.constraints.len(), 1);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_service_mode_serde() {
        let mode = ServiceMode::Replicated;
        let json = serde_json::to_string(&mode).unwrap();
        assert_eq!(json, "\"replicated\"");
        let parsed: ServiceMode = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, mode);
    }
}
