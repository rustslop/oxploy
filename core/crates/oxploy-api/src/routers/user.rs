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
        let req = UpdateProfileRequest {
            first_name: None,
            last_name: None,
            email: Some("".into()),
        };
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
