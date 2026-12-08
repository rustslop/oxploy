//! A service user: an account that owns API keys and cannot sign in (IAM-034).

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Service user model. A row exists for a `user` row that is a service user.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "service_user")]
pub struct Model {
    /// The `user` row this is.
    #[sea_orm(primary_key, auto_increment = false)]
    pub user_id: String,
    /// The organization the service user acts in.
    pub organization_id: String,
    /// A description of what the service user is for.
    pub description: Option<String>,
    /// Who created it.
    pub created_by: String,
    /// Creation timestamp.
    pub created_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl Related<super::user::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::User.def()
    }
}

impl Related<super::organization::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Organization.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
