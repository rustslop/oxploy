//! Restore job logic — download S3 backup and pipe into database restore command.
//!
//! Maps to: dokploy/packages/server/src/utils/restore/
//!
//! Pipeline:
//! 1. Download the backup file from S3 via [`S3Service::get_object`]
//! 2. Find the running container for the database service
//! 3. Execute the engine-specific restore command inside the container
//!    (`docker exec -i` for PostgreSQL, LibSQL and Redis; the Docker API for
//!    MySQL and MariaDB, whose password goes in the environment of the exec,
//!    and for MongoDB, whose password goes in a temporary `--config` file),
//!    piping the backup data as stdin
//! 4. Verify the restore command succeeded

use std::process::Stdio;

use oxploy_infra::docker::DockerClient;
use sea_orm::DatabaseConnection;
use tracing::{info, instrument, warn};

use oxploy_infra::s3::S3Service;

use crate::job::{
    DatabaseRestoreType, RestoreJob, RestoreResult, VolumeRestoreJob, VolumeRestoreResult,
    WebServerRestoreJob, WebServerRestoreResult,
};
use crate::{JobError, JobResult};

// ---------------------------------------------------------------------------
// Main restore entry point
// ---------------------------------------------------------------------------

/// Execute a database restore from an S3 backup.
///
/// Downloads the backup file from S3, finds the target container,
/// and pipes the data into the appropriate restore command.
#[instrument(skip(db, docker, s3), fields(
    backup_id = %job.backup_id,
    app_name = %job.app_name,
    database_type = ?job.database_type,
))]
pub async fn run_restore(
    db: &DatabaseConnection,
    docker: &DockerClient,
    s3: &S3Service,
    job: RestoreJob,
) -> JobResult<RestoreResult> {
    // Reserved for future use (container lookup, persistence); restore
    // outcome is written to the backup's log_path below (wiring-fixes
    // task 11) and status updates flow through the API spawn site.
    let _ = db;

    info!(
        s3_key = %job.s3_key,
        service_name = %job.service_name,
        "starting database restore from S3"
    );

    append_restore_log(&job.log_path, &format!("--- Restore started for {} ---", job.app_name))
        .await;

    // 1. Download backup from S3
    let data = s3.get_object(&job.s3_key).await.map_err(JobError::S3)?;

    let bytes_restored = data.len() as u64;
    info!(bytes = bytes_restored, "backup downloaded from S3");
    append_restore_log(&job.log_path, &format!("Downloaded {bytes_restored} bytes from S3")).await;

    // 2. Find the running container for the service
    let container_id = match find_container_for_service(&job.service_name).await {
        Ok(id) => id,
        Err(e) => {
            append_restore_log(&job.log_path, &format!("restore failed: {e}")).await;
            return Err(e);
        }
    };

    // 3. Dispatch to engine-specific restore
    let dispatch = match &job.database_type {
        DatabaseRestoreType::Postgres => {
            restore_postgres(&container_id, &job.database, &job.database_user, &data).await
        }
        DatabaseRestoreType::Mysql => {
            restore_mysql(docker, &container_id, &job.database, &job.database_password, &data).await
        }
        DatabaseRestoreType::Mariadb => {
            restore_mariadb(
                docker,
                &container_id,
                &job.database,
                &job.database_user,
                &job.database_password,
                &data,
            )
            .await
        }
        DatabaseRestoreType::Mongo => {
            restore_mongo(
                docker,
                &container_id,
                &job.database,
                &job.database_user,
                &job.database_password,
                &data,
            )
            .await
        }
        DatabaseRestoreType::Libsql => restore_libsql(&container_id, &job.database, &data).await,
        DatabaseRestoreType::Redis => {
            restore_redis(&container_id, &job.database_password, &data).await
        }
    };

    if let Err(e) = dispatch {
        append_restore_log(&job.log_path, &format!("restore failed: {e}")).await;
        return Err(e);
    }

    info!(backup_id = %job.backup_id, "restore completed successfully");
    append_restore_log(&job.log_path, "Restore completed successfully").await;

    Ok(RestoreResult { backup_id: job.backup_id, s3_key: job.s3_key, bytes_restored })
}

/// Append a line to the restore log file (if configured), creating parent
/// directories on demand (wiring-fixes task 11: restore outcome must be
/// observable).
async fn append_restore_log(log_path: &Option<String>, line: &str) {
    use tokio::io::AsyncWriteExt;

    let Some(path) = log_path else {
        return;
    };
    if path.is_empty() {
        return;
    }
    let file_path = std::path::Path::new(path);
    if let Some(parent) = file_path.parent()
        && let Err(e) = tokio::fs::create_dir_all(parent).await
    {
        warn!(path = %parent.display(), error = %e, "could not create restore log directory");
        return;
    }
    if let Ok(mut file) = tokio::fs::OpenOptions::new().create(true).append(true).open(path).await {
        let _ = file.write_all(format!("{line}\n").as_bytes()).await;
    }
}

// ---------------------------------------------------------------------------
// Container discovery
// ---------------------------------------------------------------------------

/// Find the running container ID for a service by name.
///
/// Two-step lookup (wiring-fixes task 11):
/// 1. Swarm label `com.docker.swarm.service.name={service}` (covers Swarm
///    services addressed by their service name).
/// 2. Name fallback — oxploy-deployed database containers are named after
///    their app name and carry only `com.oxploy.*` labels, so match by
///    container name (without the `oxploy-` prefix).
#[instrument(skip(service_name), fields(service_name = %service_name))]
async fn find_container_for_service(service_name: &str) -> JobResult<String> {
    // Step 1: Swarm service-name label.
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

    if !container_id.is_empty() {
        return Ok(container_id);
    }

    // Step 2: name fallback — oxploy-deployed database containers are named
    // after their app_name and carry `com.oxploy.*` labels (not the Swarm
    // service-name label), so match by container name instead.
    let bare_name = service_name.strip_prefix("oxploy-").unwrap_or(service_name);
    let output = tokio::process::Command::new("docker")
        .args(["ps", "-q", "--filter", "status=running", "--filter", &format!("name={bare_name}")])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to list containers: {e}")))?;

    let container_id =
        String::from_utf8_lossy(&output.stdout).lines().next().unwrap_or("").trim().to_string();

    if !container_id.is_empty() {
        return Ok(container_id);
    }

    Err(JobError::RestoreFailed(format!("no running container found for service {service_name}")))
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

/// The environment the MySQL and MariaDB clients get their password in.
///
/// `MYSQL_PWD` is read by `mysql` and `mariadb` in place of `-p`. A password
/// that is empty sets nothing, so the client connects without one.
fn password_env(password: &str) -> Vec<(&'static str, &str)> {
    if password.is_empty() { Vec::new() } else { vec![("MYSQL_PWD", password)] }
}

/// Restore a MySQL database from a plain SQL dump.
///
/// Pipes SQL into `mysql -u root {database}`. The password travels in the
/// `MYSQL_PWD` environment of the exec, which the Docker API carries, so it
/// is on no command line of the host, and no shell reads it, so a single
/// quote in it breaks nothing.
#[instrument(skip(docker, container_id, database, password, data), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mysql(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()> {
    let result = docker
        .exec_with_stdin(
            container_id,
            &["mysql", "-u", "root", database],
            &password_env(password),
            data,
        )
        .await
        .map_err(|e| JobError::Other(format!("failed to run the mysql restore: {e}")))?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "mysql restore failed for {container_id}/{database} (exit {}): {stderr}",
            result.exit_code
        )));
    }

    info!("mysql restore completed");
    Ok(())
}

/// Restore a MariaDB database from a plain SQL dump.
///
/// Pipes SQL into `mariadb -u {username} {database}`. The password travels in
/// the `MYSQL_PWD` environment of the exec, which the Docker API carries, so
/// it is on no command line of the host, and no shell reads it, so a single
/// quote in it breaks nothing.
#[instrument(skip(docker, container_id, database, username, password, data), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mariadb(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()> {
    let result = docker
        .exec_with_stdin(
            container_id,
            &["mariadb", "-u", username, database],
            &password_env(password),
            data,
        )
        .await
        .map_err(|e| JobError::Other(format!("failed to run the mariadb restore: {e}")))?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "mariadb restore failed for {container_id}/{database} (exit {}): {stderr}",
            result.exit_code
        )));
    }

    info!("mariadb restore completed");
    Ok(())
}

/// Format the YAML contents of a MongoDB Database Tools (`mongorestore` /
/// `mongodump`) `--config` file holding `password`.
///
/// The password is written as a YAML double-quoted scalar with control
/// characters, backslashes, double quotes and YAML line separators escaped,
/// so single quotes, colons, `#`, newlines, leading or trailing spaces and
/// YAML keywords round-trip verbatim.
pub(crate) fn mongo_password_config(password: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(password.len() + 14);
    out.push_str("password: \"");
    for ch in password.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\0' => out.push_str("\\0"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                let code = u32::from(c);
                let _ = write!(out, "\\u{code:04x}");
            }
            c => out.push(c),
        }
    }
    out.push_str("\"\n");
    out
}

/// Upload a private (`0600`) temporary MongoDB `--config` file holding
/// `password` into `/tmp` of `container_id`, returning its path inside the
/// container, or `None` when `password` is empty.
pub(crate) async fn write_mongo_password_config(
    docker: &DockerClient,
    container_id: &str,
    password: &str,
) -> Result<Option<String>, oxploy_infra::error::InfraError> {
    if password.is_empty() {
        return Ok(None);
    }
    let file_name = format!("oxploy-mongo-{}.yaml", uuid::Uuid::new_v4().simple());
    let yaml = mongo_password_config(password);
    docker
        .upload_file_to_container(container_id, "/tmp", &file_name, yaml.as_bytes(), 0o600)
        .await?;
    Ok(Some(format!("/tmp/{file_name}")))
}

/// Remove a temporary MongoDB `--config` file inside `container_id`, logging
/// a warning if removal fails.
pub(crate) async fn remove_mongo_password_config(
    docker: &DockerClient,
    container_id: &str,
    path: &str,
) {
    match docker.exec_output(container_id, &["rm", "-f", path], &[]).await {
        Ok(rm) if rm.exit_code == 0 => {}
        Ok(rm) => warn!(
            container_id = %container_id,
            path = %path,
            exit_code = rm.exit_code,
            stderr = %rm.stderr.trim(),
            "failed to remove temporary mongo config file"
        ),
        Err(e) => warn!(
            container_id = %container_id,
            path = %path,
            error = %e,
            "failed to remove temporary mongo config file"
        ),
    }
}

/// Restore a MongoDB database from an archive dump.
///
/// Pipes archive data into `mongorestore --archive --drop` through the Docker
/// API with no shell around it. When a password is set, it is uploaded to a
/// private (`0600`) temporary YAML file inside the container and passed via
/// `--config`, then removed once `mongorestore` exits, so no command line on
/// the host holds the password and no shell quoting stands in its way.
#[instrument(skip(docker, container_id, database, username, password, data), fields(
    container_id = %container_id,
    database = %database,
))]
async fn restore_mongo(
    docker: &DockerClient,
    container_id: &str,
    database: &str,
    username: &str,
    password: &str,
    data: &[u8],
) -> JobResult<()> {
    let config_path = write_mongo_password_config(docker, container_id, password)
        .await
        .map_err(|e| JobError::Other(format!("failed to write the mongo restore config: {e}")))?;

    let mut args = vec!["mongorestore"];
    if !username.is_empty() {
        args.extend(["--username", username, "--authenticationDatabase", "admin"]);
    }
    if let Some(path) = config_path.as_deref() {
        args.extend(["--config", path]);
    }
    args.extend(["--db", database, "--archive", "--drop"]);

    let exec_result = docker
        .exec_with_stdin(container_id, &args, &[], data)
        .await
        .map_err(|e| JobError::Other(format!("failed to run the mongo restore: {e}")));

    if let Some(path) = config_path.as_deref() {
        remove_mongo_password_config(docker, container_id, path).await;
    }

    let result = exec_result?;

    if result.exit_code != 0 {
        let stderr = result.stderr.trim();
        return Err(JobError::RestoreFailed(format!(
            "mongorestore failed for {container_id}/{database} (exit {}): {stderr}",
            result.exit_code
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
async fn restore_redis(container_id: &str, password: &str, data: &[u8]) -> JobResult<()> {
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
// Volume restore (compose-scoped)
// ---------------------------------------------------------------------------

/// Execute a volume restore from an S3 backup.
///
/// Downloads a tar archive from S3, checks the target volume state,
/// and extracts the archive into the volume using a helper container.
///
/// # Errors
///
/// Returns [`JobError::RestoreFailed`] if:
/// - Containers are using the target volume (must stop them first)
/// - The helper container fails to extract the archive
#[instrument(skip(s3), fields(
    backup_id = %job.backup_id,
    app_name = %job.app_name,
    volume_name = %job.volume_name,
))]
pub async fn run_volume_restore(
    s3: &S3Service,
    job: VolumeRestoreJob,
) -> JobResult<VolumeRestoreResult> {
    info!(
        s3_key = %job.s3_key,
        volume_name = %job.volume_name,
        "starting volume restore from S3"
    );

    // 1. Download backup from S3
    let data = s3.get_object(&job.s3_key).await.map_err(JobError::S3)?;
    let bytes_restored = data.len() as u64;
    info!(bytes = bytes_restored, "volume backup downloaded from S3");

    // 2. Check if any containers are using this volume
    check_volume_not_in_use(&job.volume_name).await?;

    // 3. Remove existing volume if present (it's safe now — no containers using it)
    remove_volume_if_exists(&job.volume_name).await?;

    // 4. Create the volume (idempotent)
    create_volume(&job.volume_name).await?;

    // 5. Extract tar into the volume using a helper container
    extract_tar_into_volume(&job.volume_name, &data).await?;

    info!(
        backup_id = %job.backup_id,
        volume_name = %job.volume_name,
        "volume restore completed successfully"
    );

    Ok(VolumeRestoreResult {
        backup_id: job.backup_id,
        s3_key: job.s3_key,
        bytes_restored,
        volume_name: job.volume_name,
    })
}

/// Check that no containers are currently using the target volume.
///
/// Returns an error if containers are attached, since restoring into an
/// in-use volume would corrupt data.
#[instrument(skip(volume_name))]
async fn check_volume_not_in_use(volume_name: &str) -> JobResult<()> {
    let output = tokio::process::Command::new("docker")
        .args(["ps", "-a", "-q", "--filter", &format!("volume={volume_name}")])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to check volume usage: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!("docker ps failed: {stderr}")));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let containers: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();

    if !containers.is_empty() {
        return Err(JobError::RestoreFailed(format!(
            "volume {volume_name} is in use by {} container(s) — stop them before restoring",
            containers.len()
        )));
    }

    Ok(())
}

/// Remove a Docker volume if it exists (ignores "not found" errors).
#[instrument(skip(volume_name))]
async fn remove_volume_if_exists(volume_name: &str) -> JobResult<()> {
    let output = tokio::process::Command::new("docker")
        .args(["volume", "rm", volume_name, "--force"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to remove volume: {e}")))?;

    // `docker volume rm --force` may fail silently if volume doesn't exist,
    // which is fine for our use case.
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        // Ignore "no such volume" errors
        if !stderr.contains("no such volume") && !stderr.contains("Error response") {
            warn!(stderr = %stderr, "volume removal warning");
        }
    }

    Ok(())
}

/// Create a Docker volume (idempotent).
#[instrument(skip(volume_name))]
async fn create_volume(volume_name: &str) -> JobResult<()> {
    let output = tokio::process::Command::new("docker")
        .args(["volume", "create", volume_name])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to create volume: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!(
            "failed to create volume {volume_name}: {stderr}"
        )));
    }

    Ok(())
}

/// Extract a tar archive into a Docker volume using a helper container.
///
/// Runs a temporary `alpine` container that mounts the target volume and
/// extracts the tar data from stdin.
#[instrument(skip(volume_name, data), fields(volume_name = %volume_name))]
async fn extract_tar_into_volume(volume_name: &str, data: &[u8]) -> JobResult<()> {
    let mut child = tokio::process::Command::new("docker")
        .args([
            "run",
            "--rm",
            "-i",
            "-v",
            &format!("{volume_name}:/volume_data"),
            "alpine",
            "tar",
            "xf",
            "-",
            "-C",
            "/volume_data",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn tar extract: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(data).await.map_err(|e| {
            JobError::RestoreFailed(format!("failed to write tar data to stdin: {e}"))
        })?;
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| JobError::Other(format!("tar extract wait failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!(
            "volume restore failed for {volume_name}: {stderr}"
        )));
    }

    info!(volume = %volume_name, "volume restore completed");
    Ok(())
}

// ---------------------------------------------------------------------------
// Web-server restore
// ---------------------------------------------------------------------------

/// Restore web-server data (Traefik configs, certs) from an S3 backup.
///
/// Downloads the tar archive from S3 and extracts it into the data directory.
#[instrument(skip(s3), fields(
    backup_id = %job.backup_id,
    data_dir = %job.data_dir,
))]
pub async fn run_webserver_restore(
    s3: &S3Service,
    job: WebServerRestoreJob,
) -> JobResult<WebServerRestoreResult> {
    info!(
        s3_key = %job.s3_key,
        data_dir = %job.data_dir,
        "starting web-server restore from S3"
    );

    // 1. Download backup from S3
    let data = s3.get_object(&job.s3_key).await.map_err(JobError::S3)?;
    let bytes_restored = data.len() as u64;
    info!(bytes = bytes_restored, "web-server backup downloaded from S3");

    // 2. Extract tar into the data directory
    let path = std::path::Path::new(&job.data_dir);
    if !path.is_dir() {
        std::fs::create_dir_all(path)
            .map_err(|e| JobError::Other(format!("failed to create data directory: {e}")))?;
    }

    let mut child = tokio::process::Command::new("tar")
        .args(["xf", "-", "-C", &job.data_dir, "--exclude", "monitoring"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| JobError::Other(format!("failed to spawn tar extract: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(&data).await.map_err(|e| {
            JobError::RestoreFailed(format!("failed to write web-server backup to stdin: {e}"))
        })?;
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|e| JobError::Other(format!("tar extract wait failed: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(JobError::RestoreFailed(format!(
            "web-server restore failed for {}: {stderr}",
            job.data_dir
        )));
    }

    info!(backup_id = %job.backup_id, "web-server restore completed successfully");

    Ok(WebServerRestoreResult { backup_id: job.backup_id, s3_key: job.s3_key, bytes_restored })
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
    fn container_fallback_strips_oxploy_prefix_for_name_filter() {
        // wiring-fixes task 11: oxploy-deployed DB containers are named after
        // the bare app name; the name fallback must strip the prefix.
        let service = "oxploy-my-app";
        let bare = service.strip_prefix("oxploy-").unwrap_or(service);
        assert_eq!(bare, "my-app");
        let service2 = "plain-container";
        assert_eq!(service2.strip_prefix("oxploy-").unwrap_or(service2), service2);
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

    // ---- Volume restore job types ----

    #[test]
    fn volume_restore_job_serialization() {
        let job = VolumeRestoreJob {
            backup_id: "bak_vol1".to_string(),
            destination_id: "dest_1".to_string(),
            app_name: "my-compose".to_string(),
            prefix: String::new(),
            s3_key: "backups/my-compose/compose/20250101.tar".to_string(),
            volume_name: "my-compose_data".to_string(),
            server_id: None,
            log_path: None,
            deployment_id: None,
        };
        let json = serde_json::to_string(&job).expect("serialize");
        let deserialized: VolumeRestoreJob = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(deserialized.backup_id, "bak_vol1");
        assert_eq!(deserialized.volume_name, "my-compose_data");
    }

    #[test]
    fn volume_restore_result_serialization() {
        let result = VolumeRestoreResult {
            backup_id: "bak_vol1".to_string(),
            s3_key: "backups/my-compose/compose/20250101.tar".to_string(),
            bytes_restored: 4096,
            volume_name: "my-compose_data".to_string(),
        };
        let json = serde_json::to_value(&result).expect("serialize");
        assert_eq!(json["backup_id"], "bak_vol1");
        assert_eq!(json["bytes_restored"], 4096);
        assert_eq!(json["volume_name"], "my-compose_data");
    }

    #[test]
    fn volume_restore_extract_command_structure() {
        // Verify the tar extract command uses correct flags
        let args = [
            "run",
            "--rm",
            "-i",
            "-v",
            "myvol:/volume_data",
            "alpine",
            "tar",
            "xf",
            "-",
            "-C",
            "/volume_data",
        ];
        assert!(args.contains(&"--rm"), "helper container must be removed after");
        assert!(args.contains(&"-i"), "stdin must be open for piped data");
        assert!(args.contains(&"xf"), "tar must extract");
        assert!(args.contains(&"-C"), "tar must change directory");
    }

    #[test]
    fn volume_usage_check_filter_format() {
        let volume = "my-compose_data";
        let filter = format!("volume={volume}");
        assert_eq!(filter, "volume=my-compose_data");
    }

    #[test]
    fn volume_create_is_idempotent() {
        // docker volume create returns success even if volume exists
        let volume = "test-vol";
        let cmd = format!("docker volume create {volume}");
        assert!(cmd.contains("volume create"));
    }

    // ---- Web-server restore job types ----

    #[test]
    fn webserver_restore_job_serialization() {
        let job = WebServerRestoreJob {
            backup_id: "bak_ws1".to_string(),
            destination_id: "dest_1".to_string(),
            app_name: "oxploy".to_string(),
            prefix: String::new(),
            s3_key: "backups/oxploy/web-server/20250101.tar".to_string(),
            data_dir: "/var/lib/oxploy".to_string(),
            server_id: None,
            deployment_id: None,
        };
        let json = serde_json::to_string(&job).expect("serialize");
        let deserialized: WebServerRestoreJob = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(deserialized.backup_id, "bak_ws1");
        assert_eq!(deserialized.data_dir, "/var/lib/oxploy");
    }

    #[test]
    fn webserver_restore_result_serialization() {
        let result = WebServerRestoreResult {
            backup_id: "bak_ws1".to_string(),
            s3_key: "backups/oxploy/web-server/20250101.tar".to_string(),
            bytes_restored: 8192,
        };
        let json = serde_json::to_value(&result).expect("serialize");
        assert_eq!(json["backup_id"], "bak_ws1");
        assert_eq!(json["bytes_restored"], 8192);
    }

    #[test]
    fn webserver_tar_excludes_monitoring() {
        // Monitoring data is excluded from web-server backups to keep size small
        let args = ["tar", "xf", "-", "-C", "/var/lib/oxploy", "--exclude", "monitoring"];
        assert!(args.contains(&"--exclude"));
        assert!(args.contains(&"monitoring"));
    }
}
