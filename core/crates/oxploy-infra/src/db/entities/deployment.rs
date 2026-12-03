//! Maps to: dokploy/packages/server/src/db/schema/deployments.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

use super::enums::DeploymentStatus;

/// Deployment record model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "deployment")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "deploymentId")]
    pub deployment_id: String,
    pub title: String,
    pub description: Option<String>,
    pub status: Option<DeploymentStatus>,
    pub log_path: String,
    pub pid: Option<String>,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: Option<String>,
    #[sea_orm(column_name = "composeId")]
    pub compose_id: Option<String>,
    #[sea_orm(column_name = "serverId")]
    pub server_id: Option<String>,
    pub is_preview_deployment: Option<bool>,
    #[sea_orm(column_name = "previewDeploymentId")]
    pub preview_deployment_id: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_message: Option<String>,
    #[sea_orm(column_name = "scheduleId")]
    pub schedule_id: Option<String>,
    #[sea_orm(column_name = "backupId")]
    pub backup_id: Option<String>,
    #[sea_orm(column_name = "rollbackId")]
    pub rollback_id: Option<String>,
    #[sea_orm(column_name = "volumeBackupId")]
    pub volume_backup_id: Option<String>,
    #[sea_orm(column_name = "buildServerId")]
    pub build_server_id: Option<String>,
    /// The deployment this one is one server's part of (RUN-025). A deploy to
    /// several servers makes one row per server under one row that has none.
    #[sea_orm(column_name = "parentDeploymentId")]
    pub parent_deployment_id: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::deployment::Entity",
        from = "Column::ParentDeploymentId",
        to = "super::deployment::Column::DeploymentId"
    )]
    Parent,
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
        belongs_to = "super::preview_deployment::Entity",
        from = "Column::PreviewDeploymentId",
        to = "super::preview_deployment::Column::PreviewDeploymentId"
    )]
    PreviewDeployment,
    #[sea_orm(
        belongs_to = "super::schedule::Entity",
        from = "Column::ScheduleId",
        to = "super::schedule::Column::ScheduleId"
    )]
    Schedule,
    #[sea_orm(
        belongs_to = "super::backup::Entity",
        from = "Column::BackupId",
        to = "super::backup::Column::BackupId"
    )]
    Backup,
    #[sea_orm(
        belongs_to = "super::rollback::Entity",
        from = "Column::RollbackId",
        to = "super::rollback::Column::RollbackId"
    )]
    Rollback,
    #[sea_orm(
        belongs_to = "super::volume_backup::Entity",
        from = "Column::VolumeBackupId",
        to = "super::volume_backup::Column::VolumeBackupId"
    )]
    VolumeBackup,
}

impl ActiveModelBehavior for ActiveModel {}
