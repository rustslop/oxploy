//! Edge hits (P25.S01/S02/S04).
//!
//! One row per recorded match — a log-only rule, a signature in log-only
//! mode, a challenge issued, a gate denial, or a cache purge. Written
//! best-effort by the forward-auth hook; the hook's answer never waits
//! on this table.

use sea_orm::entity::prelude::*;

/// A recorded edge match.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "edge_hit")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// The edge hit id.
    pub edge_hit_id: String,
    /// The project id.
    pub project_id: Option<String>,
    /// The application id.
    pub application_id: Option<String>,
    /// `rule_log`, `signature`, `challenge`, `gate_deny` or `cache_purge`.
    pub kind: String,
    /// The rule or signature name, or the decision for a purge.
    pub name: String,
    /// The host.
    pub host: Option<String>,
    /// The path.
    pub path: Option<String>,
    /// The client ip.
    pub client_ip: Option<String>,
    /// What happened: `allowed`, `blocked`, … (the decision name).
    pub decision: String,
    /// The created at.
    pub created_at: String,
}

/// Relations of the entity: none (see `no_relation`).
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
