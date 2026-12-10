//! The `server_transfer` table: one row per server that is being moved to
//! another instance, or was (SRV-022, P11.S09).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Where a server stands between two instances.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "server_transfer")]
pub struct Model {
    /// The server.
    #[sea_orm(primary_key, auto_increment = false, column_name = "serverId")]
    pub server_id: String,
    /// `transferring`, `transferred` or `failed` on the instance that gives
    /// the server away; `claimed` on the one that takes it.
    pub status: String,
    /// The instance the server goes to, or the one it came from.
    #[sea_orm(column_name = "otherInstanceUrl")]
    pub other_instance_url: Option<String>,
    /// The public key the other instance signs with, as the bundle named it;
    /// kept by the instance that takes the server.
    #[sea_orm(column_name = "otherInstanceKey")]
    pub other_instance_key: Option<String>,
    /// The export the bundle was given on the instance that gives it away.
    #[sea_orm(column_name = "exportId")]
    pub export_id: Option<String>,
    /// Why a transfer did not end well.
    pub error: Option<String>,
    /// When the transfer began, in seconds since the epoch.
    #[sea_orm(column_name = "startedAt")]
    pub started_at: Option<i64>,
    /// When it ended, in seconds since the epoch.
    #[sea_orm(column_name = "finishedAt")]
    pub finished_at: Option<i64>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
}

impl Related<super::server::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Server.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
