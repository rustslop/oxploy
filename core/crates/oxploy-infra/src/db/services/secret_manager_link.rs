//! Links of an application or of a compose to a vault provider (P15.S05, SEC-009).
//!
//! A resource has one link at most. It names the vault provider whose secrets
//! the resource's page lists, and from which it imports references. The link
//! stores no secret: what a deploy reads from the provider lives in the memory
//! of that deploy alone.

use crate::db::entities::secret_manager_link;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, TransactionTrait,
};

/// The link of a resource, when it has one.
///
/// # Errors
///
/// [`DbErr`] when the row cannot be read.
pub async fn find<C>(
    db: &C,
    resource_type: &str,
    resource_id: &str,
) -> Result<Option<secret_manager_link::Model>, DbErr>
where
    C: ConnectionTrait,
{
    secret_manager_link::Entity::find()
        .filter(secret_manager_link::Column::ResourceType.eq(resource_type))
        .filter(secret_manager_link::Column::ResourceId.eq(resource_id))
        .one(db)
        .await
}

/// Join a resource to a vault provider, replacing the link it had.
///
/// # Errors
///
/// [`DbErr`] when the link cannot be written.
pub async fn link(
    db: &DatabaseConnection,
    resource_type: &str,
    resource_id: &str,
    vault_provider_id: &str,
    organization_id: &str,
) -> Result<secret_manager_link::Model, DbErr> {
    let tx = db.begin().await?;
    secret_manager_link::Entity::delete_many()
        .filter(secret_manager_link::Column::ResourceType.eq(resource_type))
        .filter(secret_manager_link::Column::ResourceId.eq(resource_id))
        .exec(&tx)
        .await?;
    let now = chrono::Utc::now().naive_utc();
    let written = secret_manager_link::ActiveModel {
        id: sea_orm::Set(super::core::generate_id()),
        resource_type: sea_orm::Set(resource_type.to_owned()),
        resource_id: sea_orm::Set(resource_id.to_owned()),
        vault_provider_id: sea_orm::Set(vault_provider_id.to_owned()),
        organization_id: sea_orm::Set(organization_id.to_owned()),
        created_at: sea_orm::Set(now),
        updated_at: sea_orm::Set(now),
    };
    let model = written.insert(&tx).await?;
    tx.commit().await?;
    Ok(model)
}

/// Remove the link of a resource. Whether there was one.
///
/// # Errors
///
/// [`DbErr`] when the link cannot be removed.
pub async fn unlink<C>(db: &C, resource_type: &str, resource_id: &str) -> Result<bool, DbErr>
where
    C: ConnectionTrait,
{
    secret_manager_link::Entity::delete_many()
        .filter(secret_manager_link::Column::ResourceType.eq(resource_type))
        .filter(secret_manager_link::Column::ResourceId.eq(resource_id))
        .exec(db)
        .await
        .map(|result| result.rows_affected > 0)
}

/// Remove every link to a vault provider: the provider is being deleted, and a
/// link to what is not there reads as none.
///
/// # Errors
///
/// [`DbErr`] when the links cannot be removed.
pub async fn unlink_provider<C>(db: &C, vault_provider_id: &str) -> Result<u64, DbErr>
where
    C: ConnectionTrait,
{
    secret_manager_link::Entity::delete_many()
        .filter(secret_manager_link::Column::VaultProviderId.eq(vault_provider_id))
        .exec(db)
        .await
        .map(|result| result.rows_affected)
}
