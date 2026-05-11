//! Maps to: dokploy/packages/server/src/db/schema/preview-deployments.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

use super::enums::ApplicationStatus;

/// Preview deployment model (PR-based preview environments).
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "preview_deployments")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "previewDeploymentId")]
    pub preview_deployment_id: String,
    pub branch: String,
    pub pull_request_id: String,
    pub pull_request_number: String,
    pub pull_request_url: String,
    pub pull_request_title: String,
    pub pull_request_comment_id: String,
    pub preview_status: ApplicationStatus,
    #[sea_orm(unique)]
    pub app_name: String,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: String,
    #[sea_orm(column_name = "domainId")]
    pub domain_id: Option<String>,
    pub created_at: String,
    pub expires_at: Option<String>,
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
        belongs_to = "super::domain::Entity",
        from = "Column::DomainId",
        to = "super::domain::Column::DomainId"
    )]
    Domain,
}

impl ActiveModelBehavior for ActiveModel {}
