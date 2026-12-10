//! What a run of a volume backup stopped and has not started again (P08.S08,
//! BAK-028).
//!
//! One row is one run: the `job` that archives the volume. It is written before
//! the run stops a container or scales a Swarm service to zero, and changed as
//! each is started again, so it always names exactly what is stopped and has
//! to come back. A worker that dies leaves the row behind, and the sweeper of
//! `oxploy-jobs/src/recovery.rs` starts again what it names once no worker
//! holds the run.

use sea_orm::entity::prelude::*;

/// What one run of a volume backup still has to start again.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "volume_backup_hold")]
pub struct Model {
    /// The `job` row of the run.
    #[sea_orm(primary_key, auto_increment = false)]
    pub job_id: String,
    /// The server whose Docker daemon has what the run stopped; `None` for
    /// the local server.
    pub server_id: Option<String>,
    /// What is stopped and has to be started again, as
    /// `oxploy_jobs::backup::Stopped` writes it: the containers by id, and
    /// the Swarm services with the replicas each one had.
    pub stopped: Json,
    /// When the run first stopped something.
    pub held_at: TimeDateTimeWithTimeZone,
}

/// This table relates to no other entity: the row has to outlive the run it
/// names, since it is the only thing left that can start again what the run
/// stopped.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
