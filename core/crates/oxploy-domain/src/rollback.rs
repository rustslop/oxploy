//! Pure domain types and constants for application rollback snapshots (APP-008, APP-009).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Default number of rollback snapshots retained per application.
pub const DEFAULT_ROLLBACK_RETENTION_COUNT: i32 = 10;

/// Largest value accepted by the `rollback_retention_count` platform setting.
pub const MAX_ROLLBACK_RETENTION_COUNT: i32 = 100;

/// Repository prefix used for local immutable rollback tags when no rollback
/// registry is configured and the source image tag may be mutable.
pub const ROLLBACK_LOCAL_REPO_PREFIX: &str = "oxploy-rollback/";

/// Docker image label marking an image that belongs to a rollback-enabled
/// application build.
pub const ROLLBACK_IMAGE_LABEL: &str = "com.oxploy.rollback";

/// Split a Docker image reference into `(repository, Option<tag>)`, keeping
/// registry host ports (e.g. `localhost:5000/app:v1`) attached to the
/// repository component. Digest references (`repo@sha256:...`) return `None`
/// for the tag.
#[must_use]
pub fn split_image_repo_tag(image: &str) -> (&str, Option<&str>) {
    if image.contains('@') {
        return (image, None);
    }
    let last_slash = image.rfind('/').map_or(0, |idx| idx + 1);
    match image[last_slash..].find(':') {
        Some(rel_colon) => {
            let idx = last_slash + rel_colon;
            (&image[..idx], Some(&image[idx + 1..]))
        }
        None => (image, None),
    }
}

/// Snapshot of a single published port configuration stored inside
/// [`RollbackContext`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackPortSnapshot {
    /// Port exposed inside the container.
    pub target_port: i32,
    /// Port published on the host / Swarm ingress.
    pub published_port: i32,
    /// Protocol string (`"tcp"` or `"udp"`).
    pub protocol: String,
    /// Swarm publish mode (`"ingress"` or `"host"`).
    pub publish_mode: String,
}

/// Snapshot of a single mount configuration stored inside [`RollbackContext`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackMountSnapshot {
    /// Mount type (`"bind"`, `"volume"`, or `"file"`).
    pub mount_type: String,
    /// Host path for bind mounts.
    pub host_path: Option<String>,
    /// Volume name for named volume mounts.
    pub volume_name: Option<String>,
    /// Relative file path for file mounts.
    pub file_path: Option<String>,
    /// File contents for file mounts.
    pub content: Option<String>,
    /// Container destination path.
    pub mount_path: String,
}

/// Full application runtime configuration captured on a successful deploy when
/// `rollback_active` is enabled (APP-008, APP-009).
///
/// Never stores plaintext registry passwords; registry credentials are resolved
/// by ID at restore time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RollbackContext {
    /// Owning application ID.
    pub application_id: String,
    /// Application slug / service name stem.
    pub app_name: String,
    /// Owning environment ID.
    pub environment_id: String,
    /// Primary target server ID at deploy time.
    pub server_id: Option<String>,
    /// Primary managed network ID at deploy time.
    pub network_id: Option<String>,
    /// Extra attached managed network IDs JSON.
    pub network_ids: Option<serde_json::Value>,
    /// Whether the default `oxploy-network` attachment was disabled.
    #[serde(default)]
    pub detach_default_network: bool,
    /// Rollback registry ID referenced when saving the snapshot.
    pub rollback_registry_id: Option<String>,
    /// Application registry ID at deploy time.
    pub registry_id: Option<String>,
    /// Build registry ID at deploy time.
    pub build_registry_id: Option<String>,
    /// Registry URL at deploy time.
    pub registry_url: Option<String>,
    /// Raw application env string at deploy time.
    pub env: Option<String>,
    /// Fully resolved runtime environment variables at deploy time.
    #[serde(default)]
    pub env_vars: HashMap<String, String>,
    /// Container command override.
    pub command: Option<String>,
    /// Container args override.
    pub args: Option<serde_json::Value>,
    /// Replica count.
    pub replicas: i32,
    /// Memory limit.
    pub memory_limit: Option<String>,
    /// Memory reservation.
    pub memory_reservation: Option<String>,
    /// CPU limit.
    pub cpu_limit: Option<String>,
    /// CPU reservation.
    pub cpu_reservation: Option<String>,
    /// Swarm health check JSON.
    pub health_check_swarm: Option<serde_json::Value>,
    /// Swarm restart policy JSON.
    pub restart_policy_swarm: Option<serde_json::Value>,
    /// Swarm placement JSON.
    pub placement_swarm: Option<serde_json::Value>,
    /// Swarm update config JSON.
    pub update_config_swarm: Option<serde_json::Value>,
    /// Swarm rollback config JSON.
    pub rollback_config_swarm: Option<serde_json::Value>,
    /// Swarm mode JSON.
    pub mode_swarm: Option<serde_json::Value>,
    /// Swarm labels JSON.
    pub labels_swarm: Option<serde_json::Value>,
    /// Swarm network JSON.
    pub network_swarm: Option<serde_json::Value>,
    /// Swarm stop grace period in nanoseconds.
    pub stop_grace_period_swarm: Option<i64>,
    /// Swarm endpoint spec JSON.
    pub endpoint_spec_swarm: Option<serde_json::Value>,
    /// Swarm ulimits JSON.
    pub ulimits_swarm: Option<serde_json::Value>,
    /// Structured health check enabled flag.
    #[serde(default)]
    pub health_check_enabled: bool,
    /// Structured health check type (`"http"` or `"cmd"`).
    #[serde(default = "default_health_check_type")]
    pub health_check_type: String,
    /// Structured command health check string.
    pub health_check_command: Option<String>,
    /// Structured HTTP health check method.
    #[serde(default = "default_health_check_method")]
    pub health_check_method: String,
    /// Structured HTTP health check scheme.
    #[serde(default = "default_health_check_scheme")]
    pub health_check_scheme: String,
    /// Structured HTTP health check host.
    #[serde(default = "default_health_check_host")]
    pub health_check_host: String,
    /// Structured HTTP health check port.
    pub health_check_port: Option<i32>,
    /// Structured HTTP health check path.
    #[serde(default = "default_health_check_path")]
    pub health_check_path: String,
    /// Expected HTTP status code.
    #[serde(default = "default_health_check_return_code")]
    pub health_check_return_code: i32,
    /// Expected HTTP response text.
    pub health_check_response_text: Option<String>,
    /// Health check interval in seconds.
    #[serde(default = "default_health_check_interval")]
    pub health_check_interval: i32,
    /// Health check timeout in seconds.
    #[serde(default = "default_health_check_timeout")]
    pub health_check_timeout: i32,
    /// Health check retries.
    #[serde(default = "default_health_check_retries")]
    pub health_check_retries: i32,
    /// Health check start period in seconds.
    #[serde(default = "default_health_check_start_period")]
    pub health_check_start_period: i32,
    /// Memory swap limit.
    pub limits_memory_swap: Option<String>,
    /// Memory swappiness.
    pub limits_memory_swappiness: Option<i32>,
    /// CPU set.
    pub limits_cpuset: Option<String>,
    /// CPU shares.
    pub limits_cpu_shares: Option<i32>,
    /// Custom Docker run options string.
    pub custom_docker_run_options: Option<String>,
    /// Custom container labels JSON.
    pub custom_labels: Option<serde_json::Value>,
    /// Custom network aliases JSON.
    pub custom_network_aliases: Option<serde_json::Value>,
    /// Whether GPU passthrough was enabled.
    #[serde(default)]
    pub gpu_enabled: bool,
    /// GPU driver.
    pub gpu_driver: Option<String>,
    /// GPU count.
    pub gpu_count: Option<String>,
    /// GPU device IDs JSON.
    pub gpu_device_ids: Option<serde_json::Value>,
    /// GPU options.
    pub gpu_options: Option<String>,
    /// Container runtime override.
    pub container_runtime: Option<String>,
    /// Consistent container name flag.
    #[serde(default)]
    pub is_consistent_container_name_enabled: bool,
    /// Custom container name.
    pub custom_container_name: Option<String>,
    /// Resolved internal container port at deploy time.
    pub internal_port: Option<i32>,
    /// Published ports at deploy time.
    #[serde(default)]
    pub ports: Vec<RollbackPortSnapshot>,
    /// Mounts at deploy time.
    #[serde(default)]
    pub mounts: Vec<RollbackMountSnapshot>,
}

fn default_health_check_type() -> String {
    "http".to_owned()
}

fn default_health_check_method() -> String {
    "GET".to_owned()
}

fn default_health_check_scheme() -> String {
    "http".to_owned()
}

fn default_health_check_host() -> String {
    "localhost".to_owned()
}

fn default_health_check_path() -> String {
    "/".to_owned()
}

const fn default_health_check_return_code() -> i32 {
    200
}

const fn default_health_check_interval() -> i32 {
    5
}

const fn default_health_check_timeout() -> i32 {
    5
}

const fn default_health_check_retries() -> i32 {
    10
}

const fn default_health_check_start_period() -> i32 {
    5
}
