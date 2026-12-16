//! One member of a Postgres cluster (MSH-014, P21.S07).

use sea_orm::entity::prelude::*;

/// Row of database_cluster_member.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "database_cluster_member")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// The cluster this member belongs to.
    pub cluster_id: String,
    /// The Postgres service of this member.
    pub database_id: String,
    /// The server this row belongs to, where it names one.
    pub server_id: String,
    /// primary, replica or fenced.
    pub role: String,
    /// Whether the member answered the last check.
    pub reachable: bool,
    /// Replay lag of this member in bytes at the last check.
    pub replay_lag_bytes: i64,
    /// When the row was created, seconds since the epoch.
    pub created_at: i64,
    /// When the row was last written, seconds since the epoch.
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
