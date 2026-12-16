//! The credential_check table (P22).

use sea_orm::entity::prelude::*;

/// One row of credential_check.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "credential_check")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The resource type.
    pub resource_type: String,
    /// The resource id.
    pub resource_id: String,
    /// The env key.
    pub env_key: String,
    /// The kind.
    pub kind: String,
    /// The confidence.
    pub confidence: String,
    /// The value preview.
    pub value_preview: String,
    /// The verified status.
    pub verified_status: String,
    /// The verified detail.
    pub verified_detail: Option<String>,
    /// The checked by.
    pub checked_by: Option<String>,
    /// The checked at.
    pub checked_at: Option<DateTime>,
    /// The created at.
    pub created_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
