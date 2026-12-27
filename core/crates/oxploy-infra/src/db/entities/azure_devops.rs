#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Azure DevOps configuration model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "azure_devops")]
pub struct Model {
    /// Unique Azure DevOps configuration ID.
    #[sea_orm(primary_key, auto_increment = false, column_name = "azureDevopsId")]
    pub azure_devops_id: String,
    /// The organization or collection URL, without a trailing slash.
    pub organization_url: String,
    /// Personal access token, sealed with the data key.
    pub token: Option<String>,
    /// The password a service hook sends, sealed with the data key.
    pub webhook_secret: Option<String>,
    /// Associated git provider ID.
    pub git_provider_id: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::git_provider::Entity",
        from = "Column::GitProviderId",
        to = "super::git_provider::Column::GitProviderId"
    )]
    GitProvider,
}

impl Related<super::git_provider::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::GitProvider.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
