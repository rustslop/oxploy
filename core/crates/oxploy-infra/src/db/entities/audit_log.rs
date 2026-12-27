//! Maps to: dokploy/packages/server/src/db/schema/audit-log.ts (Apache-2.0)

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Audit trail record.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "audit_log")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    #[sea_orm(column_name = "organizationId")]
    pub organization_id: Option<String>,
    #[sea_orm(column_name = "userId")]
    pub user_id: Option<String>,
    pub user_email: String,
    pub user_role: String,
    pub action: String,
    pub resource_type: String,
    pub resource_id: Option<String>,
    pub resource_name: Option<String>,
    pub metadata: Option<String>,
    pub created_at: DateTime,
    pub outcome: Option<String>,
    pub status_code: Option<i32>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub auth_method: Option<String>,
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    pub impersonator_id: Option<String>,
    pub changes: Option<Json>,
    pub sign_in: bool,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::UserId",
        to = "super::user::Column::Id"
    )]
    User,
}

impl ActiveModelBehavior for ActiveModel {}
