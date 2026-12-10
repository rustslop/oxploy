//! The link of an application or of a compose to a vault provider (P15.S05, SEC-009).

use sea_orm::entity::prelude::*;

/// A resource joined to a vault provider (SEC-009).
///
/// The link names the provider whose secrets the resource's page lists and
/// imports references from. It holds no secret and no setting: a variable
/// names the provider in its own reference, `${{vault.…}}`.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "secret_manager_link")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The table `resource_id` names a row of: `application` or `compose`.
    pub resource_type: String,
    /// The application or the compose.
    pub resource_id: String,
    /// The vault provider, by `vault_provider_id`.
    pub vault_provider_id: String,
    /// The organization of the resource, which is the provider's own.
    pub organization_id: String,
    /// When the link was made.
    pub created_at: DateTime,
    /// When the link was last changed.
    pub updated_at: DateTime,
}

/// This table relates to no other entity: `resource_type` names the table.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
