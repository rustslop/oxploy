//! Maps to: dokploy/packages/server/src/db/schema/Schedule.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

use super::enums::{ScheduleType, ShellType};

/// Cron schedule for automated tasks.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "schedule")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "scheduleId")]
    pub schedule_id: String,
    pub name: String,
    pub description: Option<String>,
    pub cron_expression: String,
    pub app_name: String,
    pub service_name: Option<String>,
    pub shell_type: ShellType,
    pub schedule_type: ScheduleType,
    pub command: String,
    pub script: Option<String>,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    /// Owning organization (upstream 0169 org-scoping; replaces userId).
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: Option<String>,
    pub enabled: bool,
    pub timezone: Option<String>,
    pub created_at: String,
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::ApplicationId"
    )]
    Application,
    #[sea_orm(
        belongs_to = "super::compose::Entity",
        from = "Column::ComposeId",
        to = "super::compose::Column::ComposeId"
    )]
    Compose,
    #[sea_orm(
        belongs_to = "super::server::Entity",
        from = "Column::ServerId",
        to = "super::server::Column::ServerId"
    )]
    Server,
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl ActiveModelBehavior for ActiveModel {}
