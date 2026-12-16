//! A schedule attached to a procedure, action or repo (AUT-004, P20.S03).
#![allow(missing_docs)]
use sea_orm::entity::prelude::*;
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "automation_schedule")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub organization_id: Option<String>,
    pub name: String,
    /// `procedure`, `action` or `repo`.
    pub target_type: String,
    pub target_id: String,
    /// The expression as the user wrote it (cron or plain English).
    pub expression: String,
    /// The normalised cron it fires on.
    pub cron_expression: String,
    /// IANA timezone name; `None` means the instance timezone.
    pub timezone: Option<String>,
    pub enabled: bool,
    pub last_run_at: Option<TimeDateTimeWithTimeZone>,
    pub created_by_user_id: Option<String>,
    pub created_at: TimeDateTimeWithTimeZone,
    pub updated_at: TimeDateTimeWithTimeZone,
}
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
