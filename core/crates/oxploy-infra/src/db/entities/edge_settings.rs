//! Per-project edge settings (P25.S01–S04).
//!
//! What the forward-auth hook does when the rule service cannot decide,
//! whether attack mode runs, how signatures are treated, which GeoIP
//! file country lookups read, and the asset-cache switch with its purge
//! version.

use sea_orm::entity::prelude::*;

/// Edge settings of a project (one row per project).
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "edge_settings")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// The edge settings id.
    pub edge_settings_id: String,
    /// The project id.
    pub project_id: String,
    /// When the rule service cannot decide: allow (`true`, the default)
    /// or block (`false`). P25.S01 acceptance.
    pub fail_open: bool,
    /// Attack mode (proof-of-work challenge) on or off. Off by default.
    pub attack_mode_enabled: bool,
    /// Proof-of-work difficulty (leading zero bits), 1–24.
    pub attack_difficulty: i32,
    /// `off`, `log_only` or `block` for the signature table (EDG-004).
    pub signature_mode: String,
    /// Path of the GeoIP CSV the user provides (`cidr,country,...`).
    pub geoip_path: Option<String>,
    /// Asset caching (EDG-009) on or off.
    pub cache_enabled: bool,
    /// Seconds a static asset may be cached by browsers/CDNs.
    pub cache_ttl_secs: i32,
    /// Bumped on every purge (manual or on deploy): the forward-auth
    /// answer carries it as `X-Oxploy-Cache-Version`, so a purge is
    /// visible to caches that key on it.
    pub cache_version: i64,
    /// Controllable test/ops fault injection (P25.S01, EDG-001).
    /// `"load_error"` makes the forward-auth hook behave as if the
    /// rule service failed, so the fail-open/fail-closed path can be
    /// proven end to end. `NULL`/empty means no injection.
    pub fault_inject: Option<String>,
    /// The created at.
    pub created_at: String,
    /// The updated at.
    pub updated_at: String,
}

/// Relations of the entity.
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::project::Entity",
        from = "Column::ProjectId",
        to = "super::project::Column::ProjectId"
    )]
    /// The project the row belongs to.
    Project,
}

impl ActiveModelBehavior for ActiveModel {}
