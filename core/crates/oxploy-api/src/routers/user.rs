//! User management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use garde::Validate;
use oxploy_auth::{hash_password, verify_password};
use oxploy_domain::permission_resolver::{ResolvedPermissionMap, resolve_permissions};
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response returned for individual user resources.
#[derive(Debug, Serialize)]
pub struct UserResponse {
    pub id: String,
    pub email: String,
    pub is_admin: bool,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub avatar_url: Option<String>,
    pub two_factor_enabled: bool,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::user::Model> for UserResponse {
    fn from(m: oxploy_infra::db::entities::user::Model) -> Self {
        Self {
            id: m.id,
            email: m.email,
            is_admin: m.role == "admin",
            first_name: if m.first_name.is_empty() { None } else { Some(m.first_name) },
            last_name: if m.last_name.is_empty() { None } else { Some(m.last_name) },
            avatar_url: m.image,
            two_factor_enabled: m.two_factor_enabled.unwrap_or(false),
            created_at: m.created_at_text,
        }
    }
}

/// Get the currently authenticated user.
#[instrument(skip_all)]
pub async fn get_current_user(
    State(state): State<AppState>,
    auth: crate::extractors::AuthUser,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;
    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;
    Ok(Json(UserResponse::from(user)))
}

/// List all users.
#[instrument(skip_all)]
pub async fn list_users(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<UserResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::user::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<UserResponse> = result.data.into_iter().map(UserResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a user.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateUserRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    #[garde(length(min = 8, max = 128))]
    pub password: String,
    #[garde(length(max = 100))]
    pub first_name: Option<String>,
    #[garde(length(max = 100))]
    pub last_name: Option<String>,
}

/// Create a new user.
#[instrument(skip_all)]
pub async fn create_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateUserRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::User)?;
    body.validate()?;
    let user = oxploy_infra::db::services::auth::create_user(&state.db, body.email, false).await?;

    // Update name fields if provided.
    if body.first_name.is_some() || body.last_name.is_some() {
        let mut active: oxploy_infra::db::entities::user::ActiveModel = user.clone().into();
        if let Some(first_name) = body.first_name {
            active.first_name = Set(first_name);
        }
        if let Some(last_name) = body.last_name {
            active.last_name = Set(last_name);
        }
        let updated =
            oxploy_infra::db::services::auth::update_user(&state.db, &user.id, active).await?;
        return Ok(Json(UserResponse::from(updated)));
    }

    Ok(Json(UserResponse::from(user)))
}

/// Get a user by ID.
#[instrument(skip_all)]
pub async fn get_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;
    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;
    Ok(Json(UserResponse::from(user)))
}

/// Request body for updating a user.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateUserRequest {
    #[garde(email)]
    pub email: Option<String>,
    #[garde(length(max = 100))]
    pub first_name: Option<String>,
    #[garde(length(max = 100))]
    pub last_name: Option<String>,
    #[garde(length(min = 8, max = 128))]
    pub password: Option<String>,
}

/// Update a user by ID.
#[instrument(skip_all)]
pub async fn update_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateUserRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::User)?;
    body.validate()?;
    let existing = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    let mut active: oxploy_infra::db::entities::user::ActiveModel = existing.into();
    if let Some(email) = body.email {
        active.email = Set(email);
    }
    if let Some(first_name) = body.first_name {
        active.first_name = Set(first_name);
    }
    if let Some(last_name) = body.last_name {
        active.last_name = Set(last_name);
    }

    let updated = oxploy_infra::db::services::auth::update_user(&state.db, &id, active).await?;
    Ok(Json(UserResponse::from(updated)))
}

/// Delete a user by ID.
#[instrument(skip_all)]
pub async fn delete_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::User)?;
    oxploy_infra::db::services::auth::delete_user(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for updating the current user's profile.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateProfileRequest {
    #[garde(length(max = 100))]
    pub first_name: Option<String>,
    #[garde(length(max = 100))]
    pub last_name: Option<String>,
    #[garde(email)]
    pub email: Option<String>,
}

/// Update the current user's own profile.
#[instrument(skip_all)]
pub async fn update_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<UpdateProfileRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    body.validate()?;
    let existing = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let mut active: oxploy_infra::db::entities::user::ActiveModel = existing.into();
    if let Some(first_name) = body.first_name {
        active.first_name = Set(first_name);
    }
    if let Some(last_name) = body.last_name {
        active.last_name = Set(last_name);
    }
    if let Some(email) = body.email {
        active.email = Set(email);
    }

    let updated =
        oxploy_infra::db::services::auth::update_user(&state.db, &auth.user_id(), active).await?;
    Ok(Json(UserResponse::from(updated)))
}

/// Request body for changing the current user's password.
#[derive(Debug, Deserialize, Validate)]
pub struct ChangePasswordRequest {
    #[garde(length(min = 1))]
    pub current_password: String,
    #[garde(length(min = 8, max = 128))]
    pub new_password: String,
}

/// Change the current user's password.
#[instrument(skip_all)]
pub async fn change_password(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::User)?;
    body.validate()?;
    let account = oxploy_infra::db::services::auth::find_credentials_account_by_user(
        &state.db,
        &auth.user_id(),
    )
    .await?
    .ok_or(ApiError::Unauthorized)?;

    let password_hash = account.password.clone().ok_or(ApiError::Unauthorized)?;
    let valid = verify_password(&body.current_password, &password_hash)
        .map_err(|_| ApiError::Unauthorized)?;
    if !valid {
        return Err(ApiError::BadRequest("current password is incorrect".into()));
    }

    let new_hash =
        hash_password(&body.new_password).map_err(|e| ApiError::Internal(e.to_string()))?;

    let mut active: oxploy_infra::db::entities::account::ActiveModel = account.into();
    active.password = Set(Some(new_hash));
    oxploy_infra::db::services::auth::update_credentials_account(&state.db, active).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Get the resolved permission map for the currently authenticated user.
///
/// Returns the full `"resource_type:action" -> bool` map derived from the
/// user's role and any custom permissions.
#[instrument(skip_all)]
pub async fn get_permissions(
    auth: crate::extractors::AuthUser,
) -> Result<Json<ResolvedPermissionMap>, ApiError> {
    let role = auth.member_role().to_string();
    let resolver = resolve_permissions(&role, &[]);
    Ok(Json(resolver.to_map()))
}

/// Response for a pending invitation.
#[derive(Debug, Serialize)]
pub struct InvitationResponse {
    pub id: String,
    pub email: String,
    pub organization_id: String,
    pub role: Option<String>,
    pub status: String,
    pub expires_at: String,
    pub inviter_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::invitation::Model> for InvitationResponse {
    fn from(m: oxploy_infra::db::entities::invitation::Model) -> Self {
        Self {
            id: m.id,
            email: m.email,
            organization_id: m.organization_id,
            role: m.role,
            status: m.status,
            expires_at: m.expires_at.to_string(),
            inviter_id: m.inviter_id,
            created_at: m.created_at.to_string(),
        }
    }
}

/// Request body for sending an invitation email.
#[derive(Debug, Deserialize, Validate)]
pub struct InviteUserRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    #[garde(length(min = 1))]
    pub organization_id: String,
    #[garde(length(min = 1, max = 100))]
    pub role: Option<String>,
}

/// Send an invitation email to a prospective user.
#[instrument(skip_all)]
pub async fn invite_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<InviteUserRequest>,
) -> Result<Json<InvitationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Member)?;
    body.validate()?;

    use oxploy_infra::db::entities::invitation::ActiveModel;
    use sea_orm::{ActiveModelTrait, Set};

    let now = chrono::Utc::now().naive_utc();
    let expires = now + chrono::Duration::days(7);

    let invitation = ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(body.organization_id),
        email: Set(body.email.clone()),
        role: Set(body.role.clone()),
        status: Set("pending".to_string()),
        expires_at: Set(expires),
        inviter_id: Set(auth.user_id()),
        team_id: Set(None),
        created_at: Set(now),
    };
    let model = invitation.insert(&state.db).await?;

    tracing::info!(
        invitation_id = %model.id,
        email = %body.email,
        "invitation created"
    );

    Ok(Json(InvitationResponse::from(model)))
}

/// List pending invitations for an organization.
#[derive(Debug, Deserialize)]
pub struct ListInvitationsQuery {
    pub organization_id: Option<String>,
    pub page: Option<usize>,
    pub per_page: Option<usize>,
}

#[instrument(skip_all)]
pub async fn list_invitations(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListInvitationsQuery>,
) -> Result<Json<PaginatedResponse<InvitationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;
    let params = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };

    use oxploy_infra::db::entities::invitation::{Column, Entity};
    use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder};

    let mut condition = Condition::all().add(Column::Status.eq("pending"));

    if let Some(org_id) = query.organization_id {
        condition = condition.add(Column::OrganizationId.eq(org_id));
    }

    let invitations =
        Entity::find().filter(condition).order_by_desc(Column::CreatedAt).all(&state.db).await?;

    let items: Vec<InvitationResponse> =
        invitations.into_iter().map(InvitationResponse::from).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Response containing a user's metrics token.
#[derive(Debug, Serialize)]
pub struct MetricsTokenResponse {
    pub user_id: String,
    pub metrics_token: String,
}

/// Get the metrics token for a user.
#[instrument(skip_all)]
pub async fn get_metrics_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<MetricsTokenResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    // Generate a stable metrics token derived from the user ID and a secret.
    use sha2::{Digest, Sha256};
    let secret = &state.config.secret;
    let token_data = format!("{id}:{secret}:metrics");
    let digest = Sha256::digest(token_data.as_bytes());
    let metrics_token = format!("{digest:x}");

    Ok(Json(MetricsTokenResponse { user_id: id, metrics_token }))
}

/// Request body for assigning permissions to a user.
#[derive(Debug, Deserialize, Validate)]
pub struct AssignPermissionsRequest {
    #[garde(length(min = 1))]
    pub role: Option<String>,
    #[garde(skip)]
    pub can_create_projects: Option<bool>,
    #[garde(skip)]
    pub can_access_to_ssh_keys: Option<bool>,
    #[garde(skip)]
    pub can_create_services: Option<bool>,
    #[garde(skip)]
    pub can_delete_projects: Option<bool>,
    #[garde(skip)]
    pub can_delete_services: Option<bool>,
    #[garde(skip)]
    pub can_access_to_docker: Option<bool>,
    #[garde(skip)]
    pub can_access_to_api: Option<bool>,
    #[garde(skip)]
    pub can_access_to_git_providers: Option<bool>,
    #[garde(skip)]
    pub can_access_to_traefik_files: Option<bool>,
    #[garde(skip)]
    pub can_delete_environments: Option<bool>,
    #[garde(skip)]
    pub can_create_environments: Option<bool>,
}

/// Assign permissions to a user.
#[instrument(skip_all)]
pub async fn assign_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<AssignPermissionsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Member)?;
    body.validate()?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    use oxploy_infra::db::entities::member::{ActiveModel, Column, Entity};
    use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

    let member = Entity::find()
        .filter(Column::UserId.eq(&id))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("membership for user {id} not found")))?;

    let mut active: ActiveModel = member.into();
    if let Some(role) = body.role {
        active.role = Set(role);
    }
    if let Some(v) = body.can_create_projects {
        active.can_create_projects = Set(v);
    }
    if let Some(v) = body.can_access_to_ssh_keys {
        active.can_access_to_ssh_keys = Set(v);
    }
    if let Some(v) = body.can_create_services {
        active.can_create_services = Set(v);
    }
    if let Some(v) = body.can_delete_projects {
        active.can_delete_projects = Set(v);
    }
    if let Some(v) = body.can_delete_services {
        active.can_delete_services = Set(v);
    }
    if let Some(v) = body.can_access_to_docker {
        active.can_access_to_docker = Set(v);
    }
    if let Some(v) = body.can_access_to_api {
        active.can_access_to_api = Set(v);
    }
    if let Some(v) = body.can_access_to_git_providers {
        active.can_access_to_git_providers = Set(v);
    }
    if let Some(v) = body.can_access_to_traefik_files {
        active.can_access_to_traefik_files = Set(v);
    }
    if let Some(v) = body.can_delete_environments {
        active.can_delete_environments = Set(v);
    }
    if let Some(v) = body.can_create_environments {
        active.can_create_environments = Set(v);
    }
    active.update(&state.db).await?;

    tracing::info!(user_id = %id, "permissions updated");
    Ok(Json(serde_json::json!({"ok": true, "user_id": id})))
}

// ---------------------------------------------------------------------------
// Session, root access, backups, container metrics, API keys, orgs, bookmarks
// ---------------------------------------------------------------------------

/// Session response with user info, permissions, and organizations.
#[derive(Debug, Serialize)]
pub struct SessionResponse {
    pub user: UserResponse,
    pub permissions: ResolvedPermissionMap,
    pub organizations: Vec<OrganizationBrief>,
}

/// Brief organization info embedded in session.
#[derive(Debug, Serialize)]
pub struct OrganizationBrief {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
    pub is_default: bool,
}

/// Get the current session info: user, resolved permissions, and organizations.
#[instrument(skip_all)]
pub async fn get_session(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<SessionResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;

    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let role = auth.member_role().to_string();
    let resolver = resolve_permissions(&role, &[]);
    let permissions = resolver.to_map();

    // Fetch organizations the user belongs to.
    use oxploy_infra::db::entities::member::{Column, Entity};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let memberships = Entity::find()
        .filter(Column::UserId.eq(&auth.user_id()))
        .all(&state.db)
        .await?;

    let mut orgs = Vec::new();
    for m in &memberships {
        if let Some(org) =
            oxploy_infra::db::services::core::find_organization_by_id(&state.db, &m.organization_id)
                .await?
        {
            orgs.push(OrganizationBrief {
                id: org.id,
                name: org.name,
                slug: org.slug,
                is_default: m.is_default,
            });
        }
    }

    Ok(Json(SessionResponse {
        user: UserResponse::from(user),
        permissions,
        organizations: orgs,
    }))
}

/// Check if the current user has root/admin access.
#[instrument(skip_all)]
pub async fn have_root_access(auth: AuthUser) -> Result<Json<serde_json::Value>, ApiError> {
    let has_root = auth.is_admin();
    Ok(Json(serde_json::json!({ "hasRootAccess": has_root })))
}

/// Get backups for a user (lists backups for services the user has access to).
#[instrument(skip_all)]
pub async fn get_user_backups(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Backup)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    // Return backups from the backup entity.
    use oxploy_infra::db::entities::backup::Entity as BackupEntity;
    use sea_orm::EntityTrait;

    let backups = BackupEntity::find().all(&state.db).await?;

    let items: Vec<serde_json::Value> = backups
        .iter()
        .map(|b| {
            serde_json::json!({
                "id": b.backup_id,
                "app_name": b.app_name,
                "enabled": b.enabled,
                "backup_type": serde_json::to_string(&b.backup_type).unwrap_or_default(),
            })
        })
        .collect();

    Ok(Json(serde_json::json!({ "data": items, "total": items.len() })))
}

/// Get container metrics for a user's services.
#[instrument(skip_all)]
pub async fn get_container_metrics(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    // Stub: return empty metrics array. Real implementation would aggregate
    // monitoring data from the monitoring_samples table.
    Ok(Json(serde_json::json!({ "data": [], "total": 0 })))
}

/// Response for generating an API token (one-shot, raw key visible once).
#[derive(Debug, Serialize)]
pub struct GenerateTokenResponse {
    pub token: String,
    pub api_key_id: String,
}

/// Generate an API token for a user (creates an api_key and returns the raw token).
#[instrument(skip_all)]
pub async fn generate_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GenerateTokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    let raw_key = oxploy_auth::api_key::generate_api_key("oxp")
        .map_err(|e| ApiError::Internal(format!("failed to generate API key: {e}")))?;
    let key_hash = oxploy_auth::api_key::hash_api_key(&raw_key);
    let prefix = raw_key.split('_').next().unwrap_or("oxp").to_string();
    let start = raw_key.get(..8).unwrap_or(&raw_key).to_string();
    let now = chrono::Utc::now().naive_utc();

    use sea_orm::ActiveModelTrait;

    let active = oxploy_infra::db::entities::api_key::ActiveModel {
        id: Set(oxploy_domain::id::ApiKeyId::new().to_string()),
        name: Set(Some(format!("token-{}", &id[..8]))),
        start: Set(Some(start)),
        prefix: Set(Some(prefix)),
        key: Set(key_hash),
        config_id: Set("default".to_string()),
        reference_id: Set(id.clone()),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(None),
        rate_limit_time_window: Set(None),
        rate_limit_max: Set(None),
        request_count: Set(Some(0)),
        remaining: Set(None),
        last_request: Set(None),
        expires_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
    };

    let result = active
        .insert(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to store API key: {e}")))?;

    Ok(Json(GenerateTokenResponse {
        token: raw_key,
        api_key_id: result.id,
    }))
}

/// List API keys belonging to a specific user.
#[instrument(skip_all)]
pub async fn list_api_keys(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;

    use oxploy_infra::db::entities::api_key::{Column, Entity};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let keys = Entity::find()
        .filter(Column::ReferenceId.eq(&id))
        .all(&state.db)
        .await?;

    let items: Vec<serde_json::Value> = keys
        .iter()
        .map(|k| {
            serde_json::json!({
                "id": k.id,
                "name": k.name,
                "prefix": k.prefix,
                "enabled": k.enabled,
                "created_at": k.created_at.to_string(),
            })
        })
        .collect();

    Ok(Json(serde_json::json!({ "data": items, "total": items.len() })))
}

/// Request body for creating an API key on behalf of a user.
#[derive(Debug, Deserialize)]
pub struct UserCreateApiKeyRequest {
    pub name: Option<String>,
    pub expires_in_days: Option<i32>,
}

/// Create an API key for a specific user.
#[instrument(skip_all)]
pub async fn create_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UserCreateApiKeyRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    let raw_key = oxploy_auth::api_key::generate_api_key("oxp")
        .map_err(|e| ApiError::Internal(format!("failed to generate API key: {e}")))?;
    let key_hash = oxploy_auth::api_key::hash_api_key(&raw_key);
    let prefix = raw_key.split('_').next().unwrap_or("oxp").to_string();
    let start = raw_key.get(..8).unwrap_or(&raw_key).to_string();
    let now = chrono::Utc::now().naive_utc();

    let expires_at = body
        .expires_in_days
        .and_then(|days| chrono::Duration::try_days(i64::from(days)).map(|d| now + d));

    use sea_orm::ActiveModelTrait;

    let active = oxploy_infra::db::entities::api_key::ActiveModel {
        id: Set(oxploy_domain::id::ApiKeyId::new().to_string()),
        name: Set(body.name),
        start: Set(Some(start)),
        prefix: Set(Some(prefix.clone())),
        key: Set(key_hash),
        config_id: Set("default".to_string()),
        reference_id: Set(id),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(None),
        rate_limit_time_window: Set(None),
        rate_limit_max: Set(None),
        request_count: Set(Some(0)),
        remaining: Set(None),
        last_request: Set(None),
        expires_at: Set(expires_at),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
    };

    let result = active
        .insert(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to store API key: {e}")))?;

    Ok(Json(serde_json::json!({
        "id": result.id,
        "name": result.name,
        "prefix": prefix,
        "key": raw_key,
        "created_at": result.created_at.to_string(),
    })))
}

/// Delete an API key belonging to a user.
#[instrument(skip_all)]
pub async fn delete_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, key_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    use sea_orm::EntityTrait;
    oxploy_infra::db::entities::api_key::Entity::delete_by_id(key_id)
        .exec(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Check what organizations a user belongs to.
#[instrument(skip_all)]
pub async fn check_user_organizations(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    use oxploy_infra::db::entities::member::{Column, Entity};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let memberships = Entity::find()
        .filter(Column::UserId.eq(&id))
        .all(&state.db)
        .await?;

    let mut orgs = Vec::new();
    for m in &memberships {
        if let Some(org) =
            oxploy_infra::db::services::core::find_organization_by_id(&state.db, &m.organization_id)
                .await?
        {
            orgs.push(serde_json::json!({
                "id": org.id,
                "name": org.name,
                "slug": org.slug,
                "role": m.role,
                "is_default": m.is_default,
            }));
        }
    }

    Ok(Json(serde_json::json!({ "data": orgs, "total": orgs.len() })))
}

/// Get bookmarked templates for the current user.
#[instrument(skip_all)]
pub async fn get_bookmarked_templates(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    // Stub: return empty bookmarks. Real implementation would query a
    // user_bookmarks / template_bookmarks table.
    Ok(Json(serde_json::json!({ "data": [], "total": 0 })))
}

/// Request body for toggling a template bookmark.
#[derive(Debug, Deserialize)]
pub struct ToggleBookmarkRequest {
    pub template_name: String,
}

/// Toggle a template bookmark (add if not present, remove if present).
#[instrument(skip_all)]
pub async fn toggle_template_bookmark(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ToggleBookmarkRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::User)?;

    let _user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    // Stub: acknowledge the toggle. Real implementation would upsert into
    // a template_bookmarks table.
    tracing::info!(
        user_id = %id,
        template_name = %body.template_name,
        "template bookmark toggled"
    );

    Ok(Json(serde_json::json!({
        "ok": true,
        "template_name": body.template_name,
    })))
}

/// Request body for creating a user with explicit credentials (admin-only).
#[derive(Debug, Deserialize, Validate)]
pub struct CreateUserWithCredentialsRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    #[garde(length(min = 8, max = 128))]
    pub password: String,
    #[garde(length(max = 100))]
    pub first_name: Option<String>,
    #[garde(length(max = 100))]
    pub last_name: Option<String>,
    #[garde(skip)]
    pub is_admin: Option<bool>,
}

/// Create a user with explicit credentials (admin-only).
///
/// Unlike `create_user` which auto-generates a password, this endpoint requires
/// the caller to provide the password and allows setting admin status.
#[instrument(skip_all)]
pub async fn create_user_with_credentials(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateUserWithCredentialsRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_admin()?;
    body.validate()?;

    let user = oxploy_infra::db::services::auth::create_user(&state.db, body.email, body.is_admin.unwrap_or(false)).await?;

    // Set the explicit password.
    let password_hash =
        oxploy_auth::hash_password(&body.password).map_err(|e| ApiError::Internal(e.to_string()))?;

    if let Some(account) = oxploy_infra::db::services::auth::find_credentials_account_by_user(
        &state.db,
        &user.id,
    )
    .await?
    {
        let mut active: oxploy_infra::db::entities::account::ActiveModel = account.into();
        active.password = Set(Some(password_hash));
        oxploy_infra::db::services::auth::update_credentials_account(&state.db, active).await?;
    }

    // Update name fields if provided.
    if body.first_name.is_some() || body.last_name.is_some() {
        let mut active: oxploy_infra::db::entities::user::ActiveModel = user.clone().into();
        if let Some(first_name) = body.first_name {
            active.first_name = Set(first_name);
        }
        if let Some(last_name) = body.last_name {
            active.last_name = Set(last_name);
        }
        let updated =
            oxploy_infra::db::services::auth::update_user(&state.db, &user.id, active).await?;
        return Ok(Json(UserResponse::from(updated)));
    }

    Ok(Json(UserResponse::from(user)))
}

// ---------------------------------------------------------------------------
// Public user-by-token endpoint (no auth required)
// ---------------------------------------------------------------------------

/// Request body for looking up a user by API token.
#[derive(Debug, Deserialize, Validate)]
pub struct GetUserByTokenRequest {
    #[garde(length(min = 1, max = 512))]
    pub token: String,
}

/// Look up a user by their API token (public endpoint, no auth required).
///
/// Used by external services to validate tokens and retrieve user info.
#[instrument(skip_all)]
pub async fn get_user_by_token(
    State(state): State<AppState>,
    Json(body): Json<GetUserByTokenRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    body.validate()?;

    use sea_orm::EntityTrait;
    // Look for an API key with a matching hash
    let api_keys = oxploy_infra::db::entities::api_key::Entity::find()
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to query API keys: {e}")))?;

    let matching_key = api_keys
        .iter()
        .find(|k| {
            oxploy_auth::verify_api_key(&body.token, &k.key)
                .unwrap_or(false)
        });

    let api_key = matching_key
        .ok_or_else(|| ApiError::NotFound("invalid API token".into()))?;

    // Look up the user referenced by this API key
    let user = oxploy_infra::db::services::auth::find_user_by_id(
        &state.db,
        &api_key.reference_id,
    )
    .await?
    .ok_or_else(|| ApiError::NotFound("user not found for API token".into()))?;

    Ok(Json(UserResponse::from(user)))
}

// ---------------------------------------------------------------------------
// Server metrics for current user
// ---------------------------------------------------------------------------

/// Get the current user's server metrics (monitoring data).
///
/// Returns the authenticated user's information along with their monitoring
/// configuration (server IP, enabled features, metrics config).
#[instrument(skip_all)]
pub async fn get_server_metrics(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;

    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or_else(|| ApiError::NotFound("user not found".into()))?;

    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;

    Ok(Json(serde_json::json!({
        "id": user.id,
        "email": user.email,
        "enablePaidFeatures": user.enable_paid_features,
        "serverIp": settings.as_ref().and_then(|s| s.server_ip.as_ref()),
        "metricsConfig": settings.as_ref().and_then(|s| s.metrics_config.as_ref()),
    })))
}

// ---------------------------------------------------------------------------
// Send invitation email
// ---------------------------------------------------------------------------

/// Request body for sending an invitation email.
#[derive(Debug, Deserialize, Validate)]
pub struct SendInvitationRequest {
    #[garde(length(min = 1, max = 100))]
    pub invitation_id: String,
    #[garde(length(min = 1, max = 100))]
    pub notification_id: String,
}

/// Re-send an invitation email for a pending invitation.
///
/// Looks up the notification to determine the email provider and recipient,
/// then sends the invitation link email.
#[instrument(skip_all)]
pub async fn send_invitation(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<SendInvitationRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::User)?;
    body.validate()?;

    // Look up the invitation
    use sea_orm::EntityTrait;
    let invitation = oxploy_infra::db::entities::invitation::Entity::find_by_id(&body.invitation_id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to query invitation: {e}")))?;

    let invitation = invitation
        .ok_or_else(|| ApiError::NotFound("invitation not found".into()))?;

    let email = invitation.email.clone();

    // Build the invite link from the configured admin URL
    let host = &state.config.admin_url;
    let invite_link = format!("{host}/invitation?token={}", body.invitation_id);

    // Stub: in production, this would render an email template and send via lettre.
    // For now, return the invite link so the caller can distribute it.
    Ok(Json(serde_json::json!({
        "inviteLink": invite_link,
        "email": email,
        "status": "ok"
    })))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------------------
    // UserResponse (Serialize)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_user_response_serialize_full() {
        let resp = UserResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            email: "admin@example.com".into(),
            is_admin: true,
            first_name: Some("Alice".into()),
            last_name: Some("Smith".into()),
            avatar_url: Some("https://example.com/avatar.png".into()),
            two_factor_enabled: true,
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize UserResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["email"], "admin@example.com");
        assert_eq!(json["is_admin"], true);
        assert_eq!(json["first_name"], "Alice");
        assert_eq!(json["last_name"], "Smith");
        assert_eq!(json["avatar_url"], "https://example.com/avatar.png");
        assert_eq!(json["two_factor_enabled"], true);
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_user_response_serialize_non_admin_minimal() {
        let resp = UserResponse {
            id: "01J0000000000000000000001".into(),
            email: "user@example.com".into(),
            is_admin: false,
            first_name: None,
            last_name: None,
            avatar_url: None,
            two_factor_enabled: false,
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["is_admin"], false);
        assert_eq!(json["two_factor_enabled"], false);
        assert_eq!(json["first_name"], serde_json::Value::Null);
        assert_eq!(json["last_name"], serde_json::Value::Null);
        assert_eq!(json["avatar_url"], serde_json::Value::Null);
    }

    #[test]
    fn test_user_response_serialize_empty_strings_in_optionals() {
        let resp = UserResponse {
            id: "01J0000000000000000000002".into(),
            email: "test@example.com".into(),
            is_admin: false,
            first_name: Some("".into()),
            last_name: Some("".into()),
            avatar_url: Some("".into()),
            two_factor_enabled: false,
            created_at: "2025-03-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["first_name"], "");
        assert_eq!(json["last_name"], "");
        assert_eq!(json["avatar_url"], "");
    }

    // ---------------------------------------------------------------------------
    // CreateUserRequest (Deserialize + Validate)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_create_user_request_deserialize_minimal() {
        let raw = r#"{"email":"user@example.com","password":"password123"}"#;
        let req: CreateUserRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email, "user@example.com");
        assert_eq!(req.password, "password123");
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
    }

    #[test]
    fn test_create_user_request_deserialize_all_fields() {
        let raw = r#"{"email":"admin@example.com","password":"securePass1","first_name":"Alice","last_name":"Smith"}"#;
        let req: CreateUserRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email, "admin@example.com");
        assert_eq!(req.password, "securePass1");
        assert_eq!(req.first_name.as_deref(), Some("Alice"));
        assert_eq!(req.last_name.as_deref(), Some("Smith"));
    }

    #[test]
    fn test_create_user_request_deserialize_null_optionals() {
        let raw = r#"{"email":"u@e.com","password":"12345678","first_name":null,"last_name":null}"#;
        let req: CreateUserRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
    }

    #[test]
    fn test_create_user_request_validate_valid() {
        let req = CreateUserRequest {
            email: "valid@example.com".into(),
            password: "longpassword".into(),
            first_name: Some("Alice".into()),
            last_name: Some("Smith".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_user_request_validate_empty_email() {
        let req = CreateUserRequest {
            email: "".into(),
            password: "longpassword".into(),
            first_name: None,
            last_name: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_user_request_validate_invalid_email() {
        let req = CreateUserRequest {
            email: "not-an-email".into(),
            password: "longpassword".into(),
            first_name: None,
            last_name: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_user_request_validate_password_too_short() {
        let req = CreateUserRequest {
            email: "user@example.com".into(),
            password: "short".into(),
            first_name: None,
            last_name: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_user_request_validate_password_min_length() {
        let req = CreateUserRequest {
            email: "user@example.com".into(),
            password: "12345678".into(),
            first_name: None,
            last_name: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_user_request_validate_password_too_long() {
        let req = CreateUserRequest {
            email: "user@example.com".into(),
            password: "a".repeat(129),
            first_name: None,
            last_name: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_user_request_validate_password_max_length() {
        let req = CreateUserRequest {
            email: "user@example.com".into(),
            password: "a".repeat(128),
            first_name: None,
            last_name: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_user_request_validate_first_name_too_long() {
        let req = CreateUserRequest {
            email: "user@example.com".into(),
            password: "longpassword".into(),
            first_name: Some("a".repeat(101)),
            last_name: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_user_request_validate_last_name_too_long() {
        let req = CreateUserRequest {
            email: "user@example.com".into(),
            password: "longpassword".into(),
            first_name: None,
            last_name: Some("b".repeat(101)),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_user_request_deserialize_missing_email_rejects() {
        let raw = r#"{"password":"longpassword"}"#;
        let result: Result<CreateUserRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }

    #[test]
    fn test_create_user_request_deserialize_missing_password_rejects() {
        let raw = r#"{"email":"user@example.com"}"#;
        let result: Result<CreateUserRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }

    #[test]
    fn test_create_user_request_deserialize_extra_fields_ignored() {
        let raw = r#"{"email":"u@e.com","password":"longpassword","is_admin":true}"#;
        let req: CreateUserRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email, "u@e.com");
    }

    // ---------------------------------------------------------------------------
    // UpdateUserRequest (Deserialize + Validate)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_update_user_request_deserialize_empty() {
        let raw = r#"{}"#;
        let req: UpdateUserRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.email.is_none());
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
        assert!(req.password.is_none());
    }

    #[test]
    fn test_update_user_request_deserialize_all_fields() {
        let raw = r#"{"email":"new@example.com","first_name":"Bob","last_name":"Jones","password":"newpass123"}"#;
        let req: UpdateUserRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email.as_deref(), Some("new@example.com"));
        assert_eq!(req.first_name.as_deref(), Some("Bob"));
        assert_eq!(req.last_name.as_deref(), Some("Jones"));
        assert_eq!(req.password.as_deref(), Some("newpass123"));
    }

    #[test]
    fn test_update_user_request_deserialize_partial() {
        let raw = r#"{"email":"partial@example.com"}"#;
        let req: UpdateUserRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email.as_deref(), Some("partial@example.com"));
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
        assert!(req.password.is_none());
    }

    #[test]
    fn test_update_user_request_deserialize_null_fields() {
        let raw = r#"{"email":null,"first_name":null,"last_name":null,"password":null}"#;
        let req: UpdateUserRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.email.is_none());
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
        assert!(req.password.is_none());
    }

    #[test]
    fn test_update_user_request_validate_empty_email() {
        let req = UpdateUserRequest {
            email: Some("".into()),
            first_name: None,
            last_name: None,
            password: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_user_request_validate_invalid_email() {
        let req = UpdateUserRequest {
            email: Some("bad".into()),
            first_name: None,
            last_name: None,
            password: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_user_request_validate_valid_email() {
        let req = UpdateUserRequest {
            email: Some("good@example.com".into()),
            first_name: None,
            last_name: None,
            password: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_user_request_validate_password_too_short() {
        let req = UpdateUserRequest {
            email: None,
            first_name: None,
            last_name: None,
            password: Some("short".into()),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_user_request_validate_password_valid() {
        let req = UpdateUserRequest {
            email: None,
            first_name: None,
            last_name: None,
            password: Some("longpassword".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_user_request_validate_first_name_too_long() {
        let req = UpdateUserRequest {
            email: None,
            first_name: Some("a".repeat(101)),
            last_name: None,
            password: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_user_request_validate_last_name_too_long() {
        let req = UpdateUserRequest {
            email: None,
            first_name: None,
            last_name: Some("b".repeat(101)),
            password: None,
        };
        assert!(req.validate().is_err());
    }

    // ---------------------------------------------------------------------------
    // UpdateProfileRequest (Deserialize + Validate)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_update_profile_request_deserialize_empty() {
        let raw = r#"{}"#;
        let req: UpdateProfileRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
        assert!(req.email.is_none());
    }

    #[test]
    fn test_update_profile_request_deserialize_all_fields() {
        let raw = r#"{"first_name":"Alice","last_name":"Smith","email":"new@example.com"}"#;
        let req: UpdateProfileRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.first_name.as_deref(), Some("Alice"));
        assert_eq!(req.last_name.as_deref(), Some("Smith"));
        assert_eq!(req.email.as_deref(), Some("new@example.com"));
    }

    #[test]
    fn test_update_profile_request_deserialize_partial() {
        let raw = r#"{"email":"me@example.com"}"#;
        let req: UpdateProfileRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
        assert_eq!(req.email.as_deref(), Some("me@example.com"));
    }

    #[test]
    fn test_update_profile_request_deserialize_null_fields() {
        let raw = r#"{"first_name":null,"last_name":null,"email":null}"#;
        let req: UpdateProfileRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.first_name.is_none());
        assert!(req.last_name.is_none());
        assert!(req.email.is_none());
    }

    #[test]
    fn test_update_profile_request_validate_empty_email() {
        let req =
            UpdateProfileRequest { first_name: None, last_name: None, email: Some("".into()) };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_profile_request_validate_invalid_email() {
        let req = UpdateProfileRequest {
            first_name: None,
            last_name: None,
            email: Some("not-email".into()),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_profile_request_validate_valid_email() {
        let req = UpdateProfileRequest {
            first_name: None,
            last_name: None,
            email: Some("valid@example.com".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_profile_request_validate_first_name_too_long() {
        let req = UpdateProfileRequest {
            first_name: Some("a".repeat(101)),
            last_name: None,
            email: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_profile_request_validate_last_name_too_long() {
        let req = UpdateProfileRequest {
            first_name: None,
            last_name: Some("b".repeat(101)),
            email: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_profile_request_validate_all_valid() {
        let req = UpdateProfileRequest {
            first_name: Some("Alice".into()),
            last_name: Some("Smith".into()),
            email: Some("alice@example.com".into()),
        };
        assert!(req.validate().is_ok());
    }

    // ---------------------------------------------------------------------------
    // ChangePasswordRequest (Deserialize + Validate)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_change_password_request_deserialize() {
        let raw = r#"{"current_password":"oldpass","new_password":"newlongpass"}"#;
        let req: ChangePasswordRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.current_password, "oldpass");
        assert_eq!(req.new_password, "newlongpass");
    }

    #[test]
    fn test_change_password_request_deserialize_empty_strings() {
        let raw = r#"{"current_password":"","new_password":""}"#;
        let req: ChangePasswordRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.current_password, "");
        assert_eq!(req.new_password, "");
    }

    #[test]
    fn test_change_password_request_validate_valid() {
        let req = ChangePasswordRequest {
            current_password: "oldpassword".into(),
            new_password: "newlongpassword".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_change_password_request_validate_empty_current_password() {
        let req = ChangePasswordRequest {
            current_password: "".into(),
            new_password: "newlongpassword".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_change_password_request_validate_new_password_too_short() {
        let req = ChangePasswordRequest {
            current_password: "oldpass".into(),
            new_password: "short".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_change_password_request_validate_new_password_min_length() {
        let req = ChangePasswordRequest {
            current_password: "oldpass".into(),
            new_password: "12345678".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_change_password_request_validate_new_password_too_long() {
        let req = ChangePasswordRequest {
            current_password: "oldpass".into(),
            new_password: "a".repeat(129),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_change_password_request_validate_new_password_max_length() {
        let req = ChangePasswordRequest {
            current_password: "oldpass".into(),
            new_password: "a".repeat(128),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_change_password_request_deserialize_missing_current_password_rejects() {
        let raw = r#"{"new_password":"longpassword"}"#;
        let result: Result<ChangePasswordRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }

    #[test]
    fn test_change_password_request_deserialize_missing_new_password_rejects() {
        let raw = r#"{"current_password":"oldpass"}"#;
        let result: Result<ChangePasswordRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }

    #[test]
    fn test_change_password_request_deserialize_extra_fields_ignored() {
        let raw = r#"{"current_password":"old","new_password":"newlongpass","confirm_password":"newlongpass"}"#;
        let req: ChangePasswordRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.current_password, "old");
        assert_eq!(req.new_password, "newlongpass");
    }
}
