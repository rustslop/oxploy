//! Maps to: dokploy/packages/server/src/db/schema/Rollback.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Deployment rollback snapshot.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "rollback")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "rollbackId")]
    pub rollback_id: String,
    #[sea_orm(column_name = "deploymentId")]
    pub deployment_id: String,
    pub version: Option<i32>,
    pub image: Option<String>,
    pub created_at: String,
    pub full_context: Option<Json>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::deployment::Entity",
        from = "Column::DeploymentId",
        to = "super::deployment::Column::DeploymentId"
    )]
    Deployment,
}

impl Related<super::deployment::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Deployment.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
