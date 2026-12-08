//! SP-initiated SAML 2.0 pending `AuthnRequest` correlation row (P14.S06, IAM-017).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Pending SP-initiated SAML `AuthnRequest` waiting for its ACS callback.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "saml_pending_request")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    #[sea_orm(column_name = "provider_id")]
    pub provider_id: String,
    #[sea_orm(column_name = "request_id", unique)]
    pub request_id: String,
    #[sea_orm(column_name = "relay_state", unique)]
    pub relay_state: String,
    #[sea_orm(column_name = "idp_entity_id", column_type = "Text")]
    pub idp_entity_id: String,
    #[sea_orm(column_name = "acs_url", column_type = "Text")]
    pub acs_url: String,
    #[sea_orm(column_name = "acs_binding")]
    pub acs_binding: String,
    #[sea_orm(column_name = "expected_binding")]
    pub expected_binding: String,
    #[sea_orm(column_name = "request_binding")]
    pub request_binding: Option<String>,
    #[sea_orm(column_name = "acs_index")]
    pub acs_index: Option<i32>,
    #[sea_orm(column_name = "acs_is_default")]
    pub acs_is_default: bool,
    #[sea_orm(column_name = "link_user_id")]
    pub link_user_id: Option<String>,
    #[sea_orm(column_name = "created_at")]
    pub created_at: DateTime,
    #[sea_orm(column_name = "expires_at")]
    pub expires_at: DateTime,
    #[sea_orm(column_name = "consumed_at")]
    pub consumed_at: Option<DateTime>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
#[allow(clippy::empty_enums)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
