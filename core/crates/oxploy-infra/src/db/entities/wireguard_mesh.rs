//! The one panel-wide WireGuard mesh row (MSH-004, P21.S02).

use sea_orm::entity::prelude::*;

/// Row of wireguard_mesh.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "wireguard_mesh")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// UDP port the mesh listens on.
    pub listen_port: i32,
    /// Whether this is enabled.
    pub enabled: bool,
    /// When the row was last written, seconds since the epoch.
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
