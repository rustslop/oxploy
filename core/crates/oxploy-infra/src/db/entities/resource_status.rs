//! What the status poller keeps for one resource between two polls
//! (RUN-032, RUN-033).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// The restart tracking of one application, compose, database or preview
/// deployment.
///
/// The key is the resource's kind (`application`, `compose`, `postgres`,
/// `preview_deployment`, ...) and its id. A resource has a row only once it
/// has restarted or been stopped by the restart limit.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "resource_status")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "resourceType")]
    pub resource_type: String,
    #[sea_orm(primary_key, auto_increment = false, column_name = "resourceId")]
    pub resource_id: String,
    /// Restarts of the current generation of containers or tasks.
    pub restart_count: i32,
    /// Set once the limit was reached and the resource was stopped for it, so
    /// that it is told of once and not stopped again on every poll.
    pub restart_limit_reached: bool,
    /// When the last restart was seen.
    pub last_restart_at: Option<TimeDateTimeWithTimeZone>,
    /// What the restart count belongs to: the Swarm service version, or the id
    /// of the oldest container of the resource. A new generation starts the
    /// count again.
    pub generation: Option<String>,
}

/// The `resource_status` table relates to no other entity: its key is a kind
/// name and an id of that kind's table.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
