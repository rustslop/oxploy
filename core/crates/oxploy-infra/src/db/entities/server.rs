//! Server entity.

use sea_orm::entity::prelude::*;

/// Remote server model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "servers")]
pub struct Model {
    /// Unique server ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Human-readable server name.
    pub name: String,
    /// Server IP address or hostname.
    pub ip_address: String,
    /// SSH port.
    pub port: i32,
    /// SSH username.
    pub username: String,
    /// Associated SSH key ID.
    pub ssh_key_id: Option<String>,
    /// Server status.
    pub status: String,
    /// Server role (deploy or build).
    pub server_type: String,
    /// Organization this server belongs to.
    pub organization_id: String,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::ssh_key::Entity",
        from = "Column::SshKeyId",
        to = "super::ssh_key::Column::Id"
    )]
    SshKey,
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl ActiveModelBehavior for ActiveModel {}
