//! The `docker_cleanup_execution` table: history of Docker cleanup runs
//! per server (SRV-018; P11.S05).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One recorded execution of Docker cleanup on a server.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "docker_cleanup_execution")]
pub struct Model {
    /// Unique execution ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "id")]
    pub id: String,
    /// Server id, or `"local"` for the panel host.
    #[sea_orm(column_name = "server_id")]
    pub server_id: String,
    /// Linked queue job ID when executed by a worker.
    #[sea_orm(column_name = "job_id")]
    pub job_id: Option<String>,
    /// What triggered the cleanup: `"schedule"`, `"threshold"`, or `"manual"`.
    #[sea_orm(column_name = "trigger")]
    pub trigger: String,
    /// Execution status: `"running"`, `"success"`, or `"failed"`.
    #[sea_orm(column_name = "status")]
    pub status: String,
    /// Disk usage percentage before cleanup, if measured.
    #[sea_orm(column_name = "disk_usage_before")]
    pub disk_usage_before: Option<i32>,
    /// Disk usage percentage after cleanup, if measured.
    #[sea_orm(column_name = "disk_usage_after")]
    pub disk_usage_after: Option<i32>,
    /// Number of stopped containers removed.
    #[sea_orm(column_name = "containers_removed")]
    pub containers_removed: i32,
    /// Number of images removed.
    #[sea_orm(column_name = "images_removed")]
    pub images_removed: i32,
    /// Estimated bytes reclaimed.
    #[sea_orm(column_name = "bytes_freed")]
    pub bytes_freed: i64,
    /// Summary or error message.
    #[sea_orm(column_name = "message")]
    pub message: Option<String>,
    /// When the cleanup run started.
    #[sea_orm(column_name = "started_at")]
    pub started_at: TimeDateTimeWithTimeZone,
    /// When the cleanup run finished.
    #[sea_orm(column_name = "finished_at")]
    pub finished_at: Option<TimeDateTimeWithTimeZone>,
}

/// No foreign key relation because `"local"` has no row in `server`.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
