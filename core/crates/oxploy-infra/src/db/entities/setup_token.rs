//! The first-run setup token of a panel (IAM-037).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// The one setup token of a panel, by the SHA-256 of what was printed once.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "setup_token")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub token_hash: String,
    pub created_at: DateTime,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
