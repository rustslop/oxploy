//! The `server_health` table: per-server reachability, disk usage, and
//! threshold-cleanup settings and state (SRV-013, SRV-014, SRV-018; P11.S05).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Per-server health check configuration and observed state.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "server_health")]
pub struct Model {
    /// Server id, or `"local"` for the panel host.
    #[sea_orm(primary_key, auto_increment = false, column_name = "server_id")]
    pub server_id: String,
    /// Whether the server is currently considered reachable.
    #[sea_orm(column_name = "is_reachable")]
    pub is_reachable: bool,
    /// Whether Docker responds on this server.
    #[sea_orm(column_name = "is_usable")]
    pub is_usable: bool,
    /// Consecutive failed reachability probes.
    #[sea_orm(column_name = "unreachable_count")]
    pub unreachable_count: i32,
    /// Consecutive failed probes required before marking unreachable and alerting.
    #[sea_orm(column_name = "unreachable_threshold")]
    pub unreachable_threshold: i32,
    /// When the current unreachable outage began.
    #[sea_orm(column_name = "unreachable_since")]
    pub unreachable_since: Option<TimeDateTimeWithTimeZone>,
    /// Whether an unreachable alert has been emitted for the current outage.
    #[sea_orm(column_name = "unreachable_alert_sent")]
    pub unreachable_alert_sent: bool,
    /// Last reachability or Docker availability error message.
    #[sea_orm(column_name = "last_reachability_error")]
    pub last_reachability_error: Option<String>,
    /// When reachability was last checked.
    #[sea_orm(column_name = "last_reachability_checked_at")]
    pub last_reachability_checked_at: Option<TimeDateTimeWithTimeZone>,
    /// Seconds between reachability checks for this server.
    #[sea_orm(column_name = "reachability_check_interval_secs")]
    pub reachability_check_interval_secs: i32,
    /// Most recently observed disk usage percentage (0..=100).
    #[sea_orm(column_name = "disk_usage_percent")]
    pub disk_usage_percent: Option<i32>,
    /// Mount point checked for disk usage (default `"/"`).
    #[sea_orm(column_name = "disk_mount")]
    pub disk_mount: String,
    /// Disk usage percentage at or above which a high-disk alert fires.
    #[sea_orm(column_name = "disk_alert_threshold")]
    pub disk_alert_threshold: i32,
    /// Whether a high-disk alert is currently active (cleared after hysteresis recovery).
    #[sea_orm(column_name = "disk_alert_active")]
    pub disk_alert_active: bool,
    /// When the last high-disk alert was sent.
    #[sea_orm(column_name = "last_disk_alert_at")]
    pub last_disk_alert_at: Option<TimeDateTimeWithTimeZone>,
    /// When disk usage was last checked.
    #[sea_orm(column_name = "last_disk_checked_at")]
    pub last_disk_checked_at: Option<TimeDateTimeWithTimeZone>,
    /// Seconds between disk checks for this server.
    #[sea_orm(column_name = "disk_check_interval_secs")]
    pub disk_check_interval_secs: i32,
    /// Disk usage percentage at or above which Docker cleanup runs.
    #[sea_orm(column_name = "docker_cleanup_threshold")]
    pub docker_cleanup_threshold: i32,
    /// Whether crossing `docker_cleanup_threshold` automatically queues cleanup.
    #[sea_orm(column_name = "auto_cleanup_on_threshold")]
    pub auto_cleanup_on_threshold: bool,
    /// Whether scheduled nightly cleanup runs even when disk usage is below threshold.
    #[sea_orm(column_name = "force_docker_cleanup")]
    pub force_docker_cleanup: bool,
    /// Whether automatic/scheduled cleanup also prunes unused Docker volumes.
    #[sea_orm(column_name = "delete_unused_volumes")]
    pub delete_unused_volumes: bool,
    /// Whether automatic/scheduled cleanup also prunes unused Docker networks.
    #[sea_orm(column_name = "delete_unused_networks")]
    pub delete_unused_networks: bool,
    /// When a threshold cleanup was last queued for this server.
    #[sea_orm(column_name = "last_cleanup_triggered_at")]
    pub last_cleanup_triggered_at: Option<TimeDateTimeWithTimeZone>,
    /// When this row was created.
    #[sea_orm(column_name = "created_at")]
    pub created_at: TimeDateTimeWithTimeZone,
    /// When this row was last updated.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// No foreign key relation because `"local"` has no row in `server`.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
