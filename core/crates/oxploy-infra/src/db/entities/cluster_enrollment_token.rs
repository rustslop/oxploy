//! Single-use worker enrollment token (MSH-007, P21.S04): hash only.

use sea_orm::entity::prelude::*;

/// Row of cluster_enrollment_token.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "cluster_enrollment_token")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// SHA-256 of the presented token, hex. The plaintext is never stored.
    pub token_hash: String,
    /// The server this row belongs to, where it names one.
    pub server_id: Option<String>,
    /// When the credential stops working, seconds since the epoch.
    pub expires_at: i64,
    /// When it was spent, seconds since the epoch.
    pub used_at: Option<i64>,
    /// When the row was created, seconds since the epoch.
    pub created_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
