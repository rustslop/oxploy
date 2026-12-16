//! A multi-node Postgres cluster (MSH-014, P21.S07, Experimental).

use sea_orm::entity::prelude::*;

/// Row of database_cluster.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "database_cluster")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// The Postgres service the cluster is anchored on.
    pub postgres_id: String,
    /// Database id of the current primary member.
    pub primary_database_id: String,
    /// manual or automatic.
    pub failover_mode: String,
    /// Whether automatic failover may act.
    pub auto_failover_enabled: bool,
    /// Cluster status word.
    pub status: String,
    /// When the row was created, seconds since the epoch.
    pub created_at: i64,
    /// When the row was last written, seconds since the epoch.
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
