//! The image_scan table (P22).

use sea_orm::entity::prelude::*;

/// One row of image_scan.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "image_scan")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The deployment id.
    pub deployment_id: Option<String>,
    /// The application id.
    pub application_id: Option<String>,
    /// The image.
    pub image: String,
    /// The scanner.
    pub scanner: String,
    /// The status.
    pub status: String,
    /// The summary.
    pub summary: Option<String>,
    /// The error.
    pub error: Option<String>,
    /// The created at.
    pub created_at: DateTime,
    /// The finished at.
    pub finished_at: Option<DateTime>,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
