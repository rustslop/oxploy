//! A CLI sign-in waiting for approval in a browser (IAM-036).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// One `oxploy login` run: `pending` until the person approves or denies it,
/// then `consumed` once the CLI has collected its key.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "cli_login_request")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The short code the person types or follows, as it is shown.
    pub user_code: String,
    /// The SHA-256 of the device code the CLI polls with.
    pub device_code_hash: String,
    pub device_name: String,
    /// The scopes the approved key gets.
    pub scopes: Json,
    pub expires_in_days: Option<i32>,
    /// `pending`, `approved`, `denied` or `consumed`.
    pub status: String,
    /// The user who approved it.
    pub approved_by: Option<String>,
    /// The key made for it, once the CLI collected it.
    pub api_key_id: Option<String>,
    pub client_ip: Option<String>,
    pub created_at: DateTime,
    pub expires_at: DateTime,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
