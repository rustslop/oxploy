//! Maps to: dokploy/packages/server/src/db/schema/Ntfy.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Ntfy notification provider.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ntfy")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "ntfyId")]
    pub ntfy_id: String,
    pub server_url: String,
    pub topic: String,
    pub access_token: Option<String>,
    pub priority: i32,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
