//! User management endpoints.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::http::header::{COOKIE, SET_COOKIE};
use garde::Validate;
use oxploy_auth::hash_password;
use oxploy_domain::permission_resolver::resolve_permissions;
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, Set,
    TransactionTrait, sea_query::Expr,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use tracing::instrument;

/// Response returned for individual user resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct UserResponse {
    pub id: String,
    pub email: String,
    pub is_admin: bool,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub avatar_url: Option<String>,
    pub two_factor_enabled: bool,
    pub force_password_reset: bool,
    pub created_at: String,
    /// True only on the `/user/me` payload of an impersonation session
    /// (DIV-23) — drives the "viewing as" banner in the admin SPA.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_impersonated: bool,
    /// True only on the `/users/me` payload of a user who has to enrol a
    /// second factor before anything else.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mfa_enrollment_required: bool,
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
            force_password_reset: m.force_password_reset,
            created_at: m.created_at_text,
            is_impersonated: false,
            mfa_enrollment_required: false,
        }
    }
}

/// Get the currently authenticated user.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/users/me",
    operation_id = "user_get_current_user",
    tag = "user",
    responses((status = OK, body = UserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_current_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: crate::extractors::AuthUser,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;
    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;
    let must_enroll = crate::routers::second_factor::must_enroll(&state.db, &user).await?;
    let mut response = UserResponse::from(user);
    response.mfa_enrollment_required = must_enroll;

    // Impersonation flag (DIV-23): resolve the caller's session and surface
    // `impersonated_by` so the FE can render the "viewing as" banner.
    if let Some(cookie_header) = headers.get(COOKIE).and_then(|v| v.to_str().ok())
        && let Some(token) = oxploy_auth::extract_session_token(cookie_header)
        && let Some(session) = oxploy_infra::db::services::auth::find_session_by_token(
            &state.db,
            &oxploy_auth::hash_session_token(token),
        )
        .await?
        && session.impersonated_by.is_some()
    {
        response.is_impersonated = true;
        response.mfa_enrollment_required = false;
    }

    Ok(Json(response))
}

async fn require_visible_user(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
) -> Result<(), ApiError> {
    match crate::tenancy::visible_users(auth, db).await? {
        Some(ids) if !ids.contains(id) => Err(ApiError::NotFound(format!("user {id} not found"))),
        _ => Ok(()),
    }
}

/// List the users the caller may see: everyone for an instance administrator, else the members
/// of the caller's organization.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/users",
    operation_id = "user_list_users",
    tag = "user",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<UserResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_users(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<UserResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;
    if let Some(ids) = crate::tenancy::visible_users(&auth, &state.db).await? {
        use oxploy_infra::db::entities::user;
        let users = user::Entity::find()
            .filter(user::Column::Id.is_in(ids))
            .order_by_asc(user::Column::Email)
            .all(&state.db)
            .await?;
        let total = users.len();
        let items = users.into_iter().map(UserResponse::from).collect();
        return Ok(Json(PaginatedResponse::from_slice(items, &params, total)));
    }
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::user::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<UserResponse> = result.data.into_iter().map(UserResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a user.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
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
// Fresh-eyes round 6 (major): `password` used to be validated then silently
// discarded — the invited user could never log in (no credentials account was
// ever created). Chosen fix per the judge's options: hash + store, mirroring
// the register path (argon2id credentials account), instead of removing the
// field for a future invite-token flow.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/users",
    operation_id = "user_create_user",
    tag = "user",
    request_body = Object,
    responses((status = OK, body = UserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateUserRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::User)?;
    body.validate()?;
    if oxploy_infra::db::services::auth::email_taken(&state.db, &body.email, None).await? {
        return Err(ApiError::Conflict(format!("user {} already exists", body.email)));
    }

    let password_hash =
        hash_password(&body.password).map_err(|e| ApiError::Internal(e.to_string()))?;

    let txn = state.db.begin().await?;
    let user = oxploy_infra::db::services::auth::create_user(&txn, body.email, false).await?;

    // Credentials account (provider "credentials", account_id = email — the
    // same shape the register flow creates).
    oxploy_infra::db::services::auth::create_account(
        &txn,
        user.id.clone(),
        "credentials".to_owned(),
        user.email.clone(),
        Some(password_hash),
    )
    .await?;
    join_organization_of(&auth, &txn, &user.id).await?;
    txn.commit().await?;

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

async fn join_organization_of(
    auth: &AuthUser,
    db: &sea_orm::DatabaseTransaction,
    user_id: &str,
) -> Result<(), ApiError> {
    let organization_id = match auth.organization_id() {
        Some(id) => Some(id),
        None => oxploy_infra::db::services::auth::only_organization_id(db).await?,
    };
    if let Some(id) = organization_id {
        super::organization::create_member_row_in_txn(db, &id, user_id, "member").await?;
    }
    Ok(())
}

/// Request body for creating a user with explicit credentials (admin-only, IAM-026).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateUserWithCredentialsRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    #[garde(length(min = 8, max = 128))]
    pub password: String,
    #[garde(length(max = 100))]
    pub first_name: Option<String>,
    #[garde(length(max = 100))]
    pub last_name: Option<String>,
    #[serde(default)]
    #[garde(skip)]
    pub is_admin: Option<bool>,
    /// Require the user to change their password on first login (IAM-027).
    #[serde(default)]
    #[garde(skip)]
    pub force_password_reset: Option<bool>,
}

/// Create a user with explicit credentials (admin-only, IAM-026).
///
/// Works even when public registration is disabled, allowing admins to
/// provision accounts with an explicit password, optional admin flag, and
/// optional `force_password_reset` flag.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/users/with-credentials",
    operation_id = "user_create_user_with_credentials",
    tag = "user",
    request_body = CreateUserWithCredentialsRequest,
    responses((status = OK, body = UserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_user_with_credentials(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateUserWithCredentialsRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_admin()?;
    if body.is_admin == Some(true) {
        auth.require_platform_admin()?;
    }
    body.validate()?;

    if oxploy_infra::db::services::auth::email_taken(&state.db, &body.email, None).await? {
        return Err(ApiError::Conflict(format!("user {} already exists", body.email)));
    }

    let password_hash =
        hash_password(&body.password).map_err(|e| ApiError::Internal(e.to_string()))?;

    let txn = state.db.begin().await?;
    let mut created = oxploy_infra::db::services::auth::create_user(
        &txn,
        body.email.clone(),
        body.is_admin.unwrap_or(false),
    )
    .await?;

    if body.first_name.is_some() || body.last_name.is_some() || body.force_password_reset.is_some()
    {
        let mut active: oxploy_infra::db::entities::user::ActiveModel = created.into();
        if let Some(first_name) = body.first_name {
            active.first_name = Set(first_name);
        }
        if let Some(last_name) = body.last_name {
            active.last_name = Set(last_name);
        }
        if let Some(force_reset) = body.force_password_reset {
            active.force_password_reset = Set(force_reset);
        }
        created = active.update(&txn).await?;
    }

    oxploy_infra::db::services::auth::create_account(
        &txn,
        created.id.clone(),
        "credentials".to_owned(),
        created.email.clone(),
        Some(password_hash),
    )
    .await?;
    if body.is_admin != Some(true) {
        join_organization_of(&auth, &txn, &created.id).await?;
    }

    txn.commit().await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        &created.email,
        "admin",
        "admin.create_user_with_credentials",
        "user",
        Some(&created.id),
        Some(&created.email),
        None,
    )
    .await;

    Ok(Json(UserResponse::from(created)))
}

/// Get a user by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/users/{id}",
    operation_id = "user_get_user",
    tag = "user",
    params(("id" = String, Path)),
    responses((status = OK, body = UserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::User)?;
    require_visible_user(&auth, &state.db, &id).await?;
    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;
    Ok(Json(UserResponse::from(user)))
}

/// Request body for updating a user.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateUserRequest {
    #[garde(email)]
    pub email: Option<String>,
    #[garde(length(max = 100))]
    pub first_name: Option<String>,
    #[garde(length(max = 100))]
    pub last_name: Option<String>,
    #[garde(length(min = 8, max = 128))]
    pub password: Option<String>,
    /// Require the user to change their password on next login (admin-only, IAM-027).
    #[serde(default)]
    #[garde(skip)]
    pub force_password_reset: Option<bool>,
}

/// Update a user by ID.
// Fresh-eyes round 6 (major): a provided `password` used to be validated then
// silently discarded. It is now hashed and stored: updates the existing
// credentials account, or creates one when the user had none (e.g. users
// created before this fix or OAuth-only accounts).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/users/{id}",
    operation_id = "user_update_user",
    tag = "user",
    params(("id" = String, Path)),
    request_body = UpdateUserRequest,
    responses((status = OK, body = UserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateUserRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::User)?;
    require_visible_user(&auth, &state.db, &id).await?;
    if id != auth.user_id() || body.password.is_some() || body.force_password_reset.is_some() {
        auth.require_platform_admin()?;
    }
    check_email(body.email.as_deref())?;
    body.validate()?;
    let existing = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;
    require_free_email(&state.db, &existing, body.email.as_deref()).await?;

    if body.password.is_some()
        && oxploy_infra::db::services::groups::is_service_user(&state.db, &id).await?
    {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "password".to_owned(),
                vec!["a service user has no password: it signs in by no method".to_owned()],
            ))
            .collect(),
        });
    }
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
    if let Some(force_reset) = body.force_password_reset {
        active.force_password_reset = Set(force_reset);
    }

    let updated = oxploy_infra::db::services::auth::update_user(&state.db, &id, active)
        .await
        .map_err(email_conflict)?;

    if body.force_password_reset == Some(true) {
        oxploy_infra::db::services::auth::revoke_user_sessions(&state.db, &id).await?;
    }

    if let Some(password) = body.password {
        let password_hash =
            hash_password(&password).map_err(|e| ApiError::Internal(e.to_string()))?;
        match oxploy_infra::db::services::auth::find_credentials_account_by_user(&state.db, &id)
            .await?
        {
            Some(account) => {
                let mut acc: oxploy_infra::db::entities::account::ActiveModel = account.into();
                acc.password = Set(Some(password_hash));
                oxploy_infra::db::services::auth::update_credentials_account(&state.db, acc)
                    .await?;
            }
            None => {
                oxploy_infra::db::services::auth::create_account(
                    &state.db,
                    id.clone(),
                    "credentials".to_owned(),
                    updated.email.clone(),
                    Some(password_hash),
                )
                .await?;
            }
        }
    }

    Ok(Json(UserResponse::from(updated)))
}

/// Delete a user by ID.
///
/// Refuses with `409 Conflict` if the user is the sole owner of any
/// organization, and cleans up all sessions, API keys, accounts, 2FA records,
/// passkeys, memberships, and pending deletion codes in one transaction.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/users/{id}",
    operation_id = "user_delete_user",
    tag = "user",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_user(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::User)?;
    require_visible_user(&auth, &state.db, &id).await?;
    auth.require_platform_admin()?;
    let target = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    let txn = state.db.begin().await?;
    delete_user_account_in_txn(&txn, &target.id).await?;
    txn.commit().await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        &target.email,
        "admin",
        "admin.delete_user",
        "user",
        Some(&target.id),
        Some(&target.email),
        None,
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true})))
}

#[derive(Validate)]
struct EmailCheck<'a> {
    #[garde(email, length(max = 255))]
    email: &'a str,
}

fn check_email(email: Option<&str>) -> Result<(), ApiError> {
    match email {
        Some(email) if (EmailCheck { email }).validate().is_err() => {
            Err(ApiError::BadRequest("invalid email address".into()))
        }
        _ => Ok(()),
    }
}

async fn require_free_email(
    db: &sea_orm::DatabaseConnection,
    user: &oxploy_infra::db::entities::user::Model,
    email: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(email) = email
        && !email.eq_ignore_ascii_case(&user.email)
        && oxploy_infra::db::services::auth::email_taken(db, email, Some(&user.id)).await?
    {
        return Err(ApiError::Conflict("email is already in use".into()));
    }
    Ok(())
}

fn email_conflict(error: sea_orm::DbErr) -> ApiError {
    if matches!(error.sql_err(), Some(sea_orm::SqlErr::UniqueConstraintViolation(_))) {
        ApiError::Conflict("email is already in use".into())
    } else {
        error.into()
    }
}

/// Request body for updating the current user's profile.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    patch,
    path = "/users/profile",
    operation_id = "user_update_profile",
    tag = "user",
    request_body = UpdateProfileRequest,
    responses((status = OK, body = UserResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_profile(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<UpdateProfileRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    check_email(body.email.as_deref())?;
    body.validate()?;
    let existing = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;
    require_free_email(&state.db, &existing, body.email.as_deref()).await?;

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

    let updated = oxploy_infra::db::services::auth::update_user(&state.db, &auth.user_id(), active)
        .await
        .map_err(email_conflict)?;
    Ok(Json(UserResponse::from(updated)))
}

/// Request body for changing the current user's password.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ChangePasswordRequest {
    #[garde(length(min = 1))]
    pub current_password: String,
    #[garde(length(min = 8, max = 128))]
    pub new_password: String,
}

/// Change the current user's password.
///
/// Any authenticated user may change their own password (including while
/// `force_password_reset` is set; completing the change clears the flag).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/force-password-reset",
    operation_id = "user_change_password",
    tag = "user",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let user_model = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let account = oxploy_infra::db::services::auth::find_credentials_account_by_user(
        &state.db,
        &auth.user_id(),
    )
    .await?
    .ok_or(ApiError::Unauthorized)?;

    let password_hash = account.password.clone().ok_or(ApiError::Unauthorized)?;
    let valid = crate::routers::second_factor::check_password(
        &auth.user_id(),
        &body.current_password,
        &password_hash,
    )?;
    if !valid {
        return Err(ApiError::BadRequest("current password is incorrect".into()));
    }
    if user_model.force_password_reset && body.new_password == body.current_password {
        return Err(ApiError::BadRequest(
            "new password must be different from the current password".into(),
        ));
    }

    let new_hash =
        hash_password(&body.new_password).map_err(|e| ApiError::Internal(e.to_string()))?;

    let current_session_id = current_session_id(&state.db, &headers).await?;
    use oxploy_infra::db::entities::{session, user};

    let txn = state.db.begin().await?;
    let mut active: oxploy_infra::db::entities::account::ActiveModel = account.into();
    active.password = Set(Some(new_hash));
    oxploy_infra::db::services::auth::update_credentials_account(&txn, active).await?;

    if user_model.force_password_reset {
        let mut user_active: user::ActiveModel = user_model.into();
        user_active.force_password_reset = Set(false);
        user_active.update(&txn).await?;
    }

    // Privilege-relevant change: revoke every OTHER live session (the
    // current one, identified by the cookie, survives).
    session::Entity::update_many()
        .col_expr(session::Column::IsRevoked, Expr::value(true))
        .filter(session::Column::UserId.eq(&auth.user_id()))
        .filter(session::Column::IsRevoked.eq(false))
        .filter(current_session_id.as_deref().map_or_else(sea_orm::Condition::any, |sid| {
            sea_orm::Condition::all().add(session::Column::Id.ne(sid))
        }))
        .exec(&txn)
        .await?;
    txn.commit().await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "",
        "user.change_password",
        "user",
        Some(&auth.user_id()),
        None,
        None,
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true, "force_password_reset": false})))
}

// ---------------------------------------------------------------------------
// Self-service account deletion with emailed confirmation code (IAM-022)
// ---------------------------------------------------------------------------

/// Lifetime of an emailed account-deletion confirmation code (15 minutes).
const ACCOUNT_DELETE_CODE_TTL_SECS: i64 = 900;

/// Verification table identifier prefix for account-deletion codes.
fn account_delete_identifier(user_id: &str) -> String {
    format!("account-delete:{user_id}")
}

/// Generate a 12-character uppercase hex confirmation code (48 bits of entropy).
fn generate_account_delete_code() -> String {
    use rand::Rng;
    let bytes: [u8; 6] = rand::rng().random();
    let mut code = String::with_capacity(12);
    for b in bytes {
        let _ = write!(code, "{b:02X}");
    }
    code
}

/// Normalize a user-supplied confirmation code for hashing/comparison.
fn normalize_deletion_code(code: &str) -> String {
    code.trim().to_ascii_uppercase()
}

/// One organization blocking a user from deleting their account.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AccountDeletionBlocker {
    pub organization_id: String,
    pub organization_name: String,
    pub reason: String,
}

/// Result of checking whether the current user may delete their account.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AccountDeletionCheckResponse {
    pub can_delete: bool,
    pub blockers: Vec<AccountDeletionBlocker>,
}

/// Request body to confirm self-service account deletion with the emailed code.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ConfirmAccountDeletionRequest {
    #[garde(length(min = 1, max = 128))]
    pub code: String,
}

/// Find every organization where `user_id` is the sole owner.
///
/// A user is blocked from deleting their account while they are the only owner
/// of any organization (either via `organization.owner_id` or a `"owner"`
/// membership row with no other `"owner"` member). Ownership must be
/// transferred or the organization deleted first.
pub(crate) async fn find_account_deletion_blockers(
    db: &impl ConnectionTrait,
    user_id: &str,
) -> Result<Vec<AccountDeletionBlocker>, ApiError> {
    use oxploy_infra::db::entities::{member, organization};
    use std::collections::BTreeMap;

    let mut candidate_orgs: BTreeMap<String, organization::Model> = BTreeMap::new();

    // 1. Organizations where this user is `owner_id`.
    for org in organization::Entity::find()
        .filter(organization::Column::OwnerId.eq(user_id))
        .all(db)
        .await?
    {
        candidate_orgs.insert(org.id.clone(), org);
    }

    // 2. Organizations where this user holds a `"owner"` membership row.
    let owner_memberships = member::Entity::find()
        .filter(member::Column::UserId.eq(user_id))
        .filter(member::Column::Role.eq("owner"))
        .all(db)
        .await?;
    for m in owner_memberships {
        if !candidate_orgs.contains_key(&m.organization_id)
            && let Some(org) = organization::Entity::find_by_id(&m.organization_id).one(db).await?
        {
            candidate_orgs.insert(org.id.clone(), org);
        }
    }

    let mut blockers = Vec::new();
    for (org_id, org) in candidate_orgs {
        let other_owner = member::Entity::find()
            .filter(member::Column::OrganizationId.eq(&org_id))
            .filter(member::Column::Role.eq("owner"))
            .filter(member::Column::UserId.ne(user_id))
            .one(db)
            .await?;

        if other_owner.is_none() {
            blockers.push(AccountDeletionBlocker {
                organization_id: org.id.clone(),
                organization_name: org.name.clone(),
                reason: format!(
                    "Sole owner of organization \"{}\" — transfer ownership or delete the organization first",
                    org.name
                ),
            });
        }
    }

    Ok(blockers)
}

/// Delete a user and all their sessions, tokens, credentials, and memberships
/// inside an open transaction.
///
/// Refuses with `409 Conflict` when the user is still a sole organization
/// owner. If the user is `organization.owner_id` on an organization that has
/// another `"owner"` member, `organization.owner_id` is reassigned to that
/// co-owner first so the `ON DELETE CASCADE` FK does not destroy the
/// organization.
async fn delete_user_account_in_txn(
    txn: &sea_orm::DatabaseTransaction,
    user_id: &str,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::{
        account, api_key, backup, invitation, member, organization, passkey, session, sso_provider,
        two_factor, user, verification,
    };

    let blockers = find_account_deletion_blockers(txn, user_id).await?;
    if !blockers.is_empty() {
        let reasons: Vec<&str> = blockers.iter().map(|b| b.reason.as_str()).collect();
        return Err(ApiError::Conflict(format!(
            "cannot delete account while sole owner: {}",
            reasons.join("; ")
        )));
    }

    // Reassign `organization.owner_id` for any org where a co-owner exists so
    // `organization.owner_id ON DELETE CASCADE` never deletes the org.
    let owned_orgs = organization::Entity::find()
        .filter(organization::Column::OwnerId.eq(user_id))
        .all(txn)
        .await?;
    for org in owned_orgs {
        let co_owner = member::Entity::find()
            .filter(member::Column::OrganizationId.eq(&org.id))
            .filter(member::Column::Role.eq("owner"))
            .filter(member::Column::UserId.ne(user_id))
            .one(txn)
            .await?
            .ok_or_else(|| {
                ApiError::Conflict(format!(
                    "cannot delete account: sole owner of organization \"{}\"",
                    org.name
                ))
            })?;
        let mut active: organization::ActiveModel = org.into();
        active.owner_id = Set(co_owner.user_id);
        active.update(txn).await?;
    }

    // Detach nullable user references on org-owned records before deleting user
    // so `sso_provider.user_id ON DELETE CASCADE` does not wipe org SSO configs.
    sso_provider::Entity::update_many()
        .col_expr(sso_provider::Column::UserId, Expr::value(Option::<String>::None))
        .filter(sso_provider::Column::UserId.eq(user_id))
        .exec(txn)
        .await?;
    backup::Entity::update_many()
        .col_expr(backup::Column::UserId, Expr::value(Option::<String>::None))
        .filter(backup::Column::UserId.eq(user_id))
        .exec(txn)
        .await?;

    // Explicitly purge all sessions, API keys, verification codes, credentials,
    // 2FA secrets, passkeys, invitations sent by this user, and memberships.
    verification::Entity::delete_many()
        .filter(verification::Column::Identifier.eq(account_delete_identifier(user_id)))
        .exec(txn)
        .await?;
    session::Entity::delete_many().filter(session::Column::UserId.eq(user_id)).exec(txn).await?;
    session::Entity::delete_many()
        .filter(session::Column::ImpersonatedBy.eq(user_id))
        .exec(txn)
        .await?;
    api_key::Entity::delete_many()
        .filter(api_key::Column::ReferenceId.eq(user_id))
        .exec(txn)
        .await?;
    two_factor::Entity::delete_many()
        .filter(two_factor::Column::UserId.eq(user_id))
        .exec(txn)
        .await?;
    passkey::Entity::delete_many().filter(passkey::Column::UserId.eq(user_id)).exec(txn).await?;
    account::Entity::delete_many().filter(account::Column::UserId.eq(user_id)).exec(txn).await?;
    member::Entity::delete_many().filter(member::Column::UserId.eq(user_id)).exec(txn).await?;
    invitation::Entity::delete_many()
        .filter(invitation::Column::InviterId.eq(user_id))
        .exec(txn)
        .await?;

    let deleted = user::Entity::delete_by_id(user_id).exec(txn).await?;
    if deleted.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("user {user_id} not found")));
    }

    Ok(())
}

/// Check whether the current user can delete their account (IAM-022).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/users/me/delete-account/check",
    operation_id = "user_check_account_deletion",
    tag = "user",
    responses((status = OK, body = AccountDeletionCheckResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn check_account_deletion(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<AccountDeletionCheckResponse>, ApiError> {
    let blockers = find_account_deletion_blockers(&state.db, &auth.user_id()).await?;
    Ok(Json(AccountDeletionCheckResponse { can_delete: blockers.is_empty(), blockers }))
}

/// Start self-service account deletion by emailing a one-time confirmation code (IAM-022).
///
/// Blocked with `409 Conflict` when the user is the sole owner of any
/// organization. Stores only the SHA-256 hash of the code in `verification`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/users/me/delete-account/request",
    operation_id = "user_request_account_deletion",
    tag = "user",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn request_account_deletion(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user_model = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let blockers = find_account_deletion_blockers(&state.db, &user_model.id).await?;
    if !blockers.is_empty() {
        let reasons: Vec<&str> = blockers.iter().map(|b| b.reason.as_str()).collect();
        return Err(ApiError::Conflict(format!(
            "cannot delete account while sole owner: {}",
            reasons.join("; ")
        )));
    }

    let code = generate_account_delete_code();
    let code_hash = oxploy_auth::hash_token(&code);
    let now = chrono::Utc::now().naive_utc();
    let expires_at =
        now + chrono::TimeDelta::try_seconds(ACCOUNT_DELETE_CODE_TTL_SECS).unwrap_or_default();
    let identifier = account_delete_identifier(&user_model.id);

    use oxploy_infra::db::entities::verification;
    let txn = state.db.begin().await?;
    verification::Entity::delete_many()
        .filter(verification::Column::Identifier.eq(&identifier))
        .exec(&txn)
        .await?;
    verification::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        identifier: Set(identifier),
        value: Set(code_hash),
        expires_at: Set(expires_at),
        created_at: Set(Some(now)),
        updated_at: Set(Some(now)),
    }
    .insert(&txn)
    .await?;
    txn.commit().await?;

    if let Err(e) = send_account_deletion_code_email(&state, &user_model.email, &code).await {
        tracing::warn!(error = %e, "failed to send account deletion confirmation email");
    }

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&user_model.id),
        &user_model.email,
        &user_model.role,
        "user.request_account_deletion",
        "user",
        Some(&user_model.id),
        Some(&user_model.email),
        None,
    )
    .await;

    Ok(Json(serde_json::json!({
        "ok": true,
        "message": "A confirmation code has been sent to your email address.",
        "expires_in_seconds": ACCOUNT_DELETE_CODE_TTL_SECS,
    })))
}

/// Confirm and execute self-service account deletion with the emailed code (IAM-022).
///
/// Verifies the code in constant time, re-checks sole-owner blockers, deletes
/// the user along with every session and API token, and clears the session
/// cookie.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/users/me",
    operation_id = "user_delete_own_account",
    tag = "user",
    request_body = ConfirmAccountDeletionRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_own_account(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<ConfirmAccountDeletionRequest>,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    body.validate()?;
    let user_model = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let identifier = account_delete_identifier(&user_model.id);
    let normalized = normalize_deletion_code(&body.code);

    use oxploy_infra::db::entities::verification;
    let txn = state.db.begin().await?;

    // Check sole-owner blockers before touching verification rows so a sole
    // owner receives a clear 409 Conflict.
    let blockers = find_account_deletion_blockers(&txn, &user_model.id).await?;
    if !blockers.is_empty() {
        let reasons: Vec<&str> = blockers.iter().map(|b| b.reason.as_str()).collect();
        return Err(ApiError::Conflict(format!(
            "cannot delete account while sole owner: {}",
            reasons.join("; ")
        )));
    }

    let ver = verification::Entity::find()
        .filter(verification::Column::Identifier.eq(&identifier))
        .one(&txn)
        .await?
        .ok_or_else(|| ApiError::BadRequest("invalid or expired account deletion code".into()))?;

    let expires_utc =
        time::OffsetDateTime::from_unix_timestamp(ver.expires_at.and_utc().timestamp())
            .map_err(|_| ApiError::BadRequest("invalid or expired account deletion code".into()))?;
    oxploy_auth::verify_token(&ver.value, &normalized, expires_utc)
        .map_err(|_| ApiError::BadRequest("invalid or expired account deletion code".into()))?;

    delete_user_account_in_txn(&txn, &user_model.id).await?;
    txn.commit().await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        None,
        &user_model.email,
        &user_model.role,
        "user.delete_account",
        "user",
        Some(&user_model.id),
        Some(&user_model.email),
        None,
    )
    .await;

    let clear_cookie = oxploy_auth::create_clear_cookie();
    let mut headers = HeaderMap::new();
    headers.insert(
        SET_COOKIE,
        clear_cookie.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );

    Ok((
        headers,
        Json(serde_json::json!({
            "ok": true,
            "deleted_user_id": user_model.id,
        })),
    ))
}

async fn send_account_deletion_code_email(
    state: &AppState,
    to: &str,
    code: &str,
) -> Result<(), String> {
    crate::account_mail::send(
        state,
        crate::account_mail::AccountMail {
            to,
            title: "Confirm Account Deletion",
            body: format!(
                "Use this confirmation code to permanently delete your Oxploy account:\n\n{code}\n\nThis code expires in 15 minutes. If you did not request this, ignore this email."
            ),
            severity: oxploy_notifications::types::Severity::Warn,
            url: None,
            organization_id: None,
        },
    )
    .await
}

/// Resolve the caller's current session id from the cookie (best-effort).
async fn current_session_id(
    db: &sea_orm::DatabaseConnection,
    headers: &HeaderMap,
) -> Result<Option<String>, ApiError> {
    let Some(cookie_header) = headers.get(COOKIE).and_then(|v| v.to_str().ok()) else {
        return Ok(None);
    };
    let Some(token) = oxploy_auth::extract_session_token(cookie_header) else {
        return Ok(None);
    };
    Ok(oxploy_infra::db::services::auth::find_session_by_token(
        db,
        &oxploy_auth::hash_session_token(token),
    )
    .await?
    .map(|s| s.id))
}

// ---------------------------------------------------------------------------
// Session management (auth-org plan task 5)
// ---------------------------------------------------------------------------

/// A live session of the current user.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SessionResponse {
    pub id: String,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub is_current: bool,
    pub impersonated_by: Option<String>,
    pub active_organization_id: Option<String>,
    pub created_at: String,
    pub last_active_at: Option<String>,
    pub expires_at: String,
}

/// List the current user's live sessions (the device manager view).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/users/me/sessions",
    operation_id = "user_list_sessions",
    tag = "user",
    responses((status = OK, body = Vec<SessionResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: AuthUser,
) -> Result<Json<Vec<SessionResponse>>, ApiError> {
    use oxploy_infra::db::entities::session;
    let now = chrono::Utc::now().naive_utc();
    let sessions = session::Entity::find()
        .filter(session::Column::UserId.eq(&auth.user_id()))
        .filter(session::Column::IsRevoked.eq(false))
        .filter(session::Column::ExpiresAt.gt(now))
        .all(&state.db)
        .await?;
    let current = current_session_id(&state.db, &headers).await?;

    Ok(Json(
        sessions
            .into_iter()
            .map(|s| SessionResponse {
                is_current: Some(s.id.clone()) == current,
                id: s.id,
                ip_address: s.ip_address,
                user_agent: s.user_agent,
                impersonated_by: s.impersonated_by,
                active_organization_id: s.active_organization_id,
                created_at: s.created_at.and_utc().to_rfc3339(),
                last_active_at: s.last_active_at.map(|t| t.and_utc().to_rfc3339()),
                expires_at: s.expires_at.and_utc().to_rfc3339(),
            })
            .collect(),
    ))
}

/// Revoke one of the current user's sessions.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/users/me/sessions/{id}",
    operation_id = "user_revoke_session",
    tag = "user",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn revoke_session(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use oxploy_infra::db::entities::session;
    let target = session::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("session {id} not found")))?;
    if target.user_id != auth.user_id() && !auth.is_platform_admin() {
        return Err(ApiError::Forbidden("cannot revoke another user's session".into()));
    }
    oxploy_infra::db::services::auth::revoke_session(&state.db, &target.id).await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "",
        "user.revoke_session",
        "session",
        Some(&target.id),
        None,
        None,
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Template bookmarks (auth-org plan task 11)
// ---------------------------------------------------------------------------

/// List the current user's bookmarked template ids.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/users/me/bookmarks",
    operation_id = "user_list_bookmarks",
    tag = "user",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_bookmarks(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;
    let ids: Vec<String> =
        user.bookmarked_templates.and_then(|j| serde_json::from_value(j).ok()).unwrap_or_default();
    Ok(Json(serde_json::json!({ "template_ids": ids })))
}

/// Toggle a template bookmark; returns the new state.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/users/me/bookmarks/{template_id}",
    operation_id = "user_toggle_bookmark",
    tag = "user",
    params(("template_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn toggle_bookmark(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(template_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if template_id.is_empty() || template_id.len() > 100 {
        return Err(ApiError::BadRequest("template id must be 1-100 characters".into()));
    }
    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;

    let mut ids: Vec<String> = user
        .bookmarked_templates
        .as_ref()
        .and_then(|j| serde_json::from_value(j.clone()).ok())
        .unwrap_or_default();
    let bookmarked = if ids.iter().any(|i| i == &template_id) {
        ids.retain(|i| i != &template_id);
        false
    } else {
        ids.push(template_id);
        true
    };

    use oxploy_infra::db::entities::user;
    let mut active: user::ActiveModel = user.into();
    active.bookmarked_templates = Set(Some(serde_json::Value::Array(
        ids.into_iter().map(serde_json::Value::String).collect(),
    )));
    active.update(&state.db).await?;

    Ok(Json(serde_json::json!({"bookmarked": bookmarked})))
}

/// Get the resolved permission map for the currently authenticated user.
///
/// Returns the full `"resource_type:action" -> bool` map derived from the
/// user's role, merged with the granular member-permission flags of the
/// user's default-organization membership (auth-org task 6: the resolver
/// reads `member.can_*` / `accessed_*`).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/users/me/permissions",
    operation_id = "user_get_permissions",
    tag = "user",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_permissions(
    State(state): State<AppState>,
    auth: crate::extractors::AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let role = auth.member_role().to_string();
    let resolver = resolve_permissions(&role, &[]);
    let mut map =
        serde_json::to_value(resolver.to_map()).map_err(|e| ApiError::Internal(e.to_string()))?;

    let org_id = auth.resolve_organization_id(&state.db).await;
    if let Some(member_row) = membership(&state.db, &org_id, &auth.user_id()).await? {
        let obj = map.as_object_mut().ok_or_else(|| ApiError::Internal("permission map".into()))?;
        obj.insert("canCreateProjects".into(), member_row.can_create_projects.into());
        obj.insert("canAccessToSshKeys".into(), member_row.can_access_to_ssh_keys.into());
        obj.insert("canCreateServices".into(), member_row.can_create_services.into());
        obj.insert("canDeleteProjects".into(), member_row.can_delete_projects.into());
        obj.insert("canDeleteServices".into(), member_row.can_delete_services.into());
        obj.insert("canAccessToDocker".into(), member_row.can_access_to_docker.into());
        obj.insert("canAccessToApi".into(), member_row.can_access_to_api.into());
        obj.insert("canAccessToGitProviders".into(), member_row.can_access_to_git_providers.into());
        obj.insert("canAccessToTraefikFiles".into(), member_row.can_access_to_traefik_files.into());
        obj.insert("canDeleteEnvironments".into(), member_row.can_delete_environments.into());
        obj.insert("canCreateEnvironments".into(), member_row.can_create_environments.into());
        obj.insert(
            "accessedServers".into(),
            member_row.accessed_servers.clone().unwrap_or(serde_json::Value::Null),
        );
        obj.insert(
            "accessedGitProviders".into(),
            member_row.accessed_git_providers.unwrap_or(serde_json::Value::Null),
        );
    }

    Ok(Json(map))
}

/// Find the user's membership row in an organization.
async fn membership(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    user_id: &str,
) -> Result<Option<oxploy_infra::db::entities::member::Model>, ApiError> {
    use oxploy_infra::db::entities::member;
    Ok(member::Entity::find()
        .filter(member::Column::OrganizationId.eq(org_id))
        .filter(member::Column::UserId.eq(user_id))
        .one(db)
        .await?)
}

#[cfg(test)]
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
            force_password_reset: false,
            created_at: "2025-06-15T10:00:00Z".into(),
            is_impersonated: false,
            mfa_enrollment_required: false,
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
            force_password_reset: false,
            created_at: "2025-01-01T00:00:00Z".into(),
            is_impersonated: false,
            mfa_enrollment_required: false,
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
            first_name: Some(String::new()),
            last_name: Some(String::new()),
            avatar_url: Some(String::new()),
            two_factor_enabled: false,
            force_password_reset: false,
            created_at: "2025-03-01T00:00:00Z".into(),
            is_impersonated: false,
            mfa_enrollment_required: false,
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
            email: String::new(),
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
    fn test_create_user_request_deserialize_extra_fields_rejected() {
        let raw = r#"{"email":"u@e.com","password":"longpassword","is_admin":true}"#;
        assert!(serde_json::from_str::<CreateUserRequest>(raw).is_err());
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
            email: Some(String::new()),
            first_name: None,
            last_name: None,
            password: None,
            force_password_reset: None,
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
            force_password_reset: None,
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
            force_password_reset: None,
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
            force_password_reset: None,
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
            force_password_reset: None,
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
            force_password_reset: None,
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
            force_password_reset: None,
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
            UpdateProfileRequest { first_name: None, last_name: None, email: Some(String::new()) };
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
            current_password: String::new(),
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
    fn test_change_password_request_deserialize_extra_fields_rejected() {
        // Since P14.S03 request bodies carry `#[serde(deny_unknown_fields)]`,
        // so an unknown field (here `confirm_password`) is a deserialization
        // error, which the handler's `Json` extractor answers 422.
        let raw = r#"{"current_password":"old","new_password":"newlongpass","confirm_password":"newlongpass"}"#;
        let result: Result<ChangePasswordRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }
}
