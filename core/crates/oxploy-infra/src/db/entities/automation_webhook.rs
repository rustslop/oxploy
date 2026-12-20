//! A signed webhook that starts a procedure, action, repo or deploy (AUT-010, P20.S06).
#![allow(missing_docs)]
use sea_orm::entity::prelude::*;
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "automation_webhook")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub organization_id: Option<String>,
    pub name: String,
    /// `procedure`, `action`, `repo`, `application` or `compose`.
    pub target_type: String,
    pub target_id: String,
    /// The signing secret, `enc:`-encrypted where a data key is set, as the manual webhook secrets are.
    pub secret_encrypted: String,
    /// Only deliveries naming this branch run the target.
    pub branch_filter: Option<String>,
    pub enabled: bool,
    pub created_at: TimeDateTimeWithTimeZone,
    pub updated_at: TimeDateTimeWithTimeZone,
}
pub type Relation = super::no_relation::NoRelation;
impl ActiveModelBehavior for ActiveModel {}
