//! One member of a Postgres cluster (MSH-014, P21.S07).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Row of database_cluster_member.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "database_cluster_member")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub cluster_id: String,
    pub database_id: String,
    pub server_id: String,
    pub role: String,
    pub reachable: bool,
    pub replay_lag_bytes: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
