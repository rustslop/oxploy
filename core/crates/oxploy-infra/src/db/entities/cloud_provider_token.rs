//! A token that reaches an account at a cloud provider (CLD-001, P11.S07).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "cloud_provider_token")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "cloudProviderTokenId")]
    pub cloud_provider_token_id: String,
    pub name: String,
    /// The provider, as `oxploy_cloud::CloudProvider::as_str` spells it.
    pub provider: String,
    /// The token, stored `enc:`-encrypted. It is never sent in an answer.
    pub token: String,
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
    /// When the provider last accepted the token; `None` until the first
    /// time it did.
    #[sea_orm(column_name = "validatedAt")]
    pub validated_at: Option<String>,
}

pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
