//! Maps to: no upstream table (P06.S07, CMP-021)
//!
//! One row is the compose policy of a project; see the migration that creates
//! the table. A project with no row refuses nothing.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// What a project refuses in every compose file deployed into it.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "compose_policy")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub project_id: String,
    pub refuse_privileged: bool,
    pub refuse_host_network: bool,
    pub refuse_host_mounts: bool,
    pub updated_at: DateTimeWithTimeZone,
}

impl From<Model> for oxploy_domain::compose::policy::ComposePolicy {
    fn from(model: Model) -> Self {
        Self {
            refuse_privileged: model.refuse_privileged,
            refuse_host_network: model.refuse_host_network,
            refuse_host_mounts: model.refuse_host_mounts,
        }
    }
}

// The table has no foreign key, so no relation; `DeriveRelation` still needs the enum.
#[allow(clippy::empty_enums)]
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
