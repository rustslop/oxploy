//! Scale-to-zero and edge-cache settings of one application (MSH-012/013, P21.S06).

use sea_orm::entity::prelude::*;

/// Row of app_scale_config.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "app_scale_config")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// The application this row belongs to.
    pub application_id: String,
    /// Whether this is enabled.
    pub enabled: bool,
    /// Idle seconds before the service stops.
    pub idle_timeout_secs: i64,
    /// Requests held while waking before a 503.
    pub max_waiting: i32,
    /// Seconds a held request waits for the wake.
    pub wake_timeout_secs: i64,
    /// Port the origin listens on.
    pub origin_port: i32,
    /// Whether the edge cache is on for this application.
    pub edge_cache_enabled: bool,
    /// Edge cache byte cap for this application.
    pub cache_max_bytes: i64,
    /// When the row was created, seconds since the epoch.
    pub created_at: i64,
    /// When the row was last written, seconds since the epoch.
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
