//! Multi-node placement of one application service (MSH-006, P21.S04).

use sea_orm::entity::prelude::*;

/// Row of service_placement.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "service_placement")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// The application this row belongs to.
    pub application_id: String,
    /// Name of the placed service.
    pub service_name: String,
    /// Assignments as JSON: server_id and replicas per node.
    pub servers: Json,
    /// Total replicas wanted across the nodes.
    pub desired_replicas: i32,
    /// Placement strategy name.
    pub strategy: String,
    /// When the row was created, seconds since the epoch.
    pub created_at: i64,
    /// When the row was last written, seconds since the epoch.
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
