//! Maps to: no upstream table (P05.S15, BLD-026)
//!
//! One row is a CI token: the credential an external CI uses to register an
//! already-built image against one application. Only the hash of the token is
//! stored. See the migration that creates the table.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// A CI token, scoped to one application.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ci_token")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "ciTokenId")]
    pub ci_token_id: String,
    #[sea_orm(column_name = "applicationId")]
    pub application_id: String,
    pub name: String,
    /// The SHA-256 of the token, as lowercase hex.
    #[sea_orm(column_name = "tokenHash")]
    pub token_hash: String,
    /// The start of the token, to tell one from another in a list.
    pub prefix: String,
    #[sea_orm(column_name = "createdBy")]
    pub created_by: Option<String>,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: TimeDateTimeWithTimeZone,
    #[sea_orm(column_name = "updatedAt")]
    pub updated_at: TimeDateTimeWithTimeZone,
    #[sea_orm(column_name = "lastUsedAt")]
    pub last_used_at: Option<TimeDateTimeWithTimeZone>,
    #[sea_orm(column_name = "expiresAt")]
    pub expires_at: Option<TimeDateTimeWithTimeZone>,
    /// When the token was revoked; a revoked token authenticates nothing.
    #[sea_orm(column_name = "revokedAt")]
    pub revoked_at: Option<TimeDateTimeWithTimeZone>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::application::Entity",
        from = "Column::ApplicationId",
        to = "super::application::Column::ApplicationId"
    )]
    Application,
}

impl Related<super::application::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Application.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
