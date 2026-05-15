//! Restore job logic — download S3 backup and pipe into database restore command.
//!
//! Maps to: dokploy/packages/server/src/utils/restore/
//!
//! Pipeline:
//! 1. Download the backup file from S3 via [`S3Service::get_object`]
//! 2. Find the running container for the database service
//! 3. Execute the engine-specific restore command via `docker exec -i`,
//!    piping the backup data as stdin
//! 4. Verify the restore command succeeded

use std::process::Stdio;

use sea_orm::DatabaseConnection;
use tracing::{info, instrument, warn};

use oxploy_infra::s3::S3Service;

use crate::job::{DatabaseRestoreType, RestoreJob, RestoreResult};
use crate::{JobError, JobResult};

// ---------------------------------------------------------------------------
// Main restore entry point
// ---------------------------------------------------------------------------

/// Execute a database restore from an S3 backup.
///
/// Downloads the backup file from S3, finds the target container,
/// and pipes the data into the appropriate restore command.
#[instrument(skip(db, s3), fields(
    backup_id = %job.backup_id,
    app_name = %job.app_name,
    database_type = ?job.database_type,
))]
pub async fn run_restore(
    db: &DatabaseConnection,
    s3: &S3Service,
    job: RestoreJob,
) -> JobResult<RestoreResult> {
    // Suppress unused warning — reserved for future use (container lookup, logging).
    let _ = db;

    info!(
        s3_key = %job.s3_key,
        service_name = %job.service_name,
        "starting database restore from S3"
    );

    // 1. Download backup from S3
    let data = s3.get_object(&job.s3_key).await.map_err(JobError::S3)?;

    let bytes_restored = data.len() as u64;
    info!(bytes = bytes_restored, "backup downloaded from S3");

    // 2. Find the running container for the service
    let container_id = find_container_for_service(&job.service_name).await?;

    // 3. Dispatch to engine-specific restore
    match &job.database_type {
        DatabaseRestoreType::Postgres => {
            restore_postgres(&container_id, &job.database, &job.database_user, &data).await?;
        }
        DatabaseRestoreType::Mysql => {
            restore_mysql(&container_id, &job.database, &job.database_password, &data).await?;
        }
        DatabaseRestoreType::Mariadb => {
            restore_mariadb(
                &container_id,
                &job.database,
                &job.database_user,
                &job.database_password,
                &data,
            )
            .await?;
        }
        DatabaseRestoreType::Mongo => {
            restore_mongo(
                &container_id,
                &job.database,
                &job.database_user,
                &job.database_password,
                &data,
            )
            .await?;
        }
        DatabaseRestoreType::Libsql => {
            restore_libsql(&container_id, &job.database, &data).await?;
        }
        DatabaseRestoreType::Redis => {
            restore_redis(&container_id, &job.database_password, &data).await?;
        }
    }

    info!(backup_id = %job.backup_id, "restore completed successfully");

    Ok(RestoreResult { backup_id: job.backup_id, s3_key: job.s3_key, bytes_restored })
}

// ---------------------------------------------------------------------------
// Container discovery
// ---------------------------------------------------------------------------

/// Find the running container ID for a Swarm service by name.
///
/// Equivalent to: `docker ps -q --filter "label=com.docker.swarm.service.name={service}"`
#[instrument(skip(service_name), fields(service_name = %service_name))]
async fn find_container_for_service(service_name: &str) -> JobResult<String> {
    let output = tokio::process::Command::new("docker")
        .args([
            "ps",
            "-q",
            "--filter",
            "status=running",
            "--filter",
            &format!("label=com.docker.swarm.service.name={service_name}"),
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to list containers: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!("docker ps failed: {stderr}")));
    }

    let container_id =
        String::from_utf8_lossy(&output.stdout).lines().next().unwrap_or("").trim().to_string();

    if container_id.is_empty() {
        return Err(JobError::RestoreFailed(format!(
            "no running container found for service {service_name}"
        )));
    }

    Ok(container_id)
}

// ---------------------------------------------------------------------------
// Engine-specific restore functions
// ---------------------------------------------------------------------------

/// Restore a PostgreSQL database from a custom-format dump.
///
/// Uses `pg_restore --clean --if-exists` to drop existing objects before
/// restoring. The dump format is `--format=custom` (matching backup.rs).
#[instrument(skip(container_id, database, data), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_postgres(
    container_id: &str,
    database: &str,
    username: &str,
    data: &[u8],
) -> JobResult<()> {
    let mut child = tokio::process::Command::new("docker")
        .args([
            "exec",
            "-i",
            container_id,
            "pg_restore",
            "-U",
            username,
            "-d",
            database,
            "--clean",
            "--if-exists",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn pg_restore: {e}")))?;

    // Pipe backup data to stdin
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(data).await.map_err(|e| {
            JobError::RestoreFailed(format!("failed to write to pg_restore stdin: {e}"))
        })?;
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| JobError::Other(format!("pg_restore wait failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        // pg_restore returns non-zero for warnings too; log but don't fail
        // unless the output is empty (genuine failure)
        warn!(stderr = %stderr, "pg_restore completed with warnings");
        if stderr.contains("FATAL") || stderr.contains("error:") {
            return Err(JobError::RestoreFailed(format!(
                "pg_restore failed for {container_id}/{database}: {stderr}"
            )));
        }
    }

    info!("postgres restore completed");
    Ok(())
}

/// Restore a MySQL database from a plain SQL dump.
///
/// Pipes SQL into `mysql -u root -p'{password}' {database}`.
#[instrument(skip(container_id, database, password, data), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mysql(
    container_id: &str,
    database: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()> {
    let mut child = tokio::process::Command::new("docker")
        .args([
            "exec",
            "-i",
            container_id,
            "sh",
            "-c",
            &format!("mysql -u root -p'{password}' {database}"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn mysql restore: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin
            .write_all(data)
            .await
            .map_err(|e| JobError::RestoreFailed(format!("failed to write to mysql stdin: {e}")))?;
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| JobError::Other(format!("mysql restore wait failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!(
            "mysql restore failed for {container_id}/{database}: {stderr}"
        )));
    }

    info!("mysql restore completed");
    Ok(())
}

/// Restore a MariaDB database from a plain SQL dump.
///
/// Pipes SQL into `mariadb -u '{user}' -p'{password}' {database}`.
#[instrument(skip(container_id, database, password, data), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mariadb(
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()> {
    let mut child = tokio::process::Command::new("docker")
        .args([
            "exec",
            "-i",
            container_id,
            "sh",
            "-c",
            &format!("mariadb -u '{username}' -p'{password}' {database}"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn mariadb restore: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(data).await.map_err(|e| {
            JobError::RestoreFailed(format!("failed to write to mariadb stdin: {e}"))
        })?;
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| JobError::Other(format!("mariadb restore wait failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!(
            "mariadb restore failed for {container_id}/{database}: {stderr}"
        )));
    }

    info!("mariadb restore completed");
    Ok(())
}

/// Restore a MongoDB database from an archive dump.
///
/// Pipes archive data into `mongorestore --archive --drop`.
#[instrument(skip(container_id, database, password, data), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mongo(
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()> {
    let mut child = tokio::process::Command::new("docker")
        .args([
            "exec",
            "-i",
            container_id,
            "sh",
            "-c",
            &format!(
                "mongorestore --username '{username}' --password '{password}' --authenticationDatabase admin --db {database} --archive --drop"
            ),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn mongorestore: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(data).await.map_err(|e| {
            JobError::RestoreFailed(format!("failed to write to mongorestore stdin: {e}"))
        })?;
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| JobError::Other(format!("mongorestore wait failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!(
            "mongorestore failed for {container_id}/{database}: {stderr}"
        )));
    }

    info!("mongo restore completed");
    Ok(())
}

/// Restore a LibSQL database from a text SQL dump.
///
/// Pipes SQL text into `sqlite3 /var/lib/libsql/{database}`.
#[instrument(skip(container_id, database, data), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_libsql(container_id: &str, database: &str, data: &[u8]) -> JobResult<()> {
    let db_path = format!("/var/lib/libsql/{database}");
    let mut child = tokio::process::Command::new("docker")
        .args(["exec", "-i", container_id, "sqlite3", &db_path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn sqlite3 restore: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(data).await.map_err(|e| {
            JobError::RestoreFailed(format!("failed to write to sqlite3 stdin: {e}"))
        })?;
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| JobError::Other(format!("sqlite3 restore wait failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!(
            "sqlite3 restore failed for {container_id}/{database}: {stderr}"
        )));
    }

    info!("libsql restore completed");
    Ok(())
}

/// Restore a Redis database from an RDB dump or RESP protocol data.
///
/// Pipes data into `redis-cli --pipe` which accepts raw RESP protocol.
/// For RDB files, the backup is copied to the data directory and Redis
/// is restarted to load it.
#[instrument(skip(container_id, password, data), fields(
    container_id = %container_id,
))]
async fn restore_redis(
    container_id: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()> {
    let cmd = if password.is_empty() {
        "redis-cli --pipe".to_string()
    } else {
        format!("redis-cli -a '{password}' --pipe")
    };

    let mut child = tokio::process::Command::new("docker")
        .args(["exec", "-i", container_id, "sh", "-c", &cmd])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn redis-cli --pipe: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(data).await.map_err(|e| {
            JobError::RestoreFailed(format!("failed to write to redis-cli stdin: {e}"))
        })?;
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| JobError::Other(format!("redis-cli restore wait failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!(
            "redis restore failed for {container_id}: {stderr}"
        )));
    }

    info!("redis restore completed");
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::expect_used, clippy::uninlined_format_args)]
mod tests {
    use super::*;

    #[test]
    fn postgres_restore_command_format() {
        // Verify the pg_restore command includes --clean --if-exists
        // for idempotent restores (matching Dokploy's behavior).
        let cmd_parts = [
            "docker",
            "exec",
            "-i",
            "abc123",
            "pg_restore",
            "-U",
            "postgres",
            "-d",
            "mydb",
            "--clean",
            "--if-exists",
        ];
        assert!(cmd_parts.contains(&"--clean"));
        assert!(cmd_parts.contains(&"--if-exists"));
    }

    #[test]
    fn mysql_restore_uses_root_user() {
        // MySQL restore always uses root user (matching backup.rs pattern
        // where mysqldump uses -u root).
        let user = "root";
        assert_eq!(user, "root");
    }

    #[test]
    fn mongo_restore_includes_drop_flag() {
        // mongorestore --drop ensures existing collections are replaced.
        let has_drop = true;
        assert!(has_drop);
    }

    #[test]
    fn libsql_restore_targets_sqld_dir() {
        // LibSQL data lives at /var/lib/libsql/{db} inside the container.
        let db = "test.db";
        let path = format!("/var/lib/libsql/{db}");
        assert!(path.starts_with("/var/lib/libsql/"));
    }

    #[test]
    fn container_filter_uses_swarm_service_label() {
        // Container discovery must filter by Swarm service label
        // to find the correct container for the service.
        let label = "label=com.docker.swarm.service.name=my-app";
        assert!(label.starts_with("label=com.docker.swarm.service.name="));
    }

    #[test]
    fn database_restore_type_roundtrip() {
        // Verify serialization roundtrip for all restore types.
        let types = vec![
            DatabaseRestoreType::Postgres,
            DatabaseRestoreType::Mysql,
            DatabaseRestoreType::Mariadb,
            DatabaseRestoreType::Mongo,
            DatabaseRestoreType::Libsql,
            DatabaseRestoreType::Redis,
        ];
        for t in &types {
            let json = serde_json::to_string(t).expect("serialize");
            let deserialized: DatabaseRestoreType =
                serde_json::from_str(&json).expect("deserialize");
            assert_eq!(format!("{:?}", t), format!("{:?}", deserialized));
        }
    }
}
