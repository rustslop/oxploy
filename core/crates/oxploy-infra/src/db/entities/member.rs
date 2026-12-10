//! Maps to: dokploy/packages/server/src/db/schema/Member.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Organization member model with granular permissions.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "member")]
pub struct Model {
    /// Unique member ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Organization this member belongs to.
    pub organization_id: String,
    /// User ID of the member.
    pub user_id: String,
    /// Member role.
    pub role: String,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Team ID (if member belongs to a team).
    pub team_id: Option<String>,
    /// Whether this is the default membership.
    pub is_default: bool,
    /// Permission: can create projects.
    pub can_create_projects: bool,
    /// Permission: can access SSH keys.
    pub can_access_to_ssh_keys: bool,
    /// Permission: can create services.
    pub can_create_services: bool,
    /// Permission: can delete projects.
    pub can_delete_projects: bool,
    /// Permission: can delete services.
    pub can_delete_services: bool,
    /// Permission: can access Docker.
    pub can_access_to_docker: bool,
    /// Permission: can access API.
    pub can_access_to_api: bool,
    /// Permission: can access git providers.
    pub can_access_to_git_providers: bool,
    /// Permission: can access Traefik files.
    pub can_access_to_traefik_files: bool,
    /// Permission: can delete environments.
    pub can_delete_environments: bool,
    /// Permission: can create environments.
    pub can_create_environments: bool,
    /// Accessed projects (JSON array).
    pub accessed_projects: Option<Json>,
    /// Accessed environments (JSON array).
    pub accessed_environments: Option<Json>,
    /// Accessed services (JSON array).
    pub accessed_services: Option<Json>,
    /// Accessed git providers (JSON array).
    pub accessed_git_providers: Option<Json>,
    /// Accessed servers (JSON array).
    pub accessed_servers: Option<Json>,
    /// Per-environment access tiers (JSON object: `{ "<env_id>": "read" | "deploy" | "write" | "admin" }`).
    pub environment_access_tiers: Option<Json>,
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

impl Related<super::organization::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Organization.def()
    }
}

impl Related<super::user::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::User.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
