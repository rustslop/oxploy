//! Service users: accounts that own API keys and cannot sign in (IAM-034).
//!
//! A service user is a member of one organization, with the role `member`
//! and no membership flags. Its keys hold what its groups grant and nothing
//! else. It has no password, and the panel refuses it a session, so no
//! sign-in method, impersonation included, reaches it. Only an admin of the
//! organization may create, change or delete one.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use oxploy_infra::db::entities::{
    api_key, member, service_user, user, user_group, user_group_member,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::api_key::{ApiKeyResponse, CreateApiKeyRequest, CreateApiKeyResponse};
use super::field_validation_error;
use super::groups::require_org_admin;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The domain of the address of a service user. It is a reserved top-level
/// domain (RFC 2606), so no mail reaches it and no provider verifies it.
pub const SERVICE_USER_EMAIL_DOMAIN: &str = "service.invalid";

const MAX_NAME_CHARS: usize = 48;
const MAX_DESCRIPTION_CHARS: usize = 255;

/// A service user.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServiceUserResponse {
    /// The user id, which its keys are owned by.
    pub id: String,
    /// The name it was created with.
    pub name: String,
    /// The address the panel keeps for it, which no one can write to.
    pub email: String,
    /// What the service user is for.
    pub description: Option<String>,
    /// The organization it acts in.
    pub organization_id: String,
    /// The groups it is in, which say what its keys may do.
    pub group_ids: Vec<String>,
    /// Who created it.
    pub created_by: String,
    /// ISO 8601 creation timestamp.
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
/// Body of `POST /organizations/{id}/service-users`.
#[derive(utoipa::ToSchema)]
pub struct CreateServiceUserRequest {
    /// The name: letters, digits, dots, underscores and hyphens.
    pub name: String,
    /// What the service user is for.
    pub description: Option<String>,
    /// Groups of the organization to put it in.
    pub group_ids: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
/// Body of `PATCH /organizations/{id}/service-users/{user_id}`.
#[derive(utoipa::ToSchema)]
pub struct UpdateServiceUserRequest {
    /// A new description.
    pub description: Option<String>,
    /// Replaces the groups the service user is in.
    pub group_ids: Option<Vec<String>>,
}

fn internal(what: &str, e: sea_orm::DbErr) -> ApiError {
    ApiError::Internal(format!("failed to {what}: {e}"))
}

fn validate_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim().to_ascii_lowercase();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
    {
        return Err(field_validation_error(
            "name",
            format!(
                "a service user name has 1 to {MAX_NAME_CHARS} letters, digits, dots, underscores or hyphens"
            ),
        ));
    }
    Ok(name)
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

/// Every id is a group of the organization, or `422`.
async fn require_org_groups(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    group_ids: &[String],
) -> Result<Vec<String>, ApiError> {
    let found = user_group::Entity::find()
        .filter(user_group::Column::OrganizationId.eq(org_id))
        .filter(user_group::Column::Id.is_in(group_ids.iter().map(String::as_str)))
        .all(db)
        .await?;
    let unknown: Vec<&String> =
        group_ids.iter().filter(|id| !found.iter().any(|group| &group.id == *id)).collect();
    if let Some(first) = unknown.first() {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "group_ids".to_owned(),
                vec![format!("group {first} is not a group of the organization")],
            ))
            .collect(),
        });
    }
    Ok(group_ids.to_vec())
}

/// The service user `id` of `org_id`, or `404`.
async fn find_service_user(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    id: &str,
) -> Result<service_user::Model, ApiError> {
    service_user::Entity::find()
        .filter(service_user::Column::UserId.eq(id))
        .filter(service_user::Column::OrganizationId.eq(org_id))
        .one(db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("service user {id} not found")))
}

async fn response_of(
    db: &sea_orm::DatabaseConnection,
    row: service_user::Model,
) -> Result<ServiceUserResponse, ApiError> {
    let account = user::Entity::find_by_id(&row.user_id)
        .one(db)
        .await?
        .ok_or_else(|| ApiError::Internal("service user has no user row".to_owned()))?;
    let group_ids: Vec<String> = user_group_member::Entity::find()
        .filter(user_group_member::Column::UserId.eq(&row.user_id))
        .all(db)
        .await?
        .into_iter()
        .map(|membership| membership.group_id)
        .collect();
    Ok(ServiceUserResponse {
        id: row.user_id,
        name: account.first_name,
        email: account.email,
        description: row.description,
        organization_id: row.organization_id,
        group_ids,
        created_by: row.created_by,
        created_at: row.created_at.to_string(),
    })
}

/// Replace the groups a user is listed in, inside `txn`.
async fn set_groups(
    txn: &sea_orm::DatabaseTransaction,
    user_id: &str,
    group_ids: &[String],
) -> Result<(), ApiError> {
    user_group_member::Entity::delete_many()
        .filter(user_group_member::Column::UserId.eq(user_id))
        .exec(txn)
        .await
        .map_err(|e| internal("replace the groups of the service user", e))?;
    let now = chrono::Utc::now().naive_utc();
    for group_id in group_ids {
        user_group_member::ActiveModel {
            group_id: Set(group_id.clone()),
            user_id: Set(user_id.to_owned()),
            created_at: Set(now),
        }
        .insert(txn)
        .await
        .map_err(|e| internal("add the service user to a group", e))?;
    }
    Ok(())
}

/// `GET /organizations/{org_id}/service-users`: the service users of the organization.
#[instrument(skip_all, fields(org_id = %org_id))]
#[utoipa::path(
    get,
    path = "/organizations/{id}/service-users",
    operation_id = "service_user_list_service_users",
    tag = "service_user",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<ServiceUserResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_service_users(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(org_id): Path<String>,
) -> Result<Json<Vec<ServiceUserResponse>>, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let rows = service_user::Entity::find()
        .filter(service_user::Column::OrganizationId.eq(&org_id))
        .all(&state.db)
        .await?;
    let mut responses = Vec::with_capacity(rows.len());
    for row in rows {
        responses.push(response_of(&state.db, row).await?);
    }
    Ok(Json(responses))
}

/// `POST /organizations/{org_id}/service-users`: create a service user.
/// It has no password, and nothing can give it one.
#[instrument(skip_all, fields(org_id = %org_id))]
#[utoipa::path(
    post,
    path = "/organizations/{id}/service-users",
    operation_id = "service_user_create_service_user",
    tag = "service_user",
    params(("id" = String, Path)),
    request_body = CreateServiceUserRequest,
    responses((status = CREATED, body = ServiceUserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_service_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(org_id): Path<String>,
    Json(body): Json<CreateServiceUserRequest>,
) -> Result<(StatusCode, Json<ServiceUserResponse>), ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let name = validate_name(&body.name)?;
    let description = validate_description(body.description.as_deref())?;
    let group_ids =
        require_org_groups(&state.db, &org_id, body.group_ids.as_deref().unwrap_or(&[])).await?;
    let email = format!("{name}@{SERVICE_USER_EMAIL_DOMAIN}");

    if oxploy_infra::db::services::auth::find_user_by_email(&state.db, &email).await?.is_some() {
        return Err(ApiError::Conflict(format!("a user named {name} already exists")));
    }

    let txn = state.db.begin().await?;
    let created = oxploy_infra::db::services::auth::create_user(&txn, email, false)
        .await
        .map_err(|e| internal("store the service user", e))?;
    let mut account: user::ActiveModel = created.into();
    account.first_name = Set(name);
    account.email_verified = Set(true);
    let created = account.update(&txn).await.map_err(|e| internal("store the service user", e))?;

    let now = chrono::Utc::now().naive_utc();
    service_user::ActiveModel {
        user_id: Set(created.id.clone()),
        organization_id: Set(org_id.clone()),
        description: Set(description),
        created_by: Set(auth.user_id()),
        created_at: Set(now),
    }
    .insert(&txn)
    .await
    .map_err(|e| internal("store the service user", e))?;

    member::ActiveModel {
        id: Set(oxploy_infra::db::services::core::generate_id()),
        organization_id: Set(org_id.clone()),
        user_id: Set(created.id.clone()),
        role: Set("member".to_owned()),
        created_at: Set(now),
        team_id: Set(None),
        is_default: Set(true),
        can_create_projects: Set(false),
        can_access_to_ssh_keys: Set(false),
        can_create_services: Set(false),
        can_delete_projects: Set(false),
        can_delete_services: Set(false),
        can_access_to_docker: Set(false),
        can_access_to_api: Set(false),
        can_access_to_git_providers: Set(false),
        can_access_to_traefik_files: Set(false),
        can_delete_environments: Set(false),
        can_create_environments: Set(false),
        accessed_projects: Set(None),
        accessed_environments: Set(None),
        accessed_services: Set(None),
        accessed_git_providers: Set(None),
        accessed_servers: Set(None),
        environment_access_tiers: Set(None),
    }
    .insert(&txn)
    .await
    .map_err(|e| internal("make the service user a member", e))?;

    set_groups(&txn, &created.id, &group_ids).await?;
    txn.commit().await?;

    let row = find_service_user(&state.db, &org_id, &created.id).await?;
    Ok((StatusCode::CREATED, Json(response_of(&state.db, row).await?)))
}

/// `GET /organizations/{org_id}/service-users/{id}`: one service user.
#[instrument(skip_all, fields(org_id = %org_id, service_user_id = %id))]
#[utoipa::path(
    get,
    path = "/organizations/{id}/service-users/{user_id}",
    operation_id = "service_user_get_service_user",
    tag = "service_user",
    params(("id" = String, Path), ("user_id" = String, Path)),
    responses((status = OK, body = ServiceUserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_service_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, id)): Path<(String, String)>,
) -> Result<Json<ServiceUserResponse>, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let row = find_service_user(&state.db, &org_id, &id).await?;
    Ok(Json(response_of(&state.db, row).await?))
}

/// `PATCH /organizations/{org_id}/service-users/{id}`: change its
/// description or the groups it is in.
#[instrument(skip_all, fields(org_id = %org_id, service_user_id = %id))]
#[utoipa::path(
    patch,
    path = "/organizations/{id}/service-users/{user_id}",
    operation_id = "service_user_update_service_user",
    tag = "service_user",
    params(("id" = String, Path), ("user_id" = String, Path)),
    request_body = UpdateServiceUserRequest,
    responses((status = OK, body = ServiceUserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_service_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, id)): Path<(String, String)>,
    Json(body): Json<UpdateServiceUserRequest>,
) -> Result<Json<ServiceUserResponse>, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    let existing = find_service_user(&state.db, &org_id, &id).await?;
    let description = match body.description.as_deref() {
        Some(text) => validate_description(Some(text))?,
        None => existing.description.clone(),
    };
    let group_ids = match body.group_ids.as_deref() {
        Some(ids) => Some(require_org_groups(&state.db, &org_id, ids).await?),
        None => None,
    };

    let txn = state.db.begin().await?;
    let mut active: service_user::ActiveModel = existing.into();
    active.description = Set(description);
    active.update(&txn).await.map_err(|e| internal("store the service user", e))?;
    if let Some(group_ids) = group_ids {
        set_groups(&txn, &id, &group_ids).await?;
    }
    txn.commit().await?;

    let row = find_service_user(&state.db, &org_id, &id).await?;
    Ok(Json(response_of(&state.db, row).await?))
}

/// `DELETE /organizations/{org_id}/service-users/{id}`: delete it with its
/// keys, its groups and its membership, in one transaction.
#[instrument(skip_all, fields(org_id = %org_id, service_user_id = %id))]
#[utoipa::path(
    delete,
    path = "/organizations/{id}/service-users/{user_id}",
    operation_id = "service_user_delete_service_user",
    tag = "service_user",
    params(("id" = String, Path), ("user_id" = String, Path)),
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_service_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    find_service_user(&state.db, &org_id, &id).await?;

    let txn = state.db.begin().await?;
    api_key::Entity::delete_many()
        .filter(api_key::Column::ReferenceId.eq(&id))
        .exec(&txn)
        .await
        .map_err(|e| internal("delete the keys of the service user", e))?;
    user_group_member::Entity::delete_many()
        .filter(user_group_member::Column::UserId.eq(&id))
        .exec(&txn)
        .await
        .map_err(|e| internal("take the service user out of its groups", e))?;
    member::Entity::delete_many()
        .filter(member::Column::UserId.eq(&id))
        .exec(&txn)
        .await
        .map_err(|e| internal("delete the membership of the service user", e))?;
    service_user::Entity::delete_by_id(&id)
        .exec(&txn)
        .await
        .map_err(|e| internal("delete the service user", e))?;
    user::Entity::delete_by_id(&id)
        .exec(&txn)
        .await
        .map_err(|e| internal("delete the service user", e))?;
    txn.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /organizations/{org_id}/service-users/{id}/api-keys`: its keys.
#[instrument(skip_all, fields(org_id = %org_id, service_user_id = %id))]
#[utoipa::path(
    get,
    path = "/organizations/{id}/service-users/{user_id}/api-keys",
    operation_id = "service_user_list_service_user_keys",
    tag = "service_user",
    params(("id" = String, Path), ("user_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_service_user_keys(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, id)): Path<(String, String)>,
) -> Result<Json<Vec<ApiKeyResponse>>, ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    find_service_user(&state.db, &org_id, &id).await?;
    let keys =
        api_key::Entity::find().filter(api_key::Column::ReferenceId.eq(&id)).all(&state.db).await?;
    Ok(Json(keys.into_iter().map(ApiKeyResponse::from).collect()))
}

/// `POST /organizations/{org_id}/service-users/{id}/api-keys`: issue a key
/// to a service user. The key is shown this once.
#[instrument(skip_all, fields(org_id = %org_id, service_user_id = %id))]
#[utoipa::path(
    post,
    path = "/organizations/{id}/service-users/{user_id}/api-keys",
    operation_id = "service_user_create_service_user_key",
    tag = "service_user",
    params(("id" = String, Path), ("user_id" = String, Path)),
    request_body = Object,
    responses((status = CREATED, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_service_user_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((org_id, id)): Path<(String, String)>,
    Json(body): Json<CreateApiKeyRequest>,
) -> Result<(StatusCode, Json<CreateApiKeyResponse>), ApiError> {
    require_org_admin(&auth, &state.db, &org_id).await?;
    find_service_user(&state.db, &org_id, &id).await?;
    super::api_key::check_limits(
        &auth,
        &state.db,
        body.project_ids.as_deref(),
        body.service_ids.as_deref(),
    )
    .await?;
    let response = super::api_key::issue_api_key(&state.db, &id, &body).await?;
    Ok((StatusCode::CREATED, Json(response)))
}
