//! Audit log entity.

use sea_orm::entity::prelude::*;

/// Audit trail record.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "audit_logs")]
pub struct Model {
    /// Unique audit log ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// User who performed the action.
    pub user_id: Option<String>,
    /// Action performed.
    pub action: String,
    /// Resource type affected.
    pub resource_type: String,
    /// Resource ID affected.
    pub resource_id: Option<String>,
    /// Additional details (JSON).
    pub details: Option<Json>,
    /// IP address of the client.
    pub ip_address: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
