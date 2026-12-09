//! Per-variable environment records (P15.S02, ENV-005 to ENV-009).

use sea_orm::entity::prelude::*;

/// One environment variable of a resource, with the flags a deploy reads.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "env_var")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The table `resource_id` names a row of: `application` or `compose`.
    pub resource_type: String,
    /// The application or the compose the variable belongs to.
    pub resource_id: String,
    /// Variable name.
    pub key: String,
    /// The value sealed with the data key (`enc:` and the ciphertext), or as
    /// it is when the panel has no key.
    pub value: String,
    /// The build of the application gets the variable.
    pub is_build_time: bool,
    /// The container of the application gets the variable.
    pub is_runtime: bool,
    /// The value has a line break.
    pub is_multiline: bool,
    /// A deploy leaves the value as it is: no reference in it is resolved.
    pub is_literal: bool,
    /// The variable belongs to the preview overlay of an application.
    pub is_preview: bool,
    /// Where the variable stands in the list.
    pub sort_order: i32,
    /// When the record was made.
    pub created_at: DateTime,
    /// When the record was last changed.
    pub updated_at: DateTime,
}

/// This table relates to no other entity: `resource_type` names the table.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
