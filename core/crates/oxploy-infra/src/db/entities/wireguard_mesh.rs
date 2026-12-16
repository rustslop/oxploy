//! The one panel-wide WireGuard mesh row (MSH-004, P21.S02).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Row of wireguard_mesh.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "wireguard_mesh")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub listen_port: i32,
    pub enabled: bool,
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
