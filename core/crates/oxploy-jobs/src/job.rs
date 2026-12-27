//! What a job carries: the payload of each kind of long work.
//!
//! Maps to: dokploy/packages/server/src/utils/buildApplication.ts,
//!           dokploy/packages/server/src/utils/buildCompose.ts
//!
//! Each struct here is the payload of one
//! [`JobKind`](oxploy_infra::db::entities::enums::JobKind), stored as JSON in
//! the `payload` column of a `job` row. The row, not the struct, is what the
//! queue in [`crate::queue`] holds and claims; a worker decodes the payload
//! once it has the job. Each payload is a struct with named fields, so no
//! `Box<dyn>` is needed to tell them apart.
//!
//! A payload can hold secrets, such as a Git token or a database password.
//! Prefer a reference, like `registry_id`, over a value, and never log one.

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
    /// Replace Git LFS pointers with their files during the clone (SRC-008).
    #[serde(default)]
    pub git_lfs_enabled: bool,
    /// Clone only the newest commit of the branch (SRC-009).
    #[serde(default)]
    pub git_shallow_clone_enabled: bool,
    /// The commit the deploy is pinned to, instead of the branch tip
    /// (SRC-010).
    #[serde(default)]
    pub git_commit_sha: Option<String>,
    /// Application name (used for Swarm service name + Traefik config).
    pub app_name: String,
    /// Server ID to deploy to.
    pub server_id: Option<String>,
    /// The managed network to attach to on that server, when the deploy picks
    /// one for it (RUN-025, RUN-024). A job that carries none uses the
    /// application's own network.
    #[serde(default)]
    pub network_id: Option<String>,
    /// The log of the deployment that groups one job per server (RUN-025).
    /// The job writes to it one line when it starts and one when it ends, so
    /// that log says what became of the deploy on each server.
    #[serde(default)]
    pub group_log_path: Option<String>,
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
    /// Canonical data directory (shared with the API's `AppConfig::data_dir`)
    /// — roots the compose code dir, file mounts, and Traefik dynamic config.
    pub data_dir: String,
    /// When set, restores this rollback snapshot's recorded image and config
    /// with no rebuild (APP-009, P05.S07).
    #[serde(default)]
    pub rollback_id: Option<String>,
    /// The pull request whose head `git_commit_sha` is, when that head is on
    /// no branch of the repository (PRV-014).
    ///
    /// The pull request is from a fork, whose branch the fork has alone. The
    /// clone then asks for no branch and fetches the head where GitHub keeps
    /// it, under `refs/pull/<number>/head`. A job saved before this field
    /// existed has it missing, which reads as `None`.
    #[serde(default)]
    pub pull_request_head: Option<u64>,
    /// The preview deploys a pull request whose author is no collaborator of
    /// the repository (PRV-015).
    ///
    /// The pull request is from a fork, so the build runs code of anyone's. It
    /// gets the application's `previewEnv` overlay alone, and no production
    /// environment value, build argument or build secret. A job saved before
    /// this field existed has it missing, which reads as `false`.
    #[serde(default)]
    pub is_public_pull_request: bool,
    /// The GitHub account whose App's installation token clones the
    /// repository of a `git` source on github.com (PRV-022).
    ///
    /// An application with such a source names no GitHub account, so the
    /// preview job carries the one GitHub was asked of the pull request
    /// through: its installation may read the repository, a private one too,
    /// and the token is minted as the job runs. A `github` source names none
    /// here and takes the account of its application. A job saved before this
    /// field existed has it missing, which reads as `None`.
    #[serde(default)]
    pub github_id: Option<String>,
    /// Where a `github` source is cloned from: the pages of the GitHub whose
    /// API the `github_url` of the application's account names, when that is
    /// not GitHub's own (GIT-029).
    ///
    /// The installation token of the App is asked for on that API, and is
    /// given to that host alone. A job that names no host, one of an
    /// application with no account or with one on GitHub's own, clones
    /// github.com. A job saved before this field existed has it missing,
    /// which reads as `None`.
    #[serde(default)]
    pub github_host: Option<String>,
    /// The columns of the host of a `gitlab`, `gitea` or `bitbucket` source
    /// ([`HostColumns`], GIT-030).
    ///
    /// Its clone reads them before `owner`, `repository`, `branch` and
    /// `build_path`, since `save-gitlab-provider`, `save-gitea-provider` and
    /// `save-bitbucket-provider` write the owner, the repository, the branch
    /// and the build path of an application in the columns of its host alone. A
    /// job saved before this field existed has it missing, which reads as no
    /// column of the host.
    #[serde(default)]
    pub host_columns: HostColumns,
}

/// The columns of the host of a `gitlab`, `gitea` or `bitbucket` source
/// (GIT-030).
///
/// They are where `save-gitlab-provider`, `save-gitea-provider` and
/// `save-bitbucket-provider` write the owner, the repository, the branch and
/// the build path of an application, leaving `owner`, `repository`, `branch`
/// and `build_path` as they were.
///
/// A deploy job carries them ([`DeployJob::host_columns`]), and its clone reads
/// them before the four shared columns, so that an application saved through
/// one of those routes alone is cloned from its own repository and branch. The
/// clone of the patch editor reads the same columns in the same order.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostColumns {
    /// The owner: `gitlab_path_namespace`, or else `gitlab_owner`, for GitLab,
    /// `gitea_owner` for Gitea and `bitbucket_owner` for Bitbucket.
    pub owner: Option<String>,
    /// The repository: `gitlab_repository`, `gitea_repository`, and
    /// `bitbucket_repository_slug` or else `bitbucket_repository` for
    /// Bitbucket.
    pub repository: Option<String>,
    /// The branch: `gitlab_branch`, `gitea_branch` or `bitbucket_branch`.
    pub branch: Option<String>,
    /// The build path: `gitlab_build_path`, `gitea_build_path` or
    /// `bitbucket_build_path`.
    pub build_path: Option<String>,
}

impl HostColumns {
    /// The columns of the host of the source of `app`, as the clone of the
    /// patch editor reads them: a column that holds nothing but blanks counts
    /// as empty. A source of another kind has none.
    #[must_use]
    pub fn of(app: &oxploy_infra::db::entities::application::Model) -> Self {
        use oxploy_infra::db::entities::enums::SourceType;

        let column = |value: &Option<String>| {
            value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned)
        };
        match app.source_type {
            SourceType::Gitlab => Self {
                owner: column(&app.gitlab_path_namespace).or_else(|| column(&app.gitlab_owner)),
                repository: column(&app.gitlab_repository),
                branch: column(&app.gitlab_branch),
                build_path: column(&app.gitlab_build_path),
            },
            SourceType::Gitea => Self {
                owner: column(&app.gitea_owner),
                repository: column(&app.gitea_repository),
                branch: column(&app.gitea_branch),
                build_path: column(&app.gitea_build_path),
            },
            SourceType::Bitbucket => Self {
                owner: column(&app.bitbucket_owner),
                repository: column(&app.bitbucket_repository_slug)
                    .or_else(|| column(&app.bitbucket_repository)),
                branch: column(&app.bitbucket_branch),
                build_path: column(&app.bitbucket_build_path),
            },
            SourceType::Azure => Self {
                owner: column(&app.azure_project),
                repository: column(&app.azure_repository),
                branch: column(&app.azure_branch),
                build_path: column(&app.azure_build_path),
            },
            _ => Self::default(),
        }
    }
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
    /// Tear down volumes before deploying (`down --volumes`, upstream
    /// `freshVolumes`; compose-templates task 8).
    pub fresh_volumes: bool,
    /// The request said `fresh_volumes` and meant it (CMP-011). The worker
    /// tears volumes down only when this and `fresh_volumes` are both set.
    /// A job saved before this field existed has it missing, which reads as
    /// false, so that job never destroys volumes.
    #[serde(default)]
    pub fresh_volumes_confirmed: bool,
    /// Canonical data directory (shared with the API's `AppConfig::data_dir`)
    /// — roots the compose code dir.
    pub data_dir: String,
}

/// Database engine kind for [`DatabaseDeployJob`]: the engine, whose wire name is its slug.
pub type DatabaseDeployType = oxploy_infra::databases::Engine;

/// Job payload for deploying a managed database container.
///
/// Carries only identifiers and paths; credentials are loaded from the
/// database record by the worker at execution time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseDeployJob {
    /// Deployment record ID (links to the `deployment` table).
    pub deployment_id: String,
    /// Database engine type.
    pub database_type: DatabaseDeployType,
    /// Primary key of the database record (`postgres_id`, `mysql_id`, etc.).
    pub database_id: String,
    /// Target server ID (or `None` for the local server).
    pub server_id: Option<String>,
    /// Canonical data directory.
    pub data_dir: String,
    /// Log file path for streaming deploy logs.
    pub log_path: String,
    /// The PostgreSQL major to upgrade the data directory to, image tag and all, where this
    /// deploy is an upgrade and not a plain redeploy (DBS-031). `None` deploys as stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade_to: Option<String>,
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
    /// Backup type (database, compose, or web-server).
    pub backup_type: String,
    /// Database user for dump authentication (wiring-fixes task 10).
    pub database_user: Option<String>,
    /// Database password for dump authentication (passed via MYSQL_PWD).
    pub database_password: Option<String>,
    /// Data directory path (used for web-server backup to archive configs/certs).
    pub data_dir: Option<String>,
    /// Whether a web-server backup also exports the AES data-encryption key
    /// (upstream `includeEncryptionKey`; databases-backups task 12).
    pub include_encryption_key: bool,
    /// Target server ID (or `None` for the local server).
    #[serde(default)]
    pub server_id: Option<String>,
    /// Optional deployment record ID linked to this backup run.
    #[serde(default)]
    pub deployment_id: Option<String>,
    /// Log file of that deployment, which the job writes while it runs. A job
    /// saved before this field existed has it missing, which reads as `None`.
    #[serde(default)]
    pub log_path: Option<String>,
    /// Of a backup of one volume (`backup_type` `volume`, P08.S02): whether
    /// what uses the volume is stopped while it is copied, and started again
    /// after, however the copy went. A job saved before this field existed has
    /// it missing, which reads as `false`.
    #[serde(default)]
    pub turn_off: bool,
    /// Of a PostgreSQL backup whose row keeps a continuous archive (P08.S05):
    /// the run turns WAL archiving on in the server and takes a base backup
    /// besides the dump. A job saved before this field existed has it missing,
    /// which reads as `false`.
    #[serde(default)]
    pub wal_archiving: bool,
    /// Optional second S3 destination ID that receives a copy after the
    /// primary upload succeeds (P08.S04, BAK-013). A job saved before this
    /// field existed has it missing, which reads as `None`.
    #[serde(default)]
    pub replica_destination_id: Option<String>,
    /// CPU percentage the dump compression may use (BAK-017).
    #[serde(default)]
    pub compression_cpu_percentage: Option<i32>,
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
    /// ClickHouse — restores an archive the server made with `BACKUP DATABASE`
    /// through `RESTORE DATABASE ... FROM File(...)` (P08.S07).
    Clickhouse,
    /// SQLite — restores a `sqlite3 .dump` text into the database's file (P08.S07).
    Sqlite,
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
    /// Target server ID (or `None` for the local server).
    pub server_id: Option<String>,
    /// Log file path for streaming restore logs.
    pub log_path: Option<String>,
    /// Database username for restore auth.
    pub database_user: String,
    /// Database password for restore auth (may be empty for Postgres local).
    pub database_password: String,
    /// Optional deployment record ID linked to this restore run.
    #[serde(default)]
    pub deployment_id: Option<String>,
    /// The moment a PostgreSQL restore ends at, as RFC 3339 writes it: the
    /// data directory is replaced with a base backup and the archived WAL is
    /// replayed up to it (P08.S05). `None` restores the file of `s3_key`. A
    /// job saved before this field existed has it missing, which reads as
    /// `None`.
    #[serde(default)]
    pub restore_to: Option<String>,
    /// Whether the restore replaces what the database holds already. A
    /// ClickHouse or a SQLite restore is refused before anything changes while
    /// the database holds something and this is off (P08.S07). A job saved
    /// before this field existed has it missing, which reads as `false`.
    #[serde(default)]
    pub overwrite: bool,
    /// The data directory of this server, where a local-only backup's
    /// files live (P08.S03). A job saved before this field existed has it
    /// missing, which reads as `None`.
    #[serde(default)]
    pub data_dir: Option<String>,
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
    /// Target server ID (or `None` for the local server).
    pub server_id: Option<String>,
    /// Log file path for streaming restore logs.
    pub log_path: Option<String>,
    /// Optional deployment record ID linked to this volume restore run.
    #[serde(default)]
    pub deployment_id: Option<String>,
    /// The data directory of this server, where a local-only backup's
    /// files live (P08.S03). A job saved before this field existed has it
    /// missing, which reads as `None`.
    #[serde(default)]
    pub data_dir: Option<String>,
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
    /// Target server ID (or `None` for the local server).
    pub server_id: Option<String>,
    /// Optional deployment record ID linked to this web-server restore run.
    #[serde(default)]
    pub deployment_id: Option<String>,
    /// Log file path for streaming restore logs.
    #[serde(default)]
    pub log_path: Option<String>,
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

/// What triggered a Docker cleanup job (SRV-018).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupTrigger {
    /// Nightly scheduled Docker cleanup cron.
    #[default]
    Schedule,
    /// Automatic cleanup triggered when disk usage crossed `docker_cleanup_threshold`.
    Threshold,
    /// On-demand cleanup triggered through the API.
    Manual,
}

impl CleanupTrigger {
    /// Lowercase wire and database name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::Threshold => "threshold",
            Self::Manual => "manual",
        }
    }
}

/// Job payload for Docker resource cleanup.
///
/// Prunes old Docker images and containers to free disk space on a server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupJob {
    /// Server ID to clean up (`"local"` for the panel host).
    pub server_id: String,
    /// Whether to prune dangling images.
    pub prune_dangling: bool,
    /// Minimum age (in hours) for images to be eligible for cleanup.
    pub min_age_hours: i64,
    /// What triggered this cleanup run.
    #[serde(default)]
    pub trigger: CleanupTrigger,
    /// When `true`, runs cleanup even if disk usage is below `docker_cleanup_threshold`.
    #[serde(default)]
    pub force: bool,
    /// Whether to also prune unused Docker volumes.
    #[serde(default)]
    pub delete_unused_volumes: bool,
    /// Whether to also prune unused Docker networks.
    #[serde(default)]
    pub delete_unused_networks: bool,
}

// ---------------------------------------------------------------------------
// Resource transfer job (P05.S09)
// ---------------------------------------------------------------------------

/// Job payload for a clone of a resource, or a move of one to another server.
///
/// The payload carries only the id of the transfer: everything else, the phase
/// to resume from included, is read from the `resource_transfer` row when the
/// job runs, so a job that runs again after a worker died picks up where the
/// last one stopped.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceTransferJob {
    /// The `resource_transfer` row this job runs.
    pub transfer_id: String,
    /// `clone` or `move`.
    pub operation: String,
    /// `application`, `compose`, or a database engine.
    pub resource_type: String,
    /// The `app_name` of the resource, for the task history.
    pub app_name: String,
    /// Canonical data directory, which roots the deploy and transfer logs.
    pub data_dir: String,
}

/// What a finished transfer reports.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceTransferResult {
    /// The `resource_transfer` row.
    pub transfer_id: String,
    /// `clone` or `move`.
    pub operation: String,
    /// The id of the resource a clone made; `None` for a move.
    pub target_id: Option<String>,
    /// The volumes and bind mounts that were copied.
    pub copied_volumes: Vec<oxploy_domain::transfer::CopiedVolumeRecord>,
    /// Human-readable summary.
    pub message: String,
}

// ---------------------------------------------------------------------------
// Build job (P05.S13)
// ---------------------------------------------------------------------------

/// Job payload for a run of a `build` resource (BLD-021).
///
/// It names the build and says where its logs go. The source, the builder
/// and the registry are read from the `build` row when the job runs, so
/// nothing that can hold a secret is on the queue. The job's own id is the
/// run's id: the clone, the git key, the registry login and the log of the
/// run are named after it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildJob {
    /// The `build` row this job runs.
    pub build_id: String,
    /// The build's name, for the task history and the log's directory.
    pub build_name: String,
    /// Canonical data directory, which roots the run's log.
    pub data_dir: String,
}

/// What a finished build run reports.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildRunResult {
    /// The build that ran.
    pub build_id: String,
    /// The version built, as `1.2.3`.
    pub version: String,
    /// The image of that version: the repository and its full version tag.
    pub image: String,
    /// Every reference the version was tagged and pushed under.
    pub tags: Vec<String>,
    /// The commit built, when the source is a Git repository.
    pub commit: Option<String>,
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
    /// Replica destination targeted after the primary upload, when configured (BAK-013).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replica_destination_id: Option<String>,
    /// Whether the replica copy succeeded (`Some(true)`), failed (`Some(false)`), or none was configured (`None`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replica_uploaded: Option<bool>,
    /// Warning detail when the replica upload failed; the backup itself still succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replica_warning: Option<String>,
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
    /// Recorded `docker_cleanup_execution` row ID, when written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_id: Option<String>,
    /// Disk usage percentage before cleanup, when measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_usage_before: Option<u32>,
    /// Disk usage percentage after cleanup, when measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_usage_after: Option<u32>,
    /// `true` when cleanup was skipped because disk usage was below threshold.
    #[serde(default)]
    pub skipped: bool,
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

// ---------------------------------------------------------------------------
// Database import job (P07.S05)
// ---------------------------------------------------------------------------

/// Where a database import reads the dump from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImportSource {
    /// A dump uploaded through the API, staged as a file of the Oxploy host until the job
    /// has read it.
    Upload {
        /// The staged file, under the data directory.
        path: String,
        /// How many bytes were staged.
        size_bytes: u64,
    },
    /// An object of an S3 destination, read as a stream and never staged.
    S3 {
        /// The `destination` row whose bucket and credentials read the object.
        destination_id: String,
        /// The object's key.
        s3_key: String,
    },
}

/// Job payload for importing a dump into a database.
///
/// It names the database and where the dump is; the credentials the import runs with are
/// read from the engine row when the job runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseImportJob {
    /// Deployment record ID (links to the `deployment` table), whose log is written while
    /// the import runs.
    pub deployment_id: String,
    /// Database engine type.
    pub database_type: DatabaseDeployType,
    /// Primary key of the database record.
    pub database_id: String,
    /// Target server ID (or `None` for the local server).
    pub server_id: Option<String>,
    /// Where the dump is read.
    pub source: ImportSource,
    /// Whether the import may replace what the database holds. Without it the job ends
    /// before it writes anything when the database is not empty. A job saved before this
    /// field existed has it missing, which reads as false.
    #[serde(default)]
    pub overwrite: bool,
    /// The logical database of the server the dump goes into, when it is not the one of the
    /// row (P07.S07). `None` is the database of the row. A job saved before this field existed
    /// has it missing, which reads as `None`.
    #[serde(default)]
    pub database: Option<String>,
    /// Log file path of the deployment, written while the import runs.
    pub log_path: String,
}

/// Result of a successful database import.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseImportResult {
    /// The database the dump went into.
    pub database_id: String,
    /// How many bytes of the dump were streamed into the database's container.
    pub bytes_imported: u64,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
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
            git_lfs_enabled: false,
            git_shallow_clone_enabled: false,
            git_commit_sha: None,
            app_name: "my-app".to_string(),
            server_id: None,
            network_id: None,
            group_log_path: None,
            internal_port: Some(3000),
            is_preview: false,
            preview_deployment_id: None,
            log_path: "/tmp/deploy.log".to_string(),
            ssh_key_path: None,
            git_token: None,
            gitea_url: None,
            data_dir: "/var/lib/oxploy".to_string(),
            rollback_id: None,
            pull_request_head: None,
            is_public_pull_request: false,
            github_id: None,
            github_host: None,
            host_columns: HostColumns::default(),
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
            fresh_volumes: false,
            fresh_volumes_confirmed: false,
            data_dir: "/var/lib/oxploy".to_string(),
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
            database_user: Some("postgres".to_string()),
            database_password: None,
            data_dir: None,
            include_encryption_key: false,
            server_id: None,
            deployment_id: None,
            log_path: Some("/tmp/backup.log".to_string()),
            turn_off: false,
            wal_archiving: false,
            replica_destination_id: None,
            compression_cpu_percentage: None,
        };
        let json = serde_json::to_string(&job).unwrap();
        let parsed: BackupJob = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.database_type, "postgres");
        assert_eq!(parsed.log_path.as_deref(), Some("/tmp/backup.log"));
        assert_eq!(parsed.keep_latest_count, Some(5));
    }

    #[test]
    fn cleanup_job_serialization() {
        let job = CleanupJob {
            server_id: "srv_1".to_string(),
            prune_dangling: true,
            min_age_hours: 24,
            trigger: CleanupTrigger::Schedule,
            force: false,
            delete_unused_volumes: false,
            delete_unused_networks: false,
        };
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
            deployment_id: None,
            restore_to: None,
            overwrite: false,
            data_dir: None,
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
            DatabaseRestoreType::Clickhouse,
            DatabaseRestoreType::Sqlite,
        ];
        for v in &variants {
            let json = serde_json::to_string(v).unwrap();
            let parsed: DatabaseRestoreType = serde_json::from_str(&json).unwrap();
            assert_eq!(json, serde_json::to_string(&parsed).unwrap());
        }
        assert_eq!(variants.len(), 8);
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
            replica_destination_id: None,
            replica_uploaded: None,
            replica_warning: None,
        };
        assert_eq!(result.size_bytes, 1024);
    }

    #[test]
    fn cleanup_result_fields() {
        let result = CleanupResult {
            server_id: "srv_1".to_string(),
            images_removed: 5,
            containers_removed: 2,
            bytes_freed: 1024 * 1024 * 500,
            execution_id: None,
            disk_usage_before: None,
            disk_usage_after: None,
            skipped: false,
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
            git_lfs_enabled: false,
            git_shallow_clone_enabled: false,
            git_commit_sha: None,
            app_name: "pr-42-preview".to_string(),
            server_id: Some("srv_remote".to_string()),
            network_id: None,
            group_log_path: None,
            internal_port: None,
            is_preview: true,
            preview_deployment_id: Some("preview_42".to_string()),
            log_path: "/tmp/preview.log".to_string(),
            ssh_key_path: Some("/tmp/key".to_string()),
            git_token: None,
            gitea_url: None,
            data_dir: "/var/lib/oxploy".to_string(),
            rollback_id: None,
            pull_request_head: None,
            is_public_pull_request: false,
            github_id: None,
            github_host: None,
            host_columns: HostColumns::default(),
        };
        assert!(job.is_preview);
        assert_eq!(job.preview_deployment_id.as_deref(), Some("preview_42"));
        assert_eq!(job.server_id.as_deref(), Some("srv_remote"));
        assert_eq!(job.clean_cache, Some(true));
    }
}
