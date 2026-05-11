//! Maps to: dokploy/packages/server/src/db/schema/Invitation.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Organization invitation model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "invitation")]
pub struct Model {
    /// Unique invitation ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Organization this invitation is for.
    pub organization_id: String,
    /// Invitee email address.
    pub email: String,
    /// Role assigned to the invitee.
    pub role: Option<String>,
    /// Invitation status.
    pub status: String,
    /// Expiration timestamp.
    pub expires_at: DateTime,
    /// User ID of the inviter.
    pub inviter_id: String,
    /// Team ID (if invitation is for a team).
    pub team_id: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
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
        from = "Column::InviterId",
        to = "super::user::Column::Id"
    )]
    Inviter,
}

impl Related<super::organization::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Organization.def()
    }
}

impl Related<super::user::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Inviter.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
