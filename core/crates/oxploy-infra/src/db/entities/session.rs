//! Maps to: dokploy/packages/server/src/db/schema/session.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// User session model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "session")]
pub struct Model {
    /// Unique session ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// When the session expires.
    #[sea_orm(column_name = "expires_at")]
    pub expires_at: DateTime,
    /// Session token (hashed via SHA-256, unique).
    pub token: String,
    /// Creation timestamp.
    #[sea_orm(column_name = "created_at")]
    pub created_at: DateTime,
    /// Last update timestamp.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: DateTime,
    /// Client IP address.
    #[sea_orm(column_name = "ip_address")]
    pub ip_address: Option<String>,
    /// Client user agent string.
    #[sea_orm(column_name = "user_agent")]
    pub user_agent: Option<String>,
    /// Reference to the owning user.
    #[sea_orm(column_name = "user_id")]
    pub user_id: String,
    /// If impersonating, the admin user ID who initiated impersonation.
    #[sea_orm(column_name = "impersonated_by")]
    pub impersonated_by: Option<String>,
    /// Currently active organization ID for this session.
    #[sea_orm(column_name = "active_organization_id")]
    pub active_organization_id: Option<String>,
    /// Whether the session has been explicitly revoked.
    #[sea_orm(column_name = "is_revoked")]
    pub is_revoked: bool,
    /// When the session was last used (rolling refresh).
    #[sea_orm(column_name = "last_active_at")]
    pub last_active_at: Option<DateTime>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
}

impl ActiveModelBehavior for ActiveModel {}
