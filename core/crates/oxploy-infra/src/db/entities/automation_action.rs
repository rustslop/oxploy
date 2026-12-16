//! A scripted action: a user script run with a short-lived scoped token in an isolated container (AUT-003, P20.S02).
#![allow(missing_docs)]
use sea_orm::entity::prelude::*;
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "automation_action")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub organization_id: Option<String>,
    /// The user whose permissions the run's token carries.
    pub owner_user_id: String,
    pub name: String,
    pub description: Option<String>,
    /// Script runtime: `python` or `sh` (decision D-24).
    pub runtime: String,
    pub script: String,
    /// Container image; `None` uses the runtime default.
    pub image: Option<String>,
    /// Hard wall-clock limit of a run, seconds.
    pub timeout_secs: i32,
    /// Docker memory limit (e.g. `256m`); `None` uses the job default.
    pub memory_limit: Option<String>,
    /// Docker CPU limit as a decimal string (e.g. `0.5`); `None` uses the job default.
    pub cpu_limit: Option<String>,
    /// Container network: `bridge` (default) or `host` (shares the server's
    /// network namespace, so a loopback panel is reachable).
    pub network: String,
    pub enabled: bool,
    pub created_at: TimeDateTimeWithTimeZone,
    pub updated_at: TimeDateTimeWithTimeZone,
}
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
