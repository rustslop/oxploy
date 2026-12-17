//! A resource sync: TOML from Git or the UI reconciled with the panel (AUT-005..007, P20.S05).
#![allow(missing_docs)]
use sea_orm::entity::prelude::*;
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "resource_sync")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub organization_id: Option<String>,
    pub name: String,
    /// `git` or `ui`.
    pub source_type: String,
    /// Git URL for a `git` source.
    pub git_url: Option<String>,
    pub branch: Option<String>,
    /// File or directory of TOML files in the repository (relative).
    pub repo_path: Option<String>,
    /// Server the clone used for a `git` source lives on. Local only for now.
    pub server_id: Option<String>,
    /// The TOML text for a `ui` source.
    pub toml_text: Option<String>,
    /// Apply a preview without a separate approval.
    pub auto_apply: bool,
    /// Delete resources missing from the file. Off by default.
    pub delete_enabled: bool,
    /// The last computed preview, as JSON (`SyncDiff`).
    pub pending_diff: Option<Json>,
    pub last_applied_at: Option<TimeDateTimeWithTimeZone>,
    pub created_at: TimeDateTimeWithTimeZone,
    pub updated_at: TimeDateTimeWithTimeZone,
}
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
