//! A repo resource: clone/pull on a server and run a script (AUT-009, P20.S06).
#![allow(missing_docs)]
use sea_orm::entity::prelude::*;
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "automation_repo")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub organization_id: Option<String>,
    pub name: String,
    /// Server the clone lives on; `None` or `local` is this host.
    pub server_id: Option<String>,
    pub git_url: String,
    pub branch: Option<String>,
    /// Directory on the server; `None` uses the default under the data dir.
    pub repo_path: Option<String>,
    /// Shell script run in the checkout after clone/pull.
    pub script: String,
    pub enabled: bool,
    pub last_run_at: Option<TimeDateTimeWithTimeZone>,
    pub created_at: TimeDateTimeWithTimeZone,
    pub updated_at: TimeDateTimeWithTimeZone,
}
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
