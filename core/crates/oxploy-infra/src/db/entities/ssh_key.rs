//! SSH key entity.

use sea_orm::entity::prelude::*;

/// SSH key pair for server access.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ssh_keys")]
pub struct Model {
    /// Unique SSH key ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Public key content.
    pub public_key: String,
    /// Private key content (encrypted at rest).
    pub private_key: String,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
