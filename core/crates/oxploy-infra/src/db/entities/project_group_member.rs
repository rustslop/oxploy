//! The project_group_member table (P22).

use sea_orm::entity::prelude::*;

/// One row of project_group_member.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "project_group_member")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The group id.
    pub group_id: String,
    /// The application id.
    pub application_id: String,
    /// The created at.
    pub created_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
