//! Scale-to-zero and edge-cache settings of one application (MSH-012/013, P21.S06).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Row of app_scale_config.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "app_scale_config")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub application_id: String,
    pub enabled: bool,
    pub idle_timeout_secs: i64,
    pub max_waiting: i32,
    pub wake_timeout_secs: i64,
    pub origin_port: i32,
    pub edge_cache_enabled: bool,
    pub cache_max_bytes: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
