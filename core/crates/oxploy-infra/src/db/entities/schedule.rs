//! Schedule entity.

use sea_orm::entity::prelude::*;

/// Cron schedule for automated tasks.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "schedules")]
pub struct Model {
    /// Unique schedule ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Schedule name.
    pub name: String,
    /// Cron expression.
    pub cron_expression: String,
    /// Command to execute.
    pub command: Option<String>,
    /// Shell type (bash or sh).
    pub shell_type: String,
    /// Target service type.
    pub schedule_type: String,
    /// Target service ID.
    pub service_id: String,
    /// Whether schedule is enabled.
    pub enabled: bool,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
