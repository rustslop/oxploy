//! The npm_upstream_config table (P22).

use sea_orm::entity::prelude::*;

/// One row of npm_upstream_config.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "npm_upstream_config")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The upstream url.
    pub upstream_url: String,
    /// The enabled.
    pub enabled: bool,
    /// The max cache bytes.
    pub max_cache_bytes: i64,
    /// The pinned versions.
    pub pinned_versions: String,
    /// The updated at.
    pub updated_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
