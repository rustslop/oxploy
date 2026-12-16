//! One per-service traffic rule (MSH-011, P21.S05).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Row of network_policy.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "network_policy")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub service: String,
    pub application_id: Option<String>,
    pub server_id: Option<String>,
    pub action: String,
    pub protocol: String,
    pub port: Option<i32>,
    pub source: Option<String>,
    pub destination: Option<String>,
    pub enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
