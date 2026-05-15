# Tier 1 #1: Restore Subsystem

## Overview

Implement `oxploy-jobs::restore` mirroring `dokploy/packages/server/src/utils/restore/*.ts`. Without restore, the existing backup pipeline is dead weight — users can back up but never recover.

## Key Differences from Dokploy

1. **S3 access**: Dokploy uses `rclone` CLI subprocess; Oxploy uses `aws-sdk-s3` directly (`S3Service::get_object()` → `Vec<u8>`).
2. **Dump format**: Oxploy backup does NOT gzip. Postgres uses `--format=custom`; MySQL/MariaDB use plain SQL; Mongo uses `--archive`; LibSQL uses `.dump` text SQL. Restore must match these formats.
3. **No remote exec yet**: Dokploy restores via `execAsyncRemote` for remote servers. Oxploy has no SSH-tunneled Docker yet (Tier 1 #4). For now, restore only works on local Docker. The code path must be structured so remote execution can slot in later.

## Files to Create/Modify

### 1. `core/crates/oxploy-jobs/src/job.rs` — Add `RestoreJob`

**After line 160** (after `CleanupJob`):

```rust
// BEFORE: file ends with CleanupJob at line 160
// AFTER: add RestoreJob

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreJob {
    pub backup_id: String,
    pub destination_id: String,
    pub app_name: String,
    pub database_type: DatabaseRestoreType,
    pub service_name: String,
    pub database: String,
    pub prefix: String,
    pub s3_key: String,
    pub server_id: Option<String>,
    pub log_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DatabaseRestoreType {
    Postgres,
    Mysql,
    Mariadb,
    Mongo,
    Libsql,
    Compose,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreResult {
    pub backup_id: String,
    pub s3_key: String,
    pub bytes_restored: u64,
}
```

### 2. `core/crates/oxploy-jobs/src/lib.rs` — Register module

**Add at line 6** (after `backup`):

```rust
// BEFORE:  pub mod backup;
// AFTER:
pub mod backup;
pub mod restore;
```

**Add `RestoreFailed` variant to `JobError`** at line ~50 (after `BuildFailed`):

```rust
// BEFORE:
    BuildFailed(String),
    DeployFailed(String),
// AFTER:
    BuildFailed(String),
    DeployFailed(String),
    RestoreFailed(String),
```

### 3. `core/crates/oxploy-jobs/src/restore.rs` — New file (~300 lines)

**Module structure:**

```rust
//! Maps to: dokploy/packages/server/src/utils/restore/

use oxploy_domain::id::BackupId;
use oxploy_infra::db::services::infra::{
    find_backup_by_id, find_destination_by_id,
    find_postgres_by_id, find_mysql_by_id, find_mariadb_by_id,
    find_mongo_by_id, find_libsql_by_id,
};
use oxploy_infra::s3::S3Service;
use sea_orm::DatabaseConnection;
use tracing::instrument;
use crate::job::{BackupJob, RestoreJob, RestoreResult, DatabaseRestoreType};
use crate::{JobError, JobResult};
```

**Main entry point** — mirrors `backup.rs::run_backup`:

```rust
/// Restore a database from an S3 backup.
///
/// Pipeline:
/// 1. Load destination config from DB
/// 2. Download backup file from S3 via `get_object`
/// 3. Find the running container for the service
/// 4. Execute restore command via `docker exec -i` piping data as stdin
/// 5. Verify restore succeeded
#[instrument(skip(db, s3, docker), fields(
    backup_id = %job.backup_id,
    database_type = ?job.database_type,
    app_name = %job.app_name,
))]
pub async fn run_restore(
    db: &DatabaseConnection,
    s3: &S3Service,
    docker: &DockerClient,
    job: RestoreJob,
) -> JobResult<RestoreResult>
```

**Step-by-step pipeline:**

1. `find_destination_by_id(db, &job.destination_id)?` — get S3 config
2. `s3.get_object(&job.s3_key)?` — download backup bytes (replaces `rclone cat`)
3. `find_container_for_service(docker, &job.service_name)?` — `docker ps -q --filter label`
4. Match on `job.database_type` → dispatch to engine-specific restore function
5. Return `RestoreResult`

**Container discovery helper:**

```rust
/// Find the running container ID for a Swarm service by name.
/// Equivalent to: `docker ps -q --filter "label=com.docker.swarm.service.name={service_name}"`
async fn find_container_for_service(
    docker: &DockerClient,
    service_name: &str,
) -> JobResult<String>
```

Uses `bollard::container::ListContainers` with filters.

**Engine-specific restore functions:**

```rust
/// Postgres: pipe custom-format dump to `pg_restore -U postgres -d {db} --clean --if-exists`
async fn restore_postgres(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    username: &str,
    data: &[u8],
) -> JobResult<()>

/// MySQL: pipe SQL to `mysql -u root -p'{password}' {db}`
async fn restore_mysql(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()>

/// MariaDB: pipe SQL to `mariadb -u '{user}' -p'{password}' {db}`
async fn restore_mariadb(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()>

/// Mongo: pipe archive to `mongorestore --username '{user}' --password '{pass}' --authenticationDatabase admin --db {db} --archive --drop`
async fn restore_mongo(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()>

/// LibSQL: pipe SQL text to `sqlite3 /var/lib/libsql/{db}`
async fn restore_libsql(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    data: &[u8],
) -> JobResult<()>
```

**Compose restore** — delegates to one of the above based on metadata:

```rust
/// Compose restore: reads metadata from backup entity to determine which DB type
/// is embedded, then delegates to the appropriate engine restore.
async fn restore_compose(
    db: &DatabaseConnection,
    docker: &DockerClient,
    job: &RestoreJob,
    data: &[u8],
) -> JobResult<()>
```

**Docker exec helper:**

```rust
/// Execute a command inside a container, piping data as stdin.
/// Returns stdout bytes.
async fn exec_with_stdin(
    docker: &DockerClient,
    container_id: &str,
    cmd: &[&str],
    stdin_data: &[u8],
) -> JobResult<Vec<u8>>
```

Uses `bollard::exec::CreateExec` + `StartExec` with `AttachStdin: true, StdinOnce: true`.

### 4. `core/crates/oxploy-api/src/routers/backup.rs` — Add restore endpoint

**Add restore endpoint** (new route):

```rust
/// POST /api/backup/:id/restore
/// Trigger a restore job for a specific backup.
pub async fn restore_backup(
    Path(backup_id): Path<String>,
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<RestoreResponse>, AppError>
```

Implementation:
1. Load backup entity from DB via `find_backup_by_id`
2. Load the associated DB entity (postgres/mysql/etc.) to get credentials
3. Build `RestoreJob` from backup + destination + DB entity
4. Enqueue via apalis
5. Return job ID

### 5. `core/crates/oxploy-api/src/routers/mod.rs` — Wire route

Add `.route("/api/backup/:id/restore", post(backup::restore_backup))` to the router tree.

### 6. Tests

**Unit tests in `restore.rs`:**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    // Test restore command generation per engine
    #[test]
    fn postgres_restore_command_includes_clean_and_if_exists() { ... }

    #[test]
    fn mysql_restore_command_uses_root_user() { ... }

    #[test]
    fn mongo_restore_command_includes_drop_flag() { ... }

    #[test]
    fn libsql_restore_targets_sqld_dir() { ... }

    // Test container filter generation
    #[test]
    fn container_filter_uses_swarm_service_label() { ... }
}
```

**Integration test `core/tests/restore.rs`:**

Requires testcontainers (Postgres + MinIO). Tests the full pipeline:
1. Deploy a Postgres container, insert test data
2. Run backup job → S3
3. Drop the test data
4. Run restore job from S3
5. Verify data is recovered

## Credential Lookup Strategy

Each backup entity has FK references: `postgres_id`, `mysql_id`, `mariadb_id`, `mongo_id`, `libsql_id`. The restore endpoint loads the referenced entity to extract:

| Engine | Username source | Password source |
|--------|----------------|-----------------|
| Postgres | `postgres.database_user` | (no password needed for local docker exec) |
| MySQL | hardcoded `root` | `mysql.database_root_password` |
| MariaDB | `mariadb.database_user` | `mariadb.database_password` |
| Mongo | `mongo.database_user` | `mongo.database_password` |
| LibSQL | (none) | (none) |

These are looked up from the infra service functions (`find_postgres_by_id`, etc.).

## Why not web-server restore?

Dokploy's `web-server.ts` restores the Dokploy control plane itself (filesystem + Postgres DB). This is Dokploy-specific self-backup that would need different design in Oxploy (separate CLI command, not a job). Defer to Tier 5.

## Convention Compliance Checklist

- [x] `#![deny(unsafe_code)]` — no unsafe needed
- [x] `thiserror` errors via `JobError::RestoreFailed` — no new error crate
- [x] No `unwrap()`/`expect()` — use `?` and `ok_or_else`
- [x] `#[instrument]` on `run_restore` and all public async fns
- [x] `&str` in function args, no unnecessary String
- [x] ULID newtypes — use `BackupId` for backup_id
- [x] SeaORM `find()` for entity lookups, not raw SQL
- [x] `tokio::process::Command` for docker exec, never shell concatenation

## Future Integration (after Tier 1)

- Remote restore via `execAsyncRemote` SSH tunnel (blocked on Tier 1 #4)
- Schedule-triggered restore (blocked on Tier 1 #2 cron driver)
- Web-server / self-backup restore (Tier 5 feature gap)
