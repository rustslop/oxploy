//! The `resource_transfer` table: one row per clone or server move (P05.S09).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One clone or server move of a resource, as the job queue runs it.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "resource_transfer")]
pub struct Model {
    /// ULID, generated when the transfer is requested.
    #[sea_orm(primary_key, auto_increment = false, column_name = "transferId")]
    pub transfer_id: String,
    /// `clone` or `move`, as [`oxploy_domain::transfer::TransferOperation`] names it.
    pub operation: String,
    /// `application`, `compose`, `postgres`, `mysql`, `mariadb`, `mongo`,
    /// `redis` or `libsql`.
    pub resource_type: String,
    /// Primary key of the resource being cloned or moved.
    #[sea_orm(column_name = "sourceId")]
    pub source_id: String,
    /// `app_name` of the source resource.
    #[sea_orm(column_name = "sourceAppName")]
    pub source_app_name: String,
    /// The server the source is on; `None` is the local Oxploy host.
    #[sea_orm(column_name = "sourceServerId")]
    pub source_server_id: Option<String>,
    /// The server the clone is made on or the resource is moved to.
    #[sea_orm(column_name = "targetServerId")]
    pub target_server_id: Option<String>,
    /// Primary key of the resource a clone made; `None` for a move.
    #[sea_orm(column_name = "targetId")]
    pub target_id: Option<String>,
    /// `app_name` of the clone; `None` for a move, which keeps its own.
    #[sea_orm(column_name = "targetAppName")]
    pub target_app_name: Option<String>,
    /// Whether volume data is copied.
    pub copy_volumes: bool,
    /// Whether a move deletes the source volumes after the target is verified.
    #[sea_orm(column_name = "removeSourceData")]
    pub remove_source_data: bool,
    /// `queued`, `running`, `completed`, `failed`, `cancelled` or `interrupted`.
    pub status: String,
    /// The step the transfer last reached; what a resume starts from.
    pub phase: String,
    /// JSON array of [`oxploy_domain::transfer::CopiedVolumeRecord`]: the
    /// volumes and bind mounts already copied.
    #[sea_orm(column_name = "copiedVolumes")]
    pub copied_volumes: Option<Json>,
    /// Log file the transfer writes its progress to.
    #[sea_orm(column_name = "logPath")]
    pub log_path: Option<String>,
    /// Why the transfer failed.
    pub error: Option<String>,
    /// Replicas the source ran with before the move stopped it.
    #[sea_orm(column_name = "originalReplicas")]
    pub original_replicas: i32,
    /// The suffix that marks everything a clone made: its volumes and mounts.
    pub suffix: String,
    /// The environment a clone is created in.
    #[sea_orm(column_name = "environmentId")]
    pub environment_id: Option<String>,
    /// When the transfer was requested.
    #[sea_orm(column_name = "createdAt")]
    pub created_at: TimeDateTimeWithTimeZone,
    /// When the transfer last changed.
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::SourceServerId",
        to = "super::server::Column::ServerId"
    )]
    SourceServer,
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::TargetServerId",
        to = "super::server::Column::ServerId"
    )]
    TargetServer,
}

impl ActiveModelBehavior for ActiveModel {}
