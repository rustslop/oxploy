//! Pure domain model for cloning and moving resources between servers (P05.S09).
//!
//! Covers applications, compose stacks, and managed databases (APP-005, APP-006,
//! DBS-024). Contains zero I/O: all validation, state transitions, and clone
//! naming live here.

use std::fmt;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::DomainError;
use crate::validate::validate_app_name;

/// Resource kind that can be cloned or moved between servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferResourceKind {
    /// Application service.
    Application,
    /// Docker Compose / Swarm stack service.
    Compose,
    /// Managed PostgreSQL database.
    Postgres,
    /// Managed MySQL database.
    Mysql,
    /// Managed MariaDB database.
    Mariadb,
    /// Managed MongoDB database.
    Mongo,
    /// Managed Redis database.
    Redis,
    /// Managed libSQL database.
    Libsql,
    /// Managed KeyDB database (P07.S08).
    Keydb,
    /// Managed Dragonfly database (P07.S08).
    Dragonfly,
    /// Managed ClickHouse database (P07.S08).
    Clickhouse,
    /// Managed SQLite database (P07.S08).
    Sqlite,
    /// Managed Valkey database (P07.S11).
    Valkey,
    /// Managed PostGIS database (P07.S11).
    Postgis,
    /// Managed TimescaleDB database (P07.S11).
    Timescaledb,
    /// Managed RustFS object store (P07.S11).
    Rustfs,
}

impl TransferResourceKind {
    /// Lowercase wire and database string for this resource kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Compose => "compose",
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Mongo => "mongo",
            Self::Redis => "redis",
            Self::Libsql => "libsql",
            Self::Keydb => "keydb",
            Self::Dragonfly => "dragonfly",
            Self::Clickhouse => "clickhouse",
            Self::Sqlite => "sqlite",
            Self::Valkey => "valkey",
            Self::Postgis => "postgis",
            Self::Timescaledb => "timescaledb",
            Self::Rustfs => "rustfs",
        }
    }

    /// Parse a wire or database resource kind string.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::MissingConfig`] when `raw` does not name a
    /// supported resource kind.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "application" => Ok(Self::Application),
            "compose" => Ok(Self::Compose),
            "postgres" => Ok(Self::Postgres),
            "mysql" => Ok(Self::Mysql),
            "mariadb" => Ok(Self::Mariadb),
            "mongo" => Ok(Self::Mongo),
            "redis" => Ok(Self::Redis),
            "libsql" => Ok(Self::Libsql),
            "keydb" => Ok(Self::Keydb),
            "dragonfly" => Ok(Self::Dragonfly),
            "clickhouse" => Ok(Self::Clickhouse),
            "sqlite" => Ok(Self::Sqlite),
            "valkey" => Ok(Self::Valkey),
            "postgis" => Ok(Self::Postgis),
            "timescaledb" => Ok(Self::Timescaledb),
            "rustfs" => Ok(Self::Rustfs),
            other => Err(DomainError::MissingConfig(format!(
                "unknown resource_type '{other}' (expected one of application, compose, postgres, mysql, mariadb, mongo, redis, libsql, keydb, dragonfly, clickhouse, sqlite, valkey, postgis, timescaledb, rustfs)"
            ))),
        }
    }

    /// Whether this resource kind is one of the managed database engines.
    #[must_use]
    pub const fn is_database(self) -> bool {
        matches!(
            self,
            Self::Postgres
                | Self::Mysql
                | Self::Mariadb
                | Self::Mongo
                | Self::Redis
                | Self::Libsql
                | Self::Keydb
                | Self::Dragonfly
                | Self::Clickhouse
                | Self::Sqlite
                | Self::Valkey
                | Self::Postgis
                | Self::Timescaledb
                | Self::Rustfs
        )
    }

    /// Whether a database of this kind has its row in the shared `engine_database` table, which
    /// tells its engines apart by name, rather than in a table of its own (P07.S08, P07.S11).
    #[must_use]
    pub const fn is_in_engine_database(self) -> bool {
        matches!(
            self,
            Self::Keydb
                | Self::Dragonfly
                | Self::Clickhouse
                | Self::Sqlite
                | Self::Valkey
                | Self::Postgis
                | Self::Timescaledb
                | Self::Rustfs
        )
    }

    /// Default named Docker data volume bound by managed database containers
    /// (`{app_name}-data`), or `None` for applications and compose stacks.
    #[must_use]
    pub fn default_data_volume(self, app_name: &str) -> Option<String> {
        if self.is_database() { Some(format!("{app_name}-data")) } else { None }
    }
}

impl fmt::Display for TransferResourceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Transfer operation kind persisted on a `resource_transfer` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferOperation {
    /// Duplicate a resource (and optionally copy its volume data).
    Clone,
    /// Move a resource from one server to another with verification and cleanup.
    Move,
}

impl TransferOperation {
    /// Lowercase wire and database string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clone => "clone",
            Self::Move => "move",
        }
    }

    /// Parse a persisted operation string.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::MissingConfig`] on an unknown value.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "clone" => Ok(Self::Clone),
            "move" => Ok(Self::Move),
            other => Err(DomainError::MissingConfig(format!(
                "unknown transfer operation '{other}' (expected clone or move)"
            ))),
        }
    }
}

impl fmt::Display for TransferOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Overall lifecycle status of a resource transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    /// Queued and waiting for a worker.
    Queued,
    /// Actively executing on a worker.
    Running,
    /// Finished successfully.
    Completed,
    /// Stopped because of an error; resumable from its last checkpoint.
    Failed,
    /// Cancelled before completion; resumable from its last checkpoint.
    Cancelled,
    /// Interrupted because the worker stopped mid-transfer; resumable.
    Interrupted,
}

impl TransferStatus {
    /// Lowercase wire and database string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    /// Parse a persisted status string.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::MissingConfig`] on an unknown value.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            "interrupted" => Ok(Self::Interrupted),
            other => Err(DomainError::MissingConfig(format!("unknown transfer status '{other}'"))),
        }
    }

    /// Whether a transfer in this status may be resumed.
    #[must_use]
    pub const fn is_resumable(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled | Self::Interrupted)
    }

    /// Whether a transfer in this status is currently active in the queue.
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

impl fmt::Display for TransferStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Ordered execution phase of a resumable resource transfer.
///
/// Any failure, cancellation, or crash while [`Self::is_before_verify`] is
/// `true` leaves the source server authoritative and intact. Only after
/// [`Self::VerifyingTarget`] passes does [`Self::SwitchingPointer`] atomically
/// update the database pointer before [`Self::RemovingSource`] tears down the
/// old server's artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferPhase {
    /// Created and queued; no server state changed yet.
    Pending,
    /// Stopping the workload on the source server so volumes flush cleanly.
    StoppingSource,
    /// Streaming volumes and bind mounts from source to target with checksums.
    CopyingVolumes,
    /// Starting/deploying the resource on the target server.
    StartingTarget,
    /// Verifying the target workload is running and its volumes are present.
    VerifyingTarget,
    /// Atomically switching the database `server_id` pointer to the target server.
    SwitchingPointer,
    /// Removing the old workload, proxy config, and volumes on the source server.
    RemovingSource,
    /// Transfer finished.
    Completed,
}

impl TransferPhase {
    /// Lowercase wire and database string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::StoppingSource => "stopping_source",
            Self::CopyingVolumes => "copying_volumes",
            Self::StartingTarget => "starting_target",
            Self::VerifyingTarget => "verifying_target",
            Self::SwitchingPointer => "switching_pointer",
            Self::RemovingSource => "removing_source",
            Self::Completed => "completed",
        }
    }

    /// Parse a persisted phase string.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::MissingConfig`] on an unknown value.
    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" => Ok(Self::Pending),
            "stopping_source" => Ok(Self::StoppingSource),
            "copying_volumes" => Ok(Self::CopyingVolumes),
            "starting_target" => Ok(Self::StartingTarget),
            "verifying_target" => Ok(Self::VerifyingTarget),
            "switching_pointer" => Ok(Self::SwitchingPointer),
            "removing_source" => Ok(Self::RemovingSource),
            "completed" => Ok(Self::Completed),
            other => Err(DomainError::MissingConfig(format!("unknown transfer phase '{other}'"))),
        }
    }

    /// Returns `true` when this phase precedes the post-verify pointer switch.
    ///
    /// Failures in any phase where this returns `true` must keep the source
    /// server intact and restart the source workload if it was stopped.
    #[must_use]
    pub const fn is_before_verify(self) -> bool {
        matches!(
            self,
            Self::Pending
                | Self::StoppingSource
                | Self::CopyingVolumes
                | Self::StartingTarget
                | Self::VerifyingTarget
        )
    }
}

impl fmt::Display for TransferPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Checkpoint entry for one volume or bind mount copied during a transfer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CopiedVolumeRecord {
    /// `"volume"` for a Docker named volume, or `"bind"` for a host directory.
    pub kind: String,
    /// Volume name or host path on the source server.
    pub source: String,
    /// Volume name or host path on the target server.
    pub target: String,
    /// Deterministic SHA-256 tree checksum computed on the source.
    pub source_checksum: Option<String>,
    /// Deterministic SHA-256 tree checksum computed on the target.
    pub target_checksum: Option<String>,
    /// Tar stream bytes transferred.
    pub bytes_transferred: u64,
}

/// Canonicalize a server identifier: `None`, `""`, and `"local"` all denote the
/// local Oxploy host (`None`).
#[must_use]
pub fn canonical_server_id(raw: Option<&str>) -> Option<String> {
    match raw.map(str::trim) {
        None | Some("" | "local") => None,
        Some(other) => Some(other.to_owned()),
    }
}

/// Validate that a server move targets a different server than the source.
///
/// # Errors
///
/// Returns [`DomainError::MissingConfig`] when source and target resolve to the
/// same server.
pub fn validate_move_servers(
    source_server_id: Option<&str>,
    target_server_id: Option<&str>,
) -> Result<(), DomainError> {
    if canonical_server_id(source_server_id) == canonical_server_id(target_server_id) {
        return Err(DomainError::MissingConfig(
            "source and target servers are identical; choose a different target server".to_owned(),
        ));
    }
    Ok(())
}

/// Derive a display name for a cloned resource.
#[must_use]
pub fn derive_clone_display_name(source_name: &str, requested_name: Option<&str>) -> String {
    requested_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("{source_name} (copy)"), str::to_owned)
}

/// Derive and validate a unique Docker-safe `app_name` for a cloned resource.
///
/// Uses `requested_app_name` when provided; otherwise appends `-clone-{suffix}`
/// to a sanitized prefix of `source_app_name`, keeping the result within 63
/// characters so it remains valid as a DNS label and Docker identifier.
///
/// # Errors
///
/// Returns [`DomainError::InvalidAppName`] if the resulting or requested
/// `app_name` fails [`validate_app_name`].
pub fn derive_clone_app_name(
    source_app_name: &str,
    requested_app_name: Option<&str>,
    suffix: &str,
) -> Result<String, DomainError> {
    if let Some(explicit) = requested_app_name.map(str::trim).filter(|s| !s.is_empty()) {
        validate_app_name(explicit)?;
        return Ok(explicit.to_owned());
    }

    let clean_suffix: String = suffix
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .take(8)
        .collect();
    let tail = if clean_suffix.is_empty() {
        "-clone".to_owned()
    } else {
        format!("-clone-{clean_suffix}")
    };

    let max_prefix = 63_usize.saturating_sub(tail.len());
    let mut prefix: String = source_app_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(max_prefix)
        .collect();
    while prefix.ends_with('-') || prefix.ends_with('.') {
        prefix.pop();
    }
    if prefix.is_empty() || !prefix.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        "app".clone_into(&mut prefix);
    }

    let candidate = format!("{prefix}{tail}");
    validate_app_name(&candidate)?;
    Ok(candidate)
}

/// Derive a non-colliding Docker volume name for a cloned resource.
///
/// - Database default volumes (`{source_app_name}-data`) become
///   `{clone_app_name}-data` so the cloned database binds it automatically.
/// - Compose project volumes (`{source_app_name}_{vol}`) become
///   `{clone_app_name}_{vol}` so `docker compose -p {clone_app_name}` picks
///   them up automatically.
/// - Other volumes prefixed with `{source_app_name}-` rewrite their prefix to
///   `{clone_app_name}-`.
/// - Arbitrary named volumes receive a `-clone-{suffix}` tail so cloning onto
///   the same server never overwrites or shares the source's live volume.
#[must_use]
pub fn derive_cloned_volume_name(
    source_volume: &str,
    source_app_name: &str,
    clone_app_name: &str,
    suffix: &str,
) -> String {
    if source_volume == format!("{source_app_name}-data") {
        return format!("{clone_app_name}-data");
    }
    if let Some(rest) = source_volume.strip_prefix(&format!("{source_app_name}_")) {
        return format!("{clone_app_name}_{rest}");
    }
    if let Some(rest) = source_volume.strip_prefix(&format!("{source_app_name}-")) {
        return format!("{clone_app_name}-{rest}");
    }
    let clean_suffix: String = suffix
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .take(8)
        .collect();
    if clean_suffix.is_empty() {
        format!("{source_volume}-clone")
    } else {
        format!("{source_volume}-clone-{clean_suffix}")
    }
}
