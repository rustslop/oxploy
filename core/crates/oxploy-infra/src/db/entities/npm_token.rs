//! The npm_token table (P22).

use sea_orm::entity::prelude::*;

/// One row of npm_token.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "npm_token")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The user id.
    pub user_id: String,
    /// The name.
    pub name: String,
    /// The token hash.
    pub token_hash: String,
    /// The access.
    pub access: String,
    /// The package pattern.
    pub package_pattern: Option<String>,
    /// The expires at.
    pub expires_at: Option<DateTime>,
    /// The revoked at.
    pub revoked_at: Option<DateTime>,
    /// The last used at.
    pub last_used_at: Option<DateTime>,
    /// The created at.
    pub created_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
