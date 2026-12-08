//! The `notification_throttle` table: persistent alert throttling and state
//! tracking keyed by `(event, resource_type, resource_id)` (NTF-019, NTF-020;
//! P13.S02).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One tracked alert condition for an event and target resource.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "notification_throttle")]
pub struct Model {
    /// Event name (`NotificationEvent::as_str()`).
    #[sea_orm(primary_key, auto_increment = false, column_name = "event")]
    pub event: String,
    /// Resource kind (for example `"server"`, `"application"`, `"server_metric"`).
    #[sea_orm(primary_key, auto_increment = false, column_name = "resource_type")]
    pub resource_type: String,
    /// Resource identifier within `resource_type`.
    #[sea_orm(primary_key, auto_increment = false, column_name = "resource_id")]
    pub resource_id: String,
    /// Current state: `"firing"` or `"ok"`.
    #[sea_orm(column_name = "state")]
    pub state: String,
    /// When the current firing episode began (`None` when `"ok"`).
    #[sea_orm(column_name = "first_triggered_at")]
    pub first_triggered_at: Option<TimeDateTimeWithTimeZone>,
    /// When the last firing notification was dispatched (governs re-alerts).
    #[sea_orm(column_name = "last_sent_at")]
    pub last_sent_at: Option<TimeDateTimeWithTimeZone>,
    /// When the last recovery notification was dispatched.
    #[sea_orm(column_name = "last_recovered_at")]
    pub last_recovered_at: Option<TimeDateTimeWithTimeZone>,
    /// Number of consecutive firing observations in the current episode.
    #[sea_orm(column_name = "consecutive_triggers")]
    pub consecutive_triggers: i32,
    /// Short summary of the most recent firing observation.
    #[sea_orm(column_name = "last_detail")]
    pub last_detail: Option<String>,
    /// When this row was last updated.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: TimeDateTimeWithTimeZone,
}

/// Relates to no single entity because keys span heterogeneous resource kinds.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
