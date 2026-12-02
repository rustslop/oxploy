//! A saved task: running it puts the same job on the queue as the manual
//! route of its kind (JOB-018, P02.S08).

use sea_orm::entity::prelude::*;

use super::enums::JobKind;

/// One saved task.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "task_template")]
pub struct Model {
    /// ULID, generated when the template is saved.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// What the user calls it.
    pub name: String,
    /// An optional note.
    pub description: Option<String>,
    /// Which kind of job a run puts on the queue.
    pub kind: JobKind,
    /// The id of what the kind acts on: an application, a compose, a backup
    /// or a database record.
    pub target_id: String,
    /// The user who saved it.
    pub created_by: Option<String>,
    /// When it was saved.
    pub created_at: TimeDateTimeWithTimeZone,
    /// When it was last changed.
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
