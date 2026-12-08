//! Short-lived WebAuthn passkey ceremony state (IAM-021, P14.S08).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Persisted WebAuthn registration or authentication challenge state.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "passkey_challenge")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub kind: String,
    pub user_id: Option<String>,
    pub state_json: String,
    pub expires_at: DateTime,
    pub created_at: DateTime,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
