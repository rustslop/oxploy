//! A multi-node Postgres cluster (MSH-014, P21.S07, Experimental).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Row of database_cluster.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "database_cluster")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub name: String,
    pub postgres_id: String,
    pub primary_database_id: String,
    pub failover_mode: String,
    pub auto_failover_enabled: bool,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
