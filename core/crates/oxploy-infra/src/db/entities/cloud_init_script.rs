//! A script a server made at a cloud provider runs as it starts (CLD-006,
//! P11.S07).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "cloud_init_script")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "cloudInitScriptId")]
    pub cloud_init_script_id: String,
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: String,
    pub name: String,
    /// The script, stored `enc:`-encrypted.
    pub script: String,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: String,
}

pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
