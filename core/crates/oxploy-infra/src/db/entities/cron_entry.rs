//! One row per cron registration of the scheduler (JOB-015, P02.S07).
//!
//! A cron entry outlives no registration: the scheduler writes the row when it
//! registers the cron and deletes it when it removes the cron, so an entry that
//! was disabled and enabled again is registered again from that moment.

use sea_orm::entity::prelude::*;

/// What the scheduler remembers about one cron entry between its fires.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "cron_entry")]
pub struct Model {
    /// The scheduler's key for the entry: a `schedule` id, `backup:{backup_id}`
    /// or `cleanup:{server_id}`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub key: String,
    /// When the scheduler registered the entry, or registered it again after
    /// removing it. No run due before this moment counts as missed.
    pub first_registered_at: TimeDateTimeWithTimeZone,
    /// When the cron last fired for the entry, and the moment a missed run was
    /// replayed or told of in its place.
    pub last_fired_at: Option<TimeDateTimeWithTimeZone>,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
