//! Groups of an organization: permissions and capabilities held for their
//! members (IAM-032), and the matrix of capabilities (IAM-033).
//!
//! Every organization has one built-in `everyone` group, which every member
//! is in without being listed. Its grants are read on each request, so that
//! taking a user out of a group holds from the next request on. Only an
//! admin of the organization may change groups.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use oxploy_domain::groups::{
    Capability, CapabilityGrant, CapabilityResource, EVERYONE_GROUP_NAME, capability_matrix,
    parse_permission_json,
};
use oxploy_domain::permissions::Permission;
use oxploy_infra::db::entities::{member, service_user, user, user_group, user_group_member};
use sea_orm::PaginatorTrait;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use tracing::instrument;

use super::field_validation_error;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

const MAX_NAME_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 255;
const MAX_GROUP_MEMBERS: usize = 500;

/// A group, with what it grants and who is in it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GroupResponse {
    /// Unique group identifier.
    pub id: String,
    /// Name, unique in the organization.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
    /// Whether every member of the organization is in the group.
    pub is_everyone: bool,
    /// Granted permissions, in `"resource:action"` format.
    pub permissions: Vec<String>,
    /// Granted capabilities, in `"resource.capability"` format.
    pub capabilities: Vec<String>,
    /// The users listed in the group. The `everyone` group lists none.
    pub members: Vec<GroupMember>,
    /// ISO 8601 creation timestamp.
    pub created_at: String,
    /// ISO 8601 last update timestamp.
    pub updated_at: String,
}

/// A user listed in a group.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GroupMember {
    /// The user.
    pub user_id: String,
    /// The user's email.
    pub email: String,
    /// Whether the user is a service user (IAM-034).
    pub is_service_user: bool,
}

/// The matrix: which capability means something on which kind of resource.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CapabilityMatrixResponse {
    /// For each kind of resource, the capabilities that are valid on it.
    pub resources: Vec<CapabilityMatrixRow>,
}

/// One row of the matrix.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CapabilityMatrixRow {
    /// The kind of resource.
    pub resource: CapabilityResource,
    /// The capabilities valid on it.
    pub capabilities: Vec<Capability>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
/// Body of `POST /organizations/{id}/groups`.
#[derive(utoipa::ToSchema)]
pub struct CreateGroupRequest {
    /// Name of the group.
    pub name: String,
    /// What the group is for.
    pub description: Option<String>,
    /// Permissions in `"resource:action"` format. Empty when omitted.
    pub permissions: Option<Vec<String>>,
    /// Capabilities in `"resource.capability"` format. Empty when omitted.
    pub capabilities: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
/// Body of `PATCH /organizations/{id}/groups/{group_id}`.
#[derive(utoipa::ToSchema)]
pub struct UpdateGroupRequest {
    /// A new name. The `everyone` group keeps its name.
    pub name: Option<String>,
    /// A new description.
    pub description: Option<String>,
    /// Replaces the permissions.
    pub permissions: Option<Vec<String>>,
    /// Replaces the capabilities.
    pub capabilities: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
/// Body of `POST /organizations/{id}/groups/{group_id}/members`.
#[derive(utoipa::ToSchema)]
pub struct AddGroupMembersRequest {
    /// Users of the organization to add.
    pub user_ids: Vec<String>,
}

fn parse_permissions(raw: &[String]) -> Result<Vec<String>, ApiError> {
    let mut parsed = Vec::with_capacity(raw.len());
    for entry in raw {
        let permission = Permission::from_str(entry.trim()).map_err(|e| ApiError::Validation {
            fields: std::iter::once(("permissions".to_owned(), vec![format!("{entry:?}: {e}")]))
                .collect(),
        })?;
        let text = permission.to_string();
        if !parsed.contains(&text) {
            parsed.push(text);
        }
    }
    Ok(parsed)
}

fn parse_capabilities(raw: &[String]) -> Result<Vec<String>, ApiError> {
    let mut parsed = Vec::with_capacity(raw.len());
    for entry in raw {
        let grant = CapabilityGrant::from_str(entry.trim()).map_err(|e| ApiError::Validation {
            fields: std::iter::once(("capabilities".to_owned(), vec![format!("{entry:?}: {e}")]))
                .collect(),
        })?;
        let text = grant.to_string();
        if !parsed.contains(&text) {
            parsed.push(text);
        }
    }
    Ok(parsed)
}

fn validate_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(field_validation_error(
            "name",
            format!("a group name has 1 to {MAX_NAME_CHARS} characters"),
        ));
    }
    if name.eq_ignore_ascii_case(EVERYONE_GROUP_NAME) {
        return Err(field_validation_error(
            "name",
            format!(
                "\"{EVERYONE_GROUP_NAME}\" is the group every member is in, and cannot be taken by another group"
            ),
        ));
    }
    Ok(name.to_owned())
}

fn validate_description(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(text) = raw else { return Ok(None) };
    let text = text.trim();
    if text.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(field_validation_error(
            "description",
            format!("a description has at most {MAX_DESCRIPTION_CHARS} characters"),
        ));
    }
    Ok((!text.is_empty()).then(|| text.to_owned()))
}

/// The group `group_id` of `org_id`, or `404`.
async fn find_group(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    group_id: &str,
) -> Result<user_group::Model, ApiError> {
    user_group::Entity::find()
        .filter(user_group::Column::Id.eq(group_id))
        .filter(user_group::Column::OrganizationId.eq(org_id))
        .one(db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("group {group_id} not found")))
}

/// The permissions a stored group grants, in `"resource:action"` form.
/// Grants that do not parse are left out, as they give nothing.
fn granted_permissions(json: &serde_json::Value) -> Vec<String> {
    parse_permission_json(json)
        .map_or_else(|_| Vec::new(), |set| set.iter().map(ToString::to_string).collect())
}

/// The capabilities a stored group grants, in `"resource.capability"` form.
/// Grants that do not parse are left out, as they give nothing.
fn granted_capabilities(json: &serde_json::Value) -> Vec<String> {
    oxploy_domain::groups::CapabilitySet::parse_json(json)
        .map_or_else(|_| Vec::new(), |set| set.to_strings())
}

/// The users listed in a group.
async fn listed_members(
    db: &sea_orm::DatabaseConnection,
    group_id: &str,
) -> Result<Vec<GroupMember>, ApiError> {
    let joined = user_group_member::Entity::find()
        .filter(user_group_member::Column::GroupId.eq(group_id))
        .all(db)
        .await?;
    let ids: Vec<String> = joined.iter().map(|row| row.user_id.clone()).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let users = user::Entity::find().filter(user::Column::Id.is_in(ids.clone())).all(db).await?;
    let service_users: Vec<String> = service_user::Entity::find()
        .filter(service_user::Column::UserId.is_in(ids))
        .all(db)
        .await?
        .into_iter()
        .map(|row| row.user_id)
        .collect();
    Ok(users
        .into_iter()
        .map(|u| GroupMember {
            is_service_user: service_users.contains(&u.id),
            user_id: u.id,
            email: u.email,
        })
        .collect())
}

/// Read a group's response: its grants, parsed, and who is listed in it.
async fn group_response(
    db: &sea_orm::DatabaseConnection,
    group: &user_group::Model,
) -> Result<GroupResponse, ApiError> {
    let permissions = granted_permissions(&group.permissions);
    let capabilities = granted_capabilities(&group.capabilities);

    let members =
        if group.is_everyone { Vec::new() } else { listed_members(db, &group.id).await? };

    Ok(GroupResponse {
        id: group.id.clone(),
        name: group.name.clone(),
        description: group.description.clone(),
        is_everyone: group.is_everyone,
        permissions,
        capabilities,
        members,
        created_at: group.created_at.to_string(),
        updated_at: group.updated_at.to_string(),
    })
}

/// The organization of the path, when the caller is one of its admins.
pub(crate) async fn require_org_admin(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
) -> Result<(), ApiError> {
    let org = oxploy_infra::db::services::core::find_organization_by_id(db, org_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {org_id} not found")))?;
    auth.require_org_match(&org.id, "organization")?;
    auth.require_admin()
}

/// Every user of `user_ids` is a member of the organization, or `422`.
async fn require_org_members(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    user_ids: &[String],
) -> Result<(), ApiError> {
    let found = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(org_id))
        .filter(member::Column::UserId.is_in(user_ids.iter().map(String::as_str)))
        .all(db)
        .await?;
    let unknown: Vec<String> = user_ids
        .iter()
        .filter(|id| !found.iter().any(|row| &row.user_id == *id))
        .cloned()
        .collect();
    if let Some(first) = unknown.first() {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "user_ids".to_owned(),
                vec![format!("user {first} is not a member of the organization")],
            ))
            .collect(),
        });
    }
    Ok(())
}

/// `GET /organizations/{org_id}/groups`: the groups of the organization.
#[instrument(skip_all, fields(org_id = %org_id))]
#[utoipa::path(
    get,
    path = "/organizations/{id}/groups",
    operation_id = "groups_list_groups",
    tag = "groups",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<GroupResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_groups(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(org_id): Path<String>,
) -> Result<Json<Vec<GroupResponse>>, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let groups = user_group::Entity::find()
        .filter(user_group::Column::OrganizationId.eq(&org_id))
        .all(&state.db)
        .await?;
    let mut responses = Vec::with_capacity(groups.len());
    for group in &groups {
        responses.push(group_response(&state.db, group).await?);
    }
    Ok(Json(responses))
}

/// `GET /organizations/{org_id}/groups/{group_id}`: one group.
#[instrument(skip_all, fields(org_id = %org_id, group_id = %group_id))]
#[utoipa::path(
    get,
    path = "/organizations/{id}/groups/{group_id}",
    operation_id = "groups_get_group",
    tag = "groups",
    params(("id" = String, Path), ("group_id" = String, Path)),
    responses((status = OK, body = GroupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_group(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, group_id)): Path<(String, String)>,
) -> Result<Json<GroupResponse>, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let group = find_group(&state.db, &org_id, &group_id).await?;
    Ok(Json(group_response(&state.db, &group).await?))
}

/// `POST /organizations/{org_id}/groups`: create a group.
#[instrument(skip_all, fields(org_id = %org_id))]
#[utoipa::path(
    post,
    path = "/organizations/{id}/groups",
    operation_id = "groups_create_group",
    tag = "groups",
    params(("id" = String, Path)),
    request_body = CreateGroupRequest,
    responses((status = CREATED, body = GroupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_group(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(org_id): Path<String>,
    Json(body): Json<CreateGroupRequest>,
) -> Result<(StatusCode, Json<GroupResponse>), ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let name = validate_name(&body.name)?;
    let description = validate_description(body.description.as_deref())?;
    let permissions = parse_permissions(body.permissions.as_deref().unwrap_or(&[]))?;
    let capabilities = parse_capabilities(body.capabilities.as_deref().unwrap_or(&[]))?;

    let exists = user_group::Entity::find()
        .filter(user_group::Column::OrganizationId.eq(&org_id))
        .filter(user_group::Column::Name.eq(&name))
        .count(&state.db)
        .await?
        > 0;
    if exists {
        return Err(ApiError::Conflict(format!("a group named {name} already exists")));
    }

    let now = chrono::Utc::now().naive_utc();
    let group = user_group::ActiveModel {
        id: Set(oxploy_infra::db::services::core::generate_id()),
        organization_id: Set(org_id),
        name: Set(name),
        description: Set(description),
        is_everyone: Set(false),
        permissions: Set(serde_json::to_value(&permissions).map_err(internal)?),
        capabilities: Set(serde_json::to_value(&capabilities).map_err(internal)?),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(group_response(&state.db, &group).await?)))
}

/// `PATCH /organizations/{org_id}/groups/{group_id}`: change what a group
/// grants, its name or its description.
#[instrument(skip_all, fields(org_id = %org_id, group_id = %group_id))]
#[utoipa::path(
    patch,
    path = "/organizations/{id}/groups/{group_id}",
    operation_id = "groups_update_group",
    tag = "groups",
    params(("id" = String, Path), ("group_id" = String, Path)),
    request_body = UpdateGroupRequest,
    responses((status = OK, body = GroupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_group(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, group_id)): Path<(String, String)>,
    Json(body): Json<UpdateGroupRequest>,
) -> Result<Json<GroupResponse>, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let existing = find_group(&state.db, &org_id, &group_id).await?;

    let name = match body.name.as_deref() {
        Some(raw) if raw.trim() != existing.name => {
            if existing.is_everyone {
                return Err(ApiError::Validation {
                    fields: std::iter::once((
                        "name".to_owned(),
                        vec![format!("the {EVERYONE_GROUP_NAME} group keeps its name")],
                    ))
                    .collect(),
                });
            }
            validate_name(raw)?
        }
        _ => existing.name.clone(),
    };
    let description = match body.description.as_deref() {
        Some(text) => validate_description(Some(text))?,
        None => existing.description.clone(),
    };
    let permissions = match body.permissions.as_deref() {
        Some(raw) => parse_permissions(raw)?,
        None => granted_permissions(&existing.permissions),
    };
    let capabilities = match body.capabilities.as_deref() {
        Some(raw) => parse_capabilities(raw)?,
        None => granted_capabilities(&existing.capabilities),
    };

    let mut active: user_group::ActiveModel = existing.into();
    active.name = Set(name);
    active.description = Set(description);
    active.permissions = Set(serde_json::to_value(&permissions).map_err(internal)?);
    active.capabilities = Set(serde_json::to_value(&capabilities).map_err(internal)?);
    active.updated_at = Set(chrono::Utc::now().naive_utc());
    let updated = active.update(&state.db).await?;
    Ok(Json(group_response(&state.db, &updated).await?))
}

/// `DELETE /organizations/{org_id}/groups/{group_id}`: delete a group.
/// The `everyone` group of an organization cannot be deleted.
#[instrument(skip_all, fields(org_id = %org_id, group_id = %group_id))]
#[utoipa::path(
    delete,
    path = "/organizations/{id}/groups/{group_id}",
    operation_id = "groups_delete_group",
    tag = "groups",
    params(("id" = String, Path), ("group_id" = String, Path)),
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_group(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, group_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let group = find_group(&state.db, &org_id, &group_id).await?;
    if group.is_everyone {
        return Err(ApiError::Conflict(format!(
            "the {EVERYONE_GROUP_NAME} group cannot be deleted: empty its grants instead"
        )));
    }
    user_group::Entity::delete_by_id(group.id).exec(&state.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /organizations/{org_id}/groups/{group_id}/members`: add users.
#[instrument(skip_all, fields(org_id = %org_id, group_id = %group_id))]
#[utoipa::path(
    post,
    path = "/organizations/{id}/groups/{group_id}/members",
    operation_id = "groups_add_group_members",
    tag = "groups",
    params(("id" = String, Path), ("group_id" = String, Path)),
    request_body = AddGroupMembersRequest,
    responses((status = OK, body = GroupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn add_group_members(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, group_id)): Path<(String, String)>,
    Json(body): Json<AddGroupMembersRequest>,
) -> Result<Json<GroupResponse>, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let group = find_group(&state.db, &org_id, &group_id).await?;
    if group.is_everyone {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "user_ids".to_owned(),
                vec![format!("every member is in the {EVERYONE_GROUP_NAME} group already")],
            ))
            .collect(),
        });
    }
    let current = user_group_member::Entity::find()
        .filter(user_group_member::Column::GroupId.eq(&group.id))
        .all(&state.db)
        .await?;
    let mut additions: Vec<String> = Vec::new();
    for id in body.user_ids {
        let id = id.trim().to_owned();
        if !id.is_empty()
            && !additions.contains(&id)
            && !current.iter().any(|row| row.user_id == id)
        {
            additions.push(id);
        }
    }
    if current.len() + additions.len() > MAX_GROUP_MEMBERS {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "user_ids".to_owned(),
                vec![format!("a group lists at most {MAX_GROUP_MEMBERS} users")],
            ))
            .collect(),
        });
    }
    require_org_members(&state.db, &org_id, &additions).await?;

    let now = chrono::Utc::now().naive_utc();
    for user_id in &additions {
        user_group_member::ActiveModel {
            group_id: Set(group.id.clone()),
            user_id: Set(user_id.clone()),
            created_at: Set(now),
        }
        .insert(&state.db)
        .await?;
    }
    Ok(Json(group_response(&state.db, &group).await?))
}

/// `DELETE /organizations/{org_id}/groups/{group_id}/members/{user_id}`:
/// take a user out of a group. It holds from the user's next request on.
#[instrument(skip_all, fields(org_id = %org_id, group_id = %group_id))]
#[utoipa::path(
    delete,
    path = "/organizations/{id}/groups/{group_id}/members/{user_id}",
    operation_id = "groups_remove_group_member",
    tag = "groups",
    params(("id" = String, Path), ("group_id" = String, Path), ("user_id" = String, Path)),
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_group_member(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, group_id, user_id)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let group = find_group(&state.db, &org_id, &group_id).await?;
    if group.is_everyone {
        return Err(ApiError::Conflict(format!(
            "every member is in the {EVERYONE_GROUP_NAME} group: take the grant out of the group instead"
        )));
    }
    user_group_member::Entity::delete_by_id((group.id.clone(), user_id.clone()))
        .exec(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /capabilities`: which capability is valid on which kind of resource.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/capabilities",
    operation_id = "groups_get_capability_matrix",
    tag = "groups",
    responses((status = OK, body = CapabilityMatrixResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_capability_matrix(
    _auth: AuthUser,
) -> Result<Json<CapabilityMatrixResponse>, ApiError> {
    let resources = capability_matrix()
        .into_iter()
        .map(|(resource, capabilities)| CapabilityMatrixRow { resource, capabilities })
        .collect();
    Ok(Json(CapabilityMatrixResponse { resources }))
}

fn internal(e: serde_json::Error) -> ApiError {
    ApiError::Internal(format!("failed to encode the grants of the group: {e}"))
}
