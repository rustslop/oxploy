//! The npm_package table (P22).

use sea_orm::entity::prelude::*;

/// One row of npm_package.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "npm_package")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The name.
    pub name: String,
    /// The dist tags.
    pub dist_tags: String,
    /// The created at.
    pub created_at: DateTime,
    /// The updated at.
    pub updated_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
