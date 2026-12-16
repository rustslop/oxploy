//! Edge hits (P25.S01/S02/S04).
//!
//! One row per recorded match — a log-only rule, a signature in log-only
//! mode, a challenge issued, a gate denial, or a cache purge. Written
//! best-effort by the forward-auth hook; the hook's answer never waits
//! on this table.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// A recorded edge match.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "edge_hit")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub edge_hit_id: String,
    pub project_id: Option<String>,
    pub application_id: Option<String>,
    /// `rule_log`, `signature`, `challenge`, `gate_deny` or `cache_purge`.
    pub kind: String,
    /// The rule or signature name, or the decision for a purge.
    pub name: String,
    pub host: Option<String>,
    pub path: Option<String>,
    pub client_ip: Option<String>,
    /// What happened: `allowed`, `blocked`, … (the decision name).
    pub decision: String,
    pub created_at: String,
}

// The table has no foreign key, so no relation; `DeriveRelation` still needs the enum.
#[allow(clippy::empty_enums)]
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
