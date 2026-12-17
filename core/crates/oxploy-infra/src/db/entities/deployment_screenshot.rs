//! The deployment_screenshot table (P22).

use sea_orm::entity::prelude::*;

/// One row of deployment_screenshot.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "deployment_screenshot")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The deployment id.
    pub deployment_id: String,
    /// The url.
    pub url: String,
    /// The file path.
    pub file_path: String,
    /// The status.
    pub status: String,
    /// The error.
    pub error: Option<String>,
    /// The created at.
    pub created_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
