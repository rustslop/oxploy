//! One per-service traffic rule (MSH-011, P21.S05).

use sea_orm::entity::prelude::*;

/// Row of network_policy.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "network_policy")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// Service the rule protects (its app name).
    pub service: String,
    /// The application this row belongs to.
    pub application_id: Option<String>,
    /// The server this row belongs to, where it names one.
    pub server_id: Option<String>,
    /// allow or deny.
    pub action: String,
    /// tcp, udp or any.
    pub protocol: String,
    /// Port the rule names, where it does.
    pub port: Option<i32>,
    /// Source IPv4 or CIDR, where the rule names one.
    pub source: Option<String>,
    /// Destination IPv4 or CIDR, where the rule names one.
    pub destination: Option<String>,
    /// Whether this is enabled.
    pub enabled: bool,
    /// When the row was created, seconds since the epoch.
    pub created_at: i64,
    /// When the row was last written, seconds since the epoch.
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
