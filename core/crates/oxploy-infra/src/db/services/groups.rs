//! Groups that hold permissions and capabilities, and service users (IAM-032, IAM-034).

use oxploy_domain::groups::{
    CapabilitySet, EVERYONE_GROUP_NAME, bound_group_permissions, default_everyone_capabilities,
    parse_permission_json,
};
use oxploy_domain::permissions::PermissionSet;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, Set,
};
use tracing::instrument;

use crate::db::entities::{service_user, user_group, user_group_member};

/// The `everyone` group of an organization, with the default capabilities.
///
/// # Errors
///
/// Returns a [`DbErr`] when the insert fails.
#[instrument(skip(db), fields(org_id = %organization_id))]
pub async fn create_everyone_group(
    db: &impl ConnectionTrait,
    organization_id: &str,
) -> Result<user_group::Model, DbErr> {
    let now = chrono::Utc::now().naive_utc();
    user_group::ActiveModel {
        id: Set(super::core::generate_id()),
        organization_id: Set(organization_id.to_owned()),
        name: Set(EVERYONE_GROUP_NAME.to_owned()),
        description: Set(None),
        is_everyone: Set(true),
        permissions: Set(serde_json::json!([])),
        capabilities: Set(default_everyone_capabilities().to_json()),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
}

/// The permissions and capabilities a user holds through the groups of an
/// organization: every group they are in, and the `everyone` group.
///
/// Read on each request, so that taking a user out of a group holds from
/// the next request on. A group whose stored grants do not parse gives
/// nothing, and is logged.
#[instrument(skip(db), fields(org_id = %organization_id, user_id = %user_id))]
pub async fn resolve_group_grants(
    db: &DatabaseConnection,
    organization_id: &str,
    user_id: &str,
) -> Result<(PermissionSet, CapabilitySet), DbErr> {
    let joined: Vec<String> = user_group_member::Entity::find()
        .filter(user_group_member::Column::UserId.eq(user_id))
        .all(db)
        .await?
        .into_iter()
        .map(|row| row.group_id)
        .collect();

    let groups = user_group::Entity::find()
        .filter(user_group::Column::OrganizationId.eq(organization_id))
        .filter(
            sea_orm::Condition::any()
                .add(user_group::Column::IsEveryone.eq(true))
                .add(user_group::Column::Id.is_in(joined)),
        )
        .all(db)
        .await?;

    let mut permissions = PermissionSet::new();
    let mut capabilities = CapabilitySet::new();
    for group in &groups {
        match parse_permission_json(&group.permissions) {
            Ok(granted) => permissions.merge(&granted),
            Err(e) => {
                tracing::warn!(group_id = %group.id, error = %e, "group has permissions that do not parse; they give nothing");
            }
        }
        match CapabilitySet::parse_json(&group.capabilities) {
            Ok(granted) => capabilities.merge(&granted),
            Err(e) => {
                tracing::warn!(group_id = %group.id, error = %e, "group has capabilities that do not parse; they give nothing");
            }
        }
    }
    Ok((bound_group_permissions(&permissions), capabilities))
}

/// Whether the user is a service user.
///
/// # Errors
///
/// Returns a [`DbErr`] when the query fails.
#[instrument(skip(db), fields(user_id = %user_id))]
pub async fn is_service_user(db: &DatabaseConnection, user_id: &str) -> Result<bool, DbErr> {
    Ok(service_user::Entity::find_by_id(user_id).one(db).await?.is_some())
}
