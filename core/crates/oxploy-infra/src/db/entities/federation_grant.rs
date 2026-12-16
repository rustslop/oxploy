//! A scoped grant this panel issued to a peer (MSH-009, P21.S03): hash only.

use sea_orm::entity::prelude::*;

/// Row of federation_grant.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "federation_grant")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// SHA-256 of the presented token, hex. The plaintext is never stored.
    pub token_hash: String,
    /// Scopes carried, as a JSON array of strings.
    pub scopes: Json,
    /// Whether the grant was revoked.
    pub revoked: bool,
    /// When the grant was last presented, seconds since the epoch.
    pub last_used_at: Option<i64>,
    /// When the credential stops working, seconds since the epoch.
    pub expires_at: Option<i64>,
    /// When the row was created, seconds since the epoch.
    pub created_at: i64,
    /// When the row was last written, seconds since the epoch.
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
