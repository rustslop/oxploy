//! Short-lived grants of a step-up confirmation (IAM-035).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// A grant that lets one user's sessions through destructive requests until
/// it expires.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "step_up_grant")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub user_id: String,
    pub token_hash: String,
    pub expires_at: DateTime,
    pub created_at: DateTime,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
