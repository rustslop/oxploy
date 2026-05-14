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
