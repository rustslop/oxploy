//! Job type definitions for apalis.
//!
//! Maps to: dokploy/packages/server/src/utils/buildApplication.ts,
//!           dokploy/packages/server/src/utils/buildCompose.ts
//!
//! Defines the concrete job structs that are enqueued into the Postgres-backed
//! job queue via apalis. Each variant is a closed set -- no `Box<dyn>` needed.

use serde::{Deserialize, Serialize};

use oxploy_domain::types::BuildType;

// ---------------------------------------------------------------------------
// Deploy jobs
// ---------------------------------------------------------------------------

/// Job payload for an application deployment (full or preview).
///
/// Enqueued when a user triggers a deploy, an auto-deploy webhook fires, or
/// a schedule runs. The worker resolves env vars, builds (or pulls) the image,
/// and updates the Swarm service.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeployJob {
    /// Unique deployment record ID (links to the `deployment` table).
    pub deployment_id: String,
    /// Application ID to deploy.
    pub application_id: String,
    /// Environment ID this deployment targets.
    pub environment_id: String,
    /// Build strategy.
    pub build_type: BuildType,
    /// Source type (git, docker, github, etc.).
    pub source_type: String,
    /// Docker image name for direct-pull deploys.
    pub docker_image: Option<String>,
    /// Registry URL for pushing built images.
    pub registry_url: Option<String>,
    /// Registry ID for auth lookups.
    pub registry_id: Option<String>,
    /// Git repository URL.
    pub repository: Option<String>,
    /// Git owner / org.
    pub owner: Option<String>,
    /// Git branch to clone.
    pub branch: Option<String>,
    /// Build path relative to repo root.
    pub build_path: Option<String>,
    /// Dockerfile path relative to build path.
    pub dockerfile: Option<String>,
    /// Docker build stage target.
    pub docker_build_stage: Option<String>,
    /// Build arguments (JSON-encoded `Vec<(String, String)>`).
    pub build_args: Option<String>,
    /// Build secrets (JSON-encoded).
    pub build_secrets: Option<String>,
    /// Command to run in the container.
    pub command: Option<String>,
    /// Container arguments.
    pub args: Option<String>,
    /// Number of replicas.
    pub replicas: i32,
    /// Whether to enable submodules during git clone.
    pub enable_submodules: bool,
    /// Whether to clean build cache before building.
    pub clean_cache: Option<bool>,
    /// Application name (used for Swarm service name + Traefik config).
    pub app_name: String,
    /// Server ID to deploy to.
    pub server_id: Option<String>,
    /// Internal port the container exposes.
    pub internal_port: Option<i32>,
    /// Whether this is a preview deployment.
    pub is_preview: bool,
    /// Preview deployment ID (if applicable).
    pub preview_deployment_id: Option<String>,
    /// Log file path for streaming build/deploy logs.
    pub log_path: String,
    /// SSH private key path for git clone authentication.
    pub ssh_key_path: Option<String>,
    /// Git personal access token for HTTPS clone authentication.
    pub git_token: Option<String>,
    /// Gitea instance URL (only used when source_type is "gitea").
    pub gitea_url: Option<String>,
}

/// Job payload for a Docker Compose deployment.
///
/// Handles both `docker-compose` and `stack` compose types. The compose YAML is
/// read from the DB, optionally randomized with an 8-hex suffix, and deployed
/// via the Docker API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposeDeployJob {
    /// Unique deployment record ID.
    pub deployment_id: String,
    /// Compose service ID.
    pub compose_id: String,
    /// Environment ID.
    pub environment_id: String,
    /// Application name.
    pub app_name: String,
    /// Whether to apply 8-hex suffix randomization.
    pub randomize: bool,
    /// Existing suffix to reuse (empty string = generate new).
    pub suffix: String,
    /// Compose type (docker-compose or stack).
    pub compose_type: String,
    /// Whether this is an isolated deployment.
    pub isolated_deployment: bool,
    /// Whether to use isolated volumes.
    pub isolated_deployments_volume: bool,
    /// Server ID to deploy to.
    pub server_id: Option<String>,
    /// Log file path.
    pub log_path: String,
}

// ---------------------------------------------------------------------------
// Backup job
// ---------------------------------------------------------------------------

/// Job payload for a database backup.
///
/// Dumps a database via `docker exec pg_dump`, uploads the dump to S3, and
/// rotates old backups (keeps latest N).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupJob {
    /// Backup record ID.
    pub backup_id: String,
    /// Backup destination ID (S3 config).
    pub destination_id: String,
    /// Application/compose name.
    pub app_name: String,
    /// Database type (postgres, mariadb, mysql, mongo, libsql).
    pub database_type: String,
    /// Database container/service name.
    pub service_name: String,
    /// Database name to dump.
    pub database: String,
    /// S3 prefix (folder) for the backup file.
    pub prefix: String,
    /// Number of old backups to keep (0 = unlimited).
    pub keep_latest_count: Option<i32>,
    /// Backup type (database or compose).
    pub backup_type: String,
}

// ---------------------------------------------------------------------------
// Restore job
// ---------------------------------------------------------------------------

/// Database engine type for restore dispatch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DatabaseRestoreType {
    /// PostgreSQL — restores via `pg_restore`.
    Postgres,
    /// MySQL — restores via `mysql` CLI.
    Mysql,
    /// MariaDB — restores via `mariadb` CLI.
    Mariadb,
    /// MongoDB — restores via `mongorestore`.
    Mongo,
    /// LibSQL — restores via `sqlite3` text SQL.
    Libsql,
}

/// Job payload for a database restore from S3 backup.
///
/// Downloads a backup file from S3 and pipes it into the appropriate
/// restore command via `docker exec -i`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreJob {
    /// Backup record ID (used for status tracking).
    pub backup_id: String,
    /// S3 destination ID (provides bucket/credentials).
    pub destination_id: String,
    /// Application/compose name (used for container discovery).
    pub app_name: String,
    /// Database engine to restore.
    pub database_type: DatabaseRestoreType,
    /// Docker service or container name.
    pub service_name: String,
    /// Database name to restore into.
    pub database: String,
    /// S3 prefix (folder) where the backup file lives.
    pub prefix: String,
    /// Exact S3 key of the backup file to restore.
    pub s3_key: String,
    /// Server ID (reserved for remote execution — Tier 1 #4).
    pub server_id: Option<String>,
    /// Log file path for streaming restore logs.
    pub log_path: Option<String>,
    /// Database username for restore auth.
    pub database_user: String,
    /// Database password for restore auth (may be empty for Postgres local).
    pub database_password: String,
}

// ---------------------------------------------------------------------------
// Cleanup job
// ---------------------------------------------------------------------------

/// Job payload for Docker resource cleanup.
///
/// Prunes old Docker images and containers to free disk space on a server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupJob {
    /// Server ID to clean up.
    pub server_id: String,
    /// Whether to prune dangling images.
    pub prune_dangling: bool,
    /// Minimum age (in hours) for images to be eligible for cleanup.
    pub min_age_hours: i64,
}

// ---------------------------------------------------------------------------
// Deploy result
// ---------------------------------------------------------------------------

/// Result returned by a successful deployment job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeployResult {
    /// Deployment record ID.
    pub deployment_id: String,
    /// The image that was deployed.
    pub image: String,
    /// The Swarm service name (if applicable).
    pub service_name: Option<String>,
    /// Human-readable summary message.
    pub message: String,
}

/// Result returned by a successful compose deployment job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposeDeployResult {
    /// Deployment record ID.
    pub deployment_id: String,
    /// The suffix used for randomization (if any).
    pub suffix: String,
    /// Number of services deployed.
    pub service_count: usize,
    /// Human-readable summary message.
    pub message: String,
}

/// Result returned by a successful backup job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupResult {
    /// Backup record ID.
    pub backup_id: String,
    /// S3 key where the backup was uploaded.
    pub s3_key: String,
    /// Size of the backup in bytes.
    pub size_bytes: u64,
}

/// Result returned by a successful cleanup job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupResult {
    /// Server ID that was cleaned.
    pub server_id: String,
    /// Number of images removed.
    pub images_removed: usize,
    /// Number of containers removed.
    pub containers_removed: usize,
    /// Disk space freed in bytes (approximate).
    pub bytes_freed: u64,
}

/// Result returned by a successful restore job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreResult {
    /// Backup record ID that was restored.
    pub backup_id: String,
    /// S3 key of the backup file that was restored.
    pub s3_key: String,
    /// Size of the restored data in bytes.
    pub bytes_restored: u64,
}
