//! Maps to: dokploy/packages/server/src/db/schema/Resend.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Resend notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "resend")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "resendId")]
    pub resend_id: String,
    pub api_key: String,
    pub from_address: String,
    pub to_addresses: Json,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
