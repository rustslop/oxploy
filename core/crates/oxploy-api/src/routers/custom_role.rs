//! Custom role management endpoints.
//!
//! Maps to: dokploy/packages/server/src/routes/custom-role.ts
//!
//! Provides CRUD operations for organization-level custom roles with
//! granular RBAC permissions. Custom roles allow admins to define
//! permission sets beyond the built-in Owner/Admin/Member roles.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::extract::{Path, Query, State};
use axum::Json;
use garde::Validate;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// Custom role returned by list/get endpoints.
#[derive(Debug, Clone, Serialize)]
pub struct CustomRoleResponse {
    /// Unique role identifier.
    pub id: String,
    /// Human-readable role name.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
    /// Granted permissions in `"resource_type:action"` format.
    pub permissions: Vec<String>,
    /// Number of members currently assigned this role.
    pub member_count: usize,
    /// ISO 8601 creation timestamp.
    pub created_at: String,
}

/// Member summary returned by `members_by_role`.
#[derive(Debug, Clone, Serialize)]
pub struct MemberSummary {
    /// Unique member identifier.
    pub id: String,
    /// Associated user ID.
    pub user_id: String,
    /// User email address.
    pub email: String,
    /// User display name.
    pub display_name: Option<String>,
}

/// Available permission metadata returned by `get_statements`.
#[derive(Debug, Serialize)]
pub struct PermissionStatementsResponse {
    /// All resource types that permissions can target.
    pub resource_types: Vec<String>,
    /// All actions that can be performed on resources.
    pub actions: Vec<String>,
}

// ---------------------------------------------------------------------------
// Request types
// ---------------------------------------------------------------------------

/// Request body for creating or updating a custom role.
#[derive(Debug, Deserialize, Validate)]
pub struct UpsertRoleRequest {
    /// Role name (1–255 characters).
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    /// Optional description (max 500 characters).
    #[garde(length(max = 500))]
    pub description: Option<String>,
    /// Permissions in `"resource_type:action"` format.
    /// Each string must match `<resource>:<action>` where both halves
    /// are valid [`ResourceType`] and [`Action`] values.
    #[garde(length(max = 500))]
    pub permissions: Option<Vec<String>>,
}

/// Request body specifically for role creation (name is required).
#[derive(Debug, Deserialize, Validate)]
pub struct CreateRoleRequest {
    /// Role name (1–255 characters, required for creation).
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// Optional description.
    #[garde(length(max = 500))]
    pub description: Option<String>,
    /// Permissions in `"resource_type:action"` format.
    #[garde(length(max = 500))]
    pub permissions: Vec<String>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Validate that every permission string in the list matches the
/// `"resource_type:action"` format with known values.
fn validate_permissions(permissions: &[String]) -> Result<(), ApiError> {
    use oxploy_domain::permissions::{Action, ResourceType};
    use std::str::FromStr;

    for perm_str in permissions {
        let (resource_str, action_str) = perm_str
            .split_once(':')
            .ok_or_else(|| {
                ApiError::Validation {
                    fields: [
                        ("permissions".to_owned(), vec![format!(
                            "invalid permission format: \"{perm_str}\", expected \"resource_type:action\""
                        )])].into_iter().collect(),
                }
            })?;

        if ResourceType::from_str(resource_str).is_err() {
            return Err(ApiError::Validation {
                fields: [
                    ("permissions".to_owned(), vec![format!(
                        "unknown resource type: \"{resource_str}\""
                    )])].into_iter().collect(),
            });
        }

        if Action::from_str(action_str).is_err() {
            return Err(ApiError::Validation {
                fields: [
                    ("permissions".to_owned(), vec![format!(
                        "unknown action: \"{action_str}\""
                    )])].into_iter().collect(),
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// List all custom roles with member counts.
///
/// `GET /api/v1/custom-roles`
pub async fn list_roles(
    auth: AuthUser,
    State(_state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<CustomRoleResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    // TODO: Replace stub with DB query once custom_role entity is implemented.
    // let result = oxploy_infra::db::services::infra::paginate::<
    //     oxploy_infra::db::entities::custom_role::Entity,
    // >(&state.db, params.page as u64, params.limit()).await?;
    let items: Vec<CustomRoleResponse> = Vec::new();
    Ok(Json(PaginatedResponse::new(items, &params, 0)))
}

/// Create a new custom role. Admin only.
///
/// `POST /api/v1/custom-roles`
pub async fn create_role(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<CreateRoleRequest>,
) -> Result<Json<CustomRoleResponse>, ApiError> {
    auth.require_admin()?;
    body.validate()?;
    validate_permissions(&body.permissions)?;

    // TODO: Replace stub with DB insert once custom_role entity is implemented.
    // let role = oxploy_infra::db::services::core::create_custom_role(
    //     &state.db, &body.name, body.description.as_deref(), &body.permissions,
    // ).await?;
    let role = CustomRoleResponse {
        id: ulid::Ulid::new().to_string(),
        name: body.name,
        description: body.description,
        permissions: body.permissions,
        member_count: 0,
        created_at: chrono::Utc::now().to_rfc3339(),
    };
    Ok(Json(role))
}

/// Update an existing custom role (name and/or permissions).
///
/// `PATCH /api/v1/custom-roles/{id}`
pub async fn update_role(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpsertRoleRequest>,
) -> Result<Json<CustomRoleResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Member)?;
    body.validate()?;

    if let Some(ref perms) = body.permissions {
        validate_permissions(perms)?;
    }

    // TODO: Replace stub with DB update once custom_role entity is implemented.
    // let existing = oxploy_infra::db::services::core::find_custom_role_by_id(&state.db, &id)
    //     .await?
    //     .ok_or_else(|| ApiError::NotFound(format!("custom role {id} not found")))?;
    // let role = oxploy_infra::db::services::core::update_custom_role(
    //     &state.db, &id, body.name, body.description, body.permissions,
    // ).await?;

    let role = CustomRoleResponse {
        id: id.clone(),
        name: body.name.unwrap_or_default(),
        description: body.description,
        permissions: body.permissions.unwrap_or_default(),
        member_count: 0,
        created_at: chrono::Utc::now().to_rfc3339(),
    };
    Ok(Json(role))
}

/// Delete a custom role. Must have no assigned members. Admin only.
///
/// `DELETE /api/v1/custom-roles/{id}`
pub async fn delete_role(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    // TODO: Replace stub with DB delete once custom_role entity is implemented.
    // Verify no members are assigned to this role before deletion.
    // let member_count = oxploy_infra::db::services::core::count_members_by_role(&state.db, &id)
    //     .await?;
    // if member_count > 0 {
    //     return Err(ApiError::Conflict(format!(
    //         "cannot delete role {id}: {member_count} member(s) are still assigned"
    //     )));
    // }
    // oxploy_infra::db::services::core::delete_custom_role(&state.db, &id).await?;

    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Get members assigned to a specific role.
///
/// `GET /api/v1/custom-roles/{id}/members`
pub async fn members_by_role(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(_id): Path<String>,
) -> Result<Json<Vec<MemberSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    // TODO: Replace stub with DB query once custom_role entity is implemented.
    // let members = oxploy_infra::db::services::core::find_members_by_role(&state.db, &id)
    //     .await?;
    let members: Vec<MemberSummary> = Vec::new();
    Ok(Json(members))
}

/// Return available permission resources and actions (RBAC matrix metadata).
///
/// `GET /api/v1/custom-roles/statements`
pub async fn get_statements(
    auth: AuthUser,
) -> Result<Json<PermissionStatementsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    let resource_types: Vec<String> = ResourceType::all()
        .iter()
        .map(|rt| rt.to_string())
        .collect();

    let actions: Vec<String> = Action::all()
        .iter()
        .map(|a| a.to_string())
        .collect();

    Ok(Json(PermissionStatementsResponse {
        resource_types,
        actions,
    }))
}
