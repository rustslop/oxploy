//! Job type definitions for apalis.
//!
//! Maps to: dokploy/packages/server/src/utils/buildApplication.ts,
//!           dokploy/packages/server/src/utils/buildCompose.ts
//!
//! Defines the concrete job structs that are enqueued into the Postgres-backed
//! job queue via apalis. Each variant is a closed set -- no `Box<dyn>` needed.

use serde::{Deserialize, Serialize};

use oxploy_domain::types::{BackupStrategy, BuildType};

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
    /// Swarm stop grace period in nanoseconds. Some(0) preserves zero; None omits.
    pub stop_grace_period_swarm: Option<i64>,
    /// Swarm ulimits (JSON-encoded Vec<ResourcesUlimits>). None or empty omits.
    pub ulimits_swarm: Option<String>,
    /// Volume mounts (JSON-encoded Vec<MountSpec>). Docker volumes, bind mounts, file mounts.
    pub mounts: Option<String>,
    /// Health check configuration (JSON-encoded HealthCheck).
    pub health_check: Option<String>,
    /// Network attachments (JSON-encoded Vec<String> of network names).
    pub networks: Option<String>,
    /// Placement constraints (JSON-encoded Vec<String> e.g. `["node.role==manager"]`).
    pub placement_constraints: Option<String>,
    /// Published ports (JSON-encoded Vec<PortMapping>).
    pub ports: Option<String>,
    /// Resource limits: memory bytes limit.
    pub memory_limit: Option<i64>,
    /// Resource limits: nano CPUs limit (1 CPU = 1_000_000_000).
    pub cpu_limit: Option<i64>,
    /// Resource reservations: memory bytes.
    pub memory_reservation: Option<i64>,
    /// Resource reservations: nano CPUs.
    pub cpu_reservation: Option<i64>,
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
    /// Environment variables (JSON or KEY=VALUE lines).
    pub env: Option<String>,
    /// Whether to pass `--build` to docker-compose.
    pub enable_build: bool,
}

// ---------------------------------------------------------------------------
// Backup job
// ---------------------------------------------------------------------------

/// Job payload for a database backup.
///
/// Dumps a database via `docker exec pg_dump`, uploads the dump to S3, and
/// rotates old backups (keeps latest N).
///
/// When `backup_strategy` is [`BackupStrategy::Incremental`], the worker first
/// checks whether a full backup base exists. If not, it performs a full backup
/// anyway and stores the S3 key as the base. Subsequent incremental runs compute
/// a delta against the last full backup and upload only the diff.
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
    /// Backup type (database, compose, or web-server).
    pub backup_type: String,
    /// Data directory path (used for web-server backup to archive configs/certs).
    pub data_dir: Option<String>,
    /// Backup strategy: full (default) or incremental.
    pub backup_strategy: BackupStrategy,
    /// S3 key of the most recent full backup (base for incremental deltas).
    pub last_full_backup_s3_key: Option<String>,
    /// Maximum incremental chain before forcing a full (default: 6).
    pub incremental_max_chain: Option<i32>,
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
    /// Redis — restores via `redis-cli --pipe` or CONFIG SET.
    Redis,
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
// Volume restore job (compose-scoped)
// ---------------------------------------------------------------------------

/// Job payload for restoring a Docker volume from an S3 backup.
///
/// Downloads a tar archive from S3 and extracts it into the target Docker
/// volume using a helper container. This is the compose-scoped equivalent
/// of [`RestoreJob`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeRestoreJob {
    /// Backup record ID.
    pub backup_id: String,
    /// S3 destination ID.
    pub destination_id: String,
    /// Compose app name (used for volume discovery).
    pub app_name: String,
    /// S3 prefix where the backup file lives.
    pub prefix: String,
    /// Exact S3 key of the backup file.
    pub s3_key: String,
    /// Target volume name to restore into.
    pub volume_name: String,
    /// Server ID (reserved for remote execution).
    pub server_id: Option<String>,
    /// Log file path for streaming restore logs.
    pub log_path: Option<String>,
}

/// Result of a volume restore operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeRestoreResult {
    /// Backup record ID.
    pub backup_id: String,
    /// S3 key that was restored.
    pub s3_key: String,
    /// Bytes restored.
    pub bytes_restored: u64,
    /// Volume name that was restored.
    pub volume_name: String,
}

// ---------------------------------------------------------------------------
// Web-server restore job
// ---------------------------------------------------------------------------

/// Job payload for restoring web-server data (Traefik configs, certs) from S3.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebServerRestoreJob {
    /// Backup record ID.
    pub backup_id: String,
    /// S3 destination ID.
    pub destination_id: String,
    /// App name (used for S3 key construction).
    pub app_name: String,
    /// S3 prefix where the backup file lives.
    pub prefix: String,
    /// Exact S3 key of the backup file.
    pub s3_key: String,
    /// Data directory to restore into (default `/var/lib/oxploy`).
    pub data_dir: String,
    /// Server ID (reserved for remote execution).
    pub server_id: Option<String>,
}

/// Result of a web-server restore operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebServerRestoreResult {
    /// Backup record ID.
    pub backup_id: String,
    /// S3 key that was restored.
    pub s3_key: String,
    /// Bytes restored.
    pub bytes_restored: u64,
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
    /// Whether this was a forced full backup (incremental strategy but no base).
    pub forced_full: bool,
    /// When incremental, the S3 key of the full backup this delta is based on.
    pub base_full_s3_key: Option<String>,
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use oxploy_domain::types::BuildType;

    #[test]
    fn deploy_job_serialization_roundtrip() {
        let job = DeployJob {
            deployment_id: "deploy_123".to_string(),
            application_id: "app_456".to_string(),
            environment_id: "env_789".to_string(),
            build_type: BuildType::Dockerfile,
            source_type: "git".to_string(),
            docker_image: None,
            registry_url: Some("registry.example.com".to_string()),
            registry_id: None,
            repository: Some("https://github.com/org/repo".to_string()),
            owner: Some("org".to_string()),
            branch: Some("main".to_string()),
            build_path: None,
            dockerfile: None,
            docker_build_stage: None,
            build_args: None,
            build_secrets: None,
            command: None,
            args: None,
            replicas: 1,
            enable_submodules: false,
            clean_cache: None,
            app_name: "my-app".to_string(),
            server_id: None,
            internal_port: Some(3000),
            is_preview: false,
            preview_deployment_id: None,
            log_path: "/tmp/deploy.log".to_string(),
            ssh_key_path: None,
            git_token: None,
            gitea_url: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            mounts: None,
            health_check: None,
            networks: None,
            placement_constraints: None,
            ports: None,
            memory_limit: None,
            cpu_limit: None,
            memory_reservation: None,
            cpu_reservation: None,
        };
        let json = serde_json::to_string(&job).unwrap();
        let parsed: DeployJob = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.deployment_id, "deploy_123");
        assert_eq!(parsed.app_name, "my-app");
        assert_eq!(parsed.build_type, BuildType::Dockerfile);
        assert_eq!(parsed.replicas, 1);
        assert!(!parsed.is_preview);
    }

    #[test]
    fn compose_deploy_job_serialization() {
        let job = ComposeDeployJob {
            deployment_id: "d_1".to_string(),
            compose_id: "c_1".to_string(),
            environment_id: "env_1".to_string(),
            app_name: "my-compose".to_string(),
            randomize: true,
            suffix: "a1b2c3d4".to_string(),
            compose_type: "docker-compose".to_string(),
            isolated_deployment: false,
            isolated_deployments_volume: false,
            server_id: None,
            log_path: "/tmp/compose.log".to_string(),
            env: None,
            enable_build: false,
        };
        let json = serde_json::to_string(&job).unwrap();
        assert!(json.contains("\"my-compose\""));
        assert!(json.contains("\"a1b2c3d4\""));
        let parsed: ComposeDeployJob = serde_json::from_str(&json).unwrap();
        assert!(parsed.randomize);
        assert_eq!(parsed.compose_type, "docker-compose");
    }

    #[test]
    fn backup_job_serialization() {
        let job = BackupJob {
            backup_id: "bak_1".to_string(),
            destination_id: "dest_1".to_string(),
            app_name: "postgres-app".to_string(),
            database_type: "postgres".to_string(),
            service_name: "pg-container".to_string(),
            database: "mydb".to_string(),
            prefix: "backups".to_string(),
            keep_latest_count: Some(5),
            backup_type: "database".to_string(),
            data_dir: None,
            backup_strategy: BackupStrategy::Full,
            last_full_backup_s3_key: None,
            incremental_max_chain: Some(6),
        };
        let json = serde_json::to_string(&job).unwrap();
        let parsed: BackupJob = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.database_type, "postgres");
        assert_eq!(parsed.keep_latest_count, Some(5));
        assert_eq!(parsed.backup_strategy, BackupStrategy::Full);
    }

    #[test]
    fn backup_job_incremental_serialization() {
        let job = BackupJob {
            backup_id: "bak_2".to_string(),
            destination_id: "dest_1".to_string(),
            app_name: "my-app".to_string(),
            database_type: "postgres".to_string(),
            service_name: "pg-container".to_string(),
            database: "mydb".to_string(),
            prefix: String::new(),
            keep_latest_count: Some(10),
            backup_type: "database".to_string(),
            data_dir: None,
            backup_strategy: BackupStrategy::Incremental,
            last_full_backup_s3_key: Some("backups/my-app/postgres/20250530_full.dump".to_string()),
            incremental_max_chain: Some(6),
        };
        let json = serde_json::to_string(&job).unwrap();
        let parsed: BackupJob = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.backup_strategy, BackupStrategy::Incremental);
        assert!(parsed.last_full_backup_s3_key.is_some());
    }

    #[test]
    fn cleanup_job_serialization() {
        let job =
            CleanupJob { server_id: "srv_1".to_string(), prune_dangling: true, min_age_hours: 24 };
        let json = serde_json::to_string(&job).unwrap();
        let parsed: CleanupJob = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.server_id, "srv_1");
        assert!(parsed.prune_dangling);
        assert_eq!(parsed.min_age_hours, 24);
    }

    #[test]
    fn restore_job_serialization() {
        let job = RestoreJob {
            backup_id: "bak_2".to_string(),
            destination_id: "dest_1".to_string(),
            app_name: "app".to_string(),
            database_type: DatabaseRestoreType::Postgres,
            service_name: "pg".to_string(),
            database: "mydb".to_string(),
            prefix: "backups".to_string(),
            s3_key: "backups/app/postgres/20250101.dump".to_string(),
            server_id: None,
            log_path: None,
            database_user: "postgres".to_string(),
            database_password: String::new(),
        };
        let json = serde_json::to_string(&job).unwrap();
        let parsed: RestoreJob = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.backup_id, "bak_2");
        assert!(matches!(parsed.database_type, DatabaseRestoreType::Postgres));
    }

    #[test]
    fn database_restore_type_all_variants() {
        let variants = [
            DatabaseRestoreType::Postgres,
            DatabaseRestoreType::Mysql,
            DatabaseRestoreType::Mariadb,
            DatabaseRestoreType::Mongo,
            DatabaseRestoreType::Libsql,
            DatabaseRestoreType::Redis,
        ];
        for v in &variants {
            let json = serde_json::to_string(v).unwrap();
            let parsed: DatabaseRestoreType = serde_json::from_str(&json).unwrap();
            assert_eq!(json, serde_json::to_string(&parsed).unwrap());
        }
        assert_eq!(variants.len(), 6);
    }

    #[test]
    fn deploy_result_fields() {
        let result = DeployResult {
            deployment_id: "d_1".to_string(),
            image: "registry/app:v1".to_string(),
            service_name: Some("my-app".to_string()),
            message: "Deployed successfully".to_string(),
        };
        assert_eq!(result.deployment_id, "d_1");
        assert_eq!(result.image, "registry/app:v1");
        assert!(result.service_name.is_some());
    }

    #[test]
    fn compose_deploy_result_fields() {
        let result = ComposeDeployResult {
            deployment_id: "d_2".to_string(),
            suffix: "abcd1234".to_string(),
            service_count: 3,
            message: "3 services deployed".to_string(),
        };
        assert_eq!(result.service_count, 3);
        assert_eq!(result.suffix, "abcd1234");
    }

    #[test]
    fn backup_result_fields() {
        let result = BackupResult {
            backup_id: "bak_1".to_string(),
            s3_key: "backups/app/pg.dump".to_string(),
            size_bytes: 1024,
            forced_full: false,
            base_full_s3_key: None,
        };
        assert_eq!(result.size_bytes, 1024);
        assert!(!result.forced_full);
    }

    #[test]
    fn backup_result_incremental_fields() {
        let result = BackupResult {
            backup_id: "bak_2".to_string(),
            s3_key: "backups/app/pg/incr_001.delta".to_string(),
            size_bytes: 256,
            forced_full: false,
            base_full_s3_key: Some("backups/app/pg/20250530_full.dump".to_string()),
        };
        assert_eq!(result.size_bytes, 256);
        assert!(result.base_full_s3_key.is_some());
    }

    #[test]
    fn cleanup_result_fields() {
        let result = CleanupResult {
            server_id: "srv_1".to_string(),
            images_removed: 5,
            containers_removed: 2,
            bytes_freed: 1024 * 1024 * 500,
        };
        assert_eq!(result.images_removed, 5);
        assert_eq!(result.containers_removed, 2);
    }

    #[test]
    fn restore_result_fields() {
        let result = RestoreResult {
            backup_id: "bak_1".to_string(),
            s3_key: "backups/app/pg.dump".to_string(),
            bytes_restored: 2048,
        };
        assert_eq!(result.bytes_restored, 2048);
    }

    #[test]
    fn deploy_job_with_preview_fields() {
        let job = DeployJob {
            deployment_id: "d_preview".to_string(),
            application_id: "app_1".to_string(),
            environment_id: "env_1".to_string(),
            build_type: BuildType::Dockerfile,
            source_type: "github".to_string(),
            docker_image: None,
            registry_url: None,
            registry_id: None,
            repository: Some("https://github.com/org/repo".to_string()),
            owner: Some("org".to_string()),
            branch: Some("feature-branch".to_string()),
            build_path: None,
            dockerfile: None,
            docker_build_stage: None,
            build_args: Some(r#"[("KEY","VAL")]"#.to_string()),
            build_secrets: None,
            command: None,
            args: None,
            replicas: 1,
            enable_submodules: false,
            clean_cache: Some(true),
            app_name: "pr-42-preview".to_string(),
            server_id: Some("srv_remote".to_string()),
            internal_port: None,
            is_preview: true,
            preview_deployment_id: Some("preview_42".to_string()),
            log_path: "/tmp/preview.log".to_string(),
            ssh_key_path: Some("/tmp/key".to_string()),
            git_token: None,
            gitea_url: None,
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            mounts: None,
            health_check: None,
            networks: None,
            placement_constraints: None,
            ports: None,
            memory_limit: None,
            cpu_limit: None,
            memory_reservation: None,
            cpu_reservation: None,
        };
        assert!(job.is_preview);
        assert_eq!(job.preview_deployment_id.as_deref(), Some("preview_42"));
        assert_eq!(job.server_id.as_deref(), Some("srv_remote"));
        assert_eq!(job.clean_cache, Some(true));
    }
}
