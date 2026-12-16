//! Multi-node placement of one application service (MSH-006, P21.S04).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Row of service_placement.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "service_placement")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub application_id: String,
    pub service_name: String,
    pub servers: Json,
    pub desired_replicas: i32,
    pub strategy: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
