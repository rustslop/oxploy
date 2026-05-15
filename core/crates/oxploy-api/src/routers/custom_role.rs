//! Custom role management endpoints.
//!
//! Maps to: dokploy/packages/server/src/routes/custom-role.ts
//!
//! Provides CRUD operations for organization-level custom roles with
//! granular RBAC permissions. Custom roles allow admins to define
//! permission sets beyond the built-in Owner/Admin/Member roles.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::Json;
use axum::extract::{Path, Query, State};
use garde::Validate;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::core as db_core;
use tracing::instrument;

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

/// Role permissions response.
#[derive(Debug, Clone, Serialize)]
pub struct RolePermissionsResponse {
    /// Unique role identifier.
    pub id: String,
    /// Granted permissions in `"resource_type:action"` format.
    pub permissions: Vec<String>,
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

/// Request body for creating a new custom role.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateRoleRequest {
    /// Role name (1–255 characters, required for creation).
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// Optional description (max 500 characters).
    #[garde(length(max = 500))]
    pub description: Option<String>,
    /// Permissions in `"resource_type:action"` format.
    /// Each string must match `<resource>:<action>` where both halves
    /// are valid [`ResourceType`] and [`Action`] values.
    #[garde(length(max = 500))]
    pub permissions: Vec<String>,
}

/// Request body for updating an existing custom role.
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
    /// Pass `null` to leave unchanged, or an empty array to clear.
    #[garde(skip)]
    #[serde(default, deserialize_with = "deserialize_optional_vec")]
    pub permissions: Option<Option<Vec<String>>>,
}

/// Request body for updating role permissions.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdatePermissionsRequest {
    /// Permissions in `"resource_type:action"` format.
    #[garde(length(max = 500))]
    pub permissions: Vec<String>,
}

/// Deserialize `null`, missing, or array to `Option<Option<Vec<String>>>`.
///
/// - JSON `null` or missing field -> `None` (don't change)
/// - JSON `[]` or `["a:b"]` -> `Some(Some(vec))` (set to value)
fn deserialize_optional_vec<'de, D, T>(deserializer: D) -> Result<Option<Option<Vec<T>>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    use serde::de;

    struct OptionalVecVisitor<T>(std::marker::PhantomData<T>);

    impl<'de, T: serde::Deserialize<'de>> de::Visitor<'de> for OptionalVecVisitor<T> {
        type Value = Option<Option<Vec<T>>>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("null, or an array of strings")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D: de::Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            Vec::<T>::deserialize(deserializer).map(|v| Some(Some(v)))
        }
    }

    deserializer.deserialize_any(OptionalVecVisitor(std::marker::PhantomData))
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
                fields: [(
                    "permissions".to_owned(),
                    vec![format!("unknown resource type: \"{resource_str}\"")],
                )]
                .into_iter()
                .collect(),
            });
        }

        if Action::from_str(action_str).is_err() {
            return Err(ApiError::Validation {
                fields: [(
                    "permissions".to_owned(),
                    vec![format!("unknown action: \"{action_str}\"")],
                )]
                .into_iter()
                .collect(),
            });
        }
    }
    Ok(())
}

/// Convert a DB custom_role model into an API response, including member count.
async fn model_to_response(
    db: &sea_orm::DatabaseConnection,
    model: &oxploy_infra::db::entities::custom_role::Model,
) -> Result<CustomRoleResponse, ApiError> {
    let permissions: Vec<String> =
        serde_json::from_value(model.permissions.clone()).unwrap_or_default();

    let member_count = db_core::count_members_by_role(db, &model.id).await.unwrap_or(0) as usize;

    Ok(CustomRoleResponse {
        id: model.id.clone(),
        name: model.name.clone(),
        description: model.description.clone(),
        permissions,
        member_count,
        created_at: model.created_at.and_utc().to_rfc3339(),
    })
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// List all custom roles with member counts.
///
/// `GET /api/v1/custom-roles`
#[instrument(skip_all)]
pub async fn list_roles(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<CustomRoleResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    let all_roles = db_core::find_all_custom_roles(&state.db).await?;
    let total = all_roles.len();

    let mut items = Vec::new();
    for role in &all_roles {
        items.push(model_to_response(&state.db, role).await?);
    }

    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Create a new custom role. Admin only.
///
/// `POST /api/v1/custom-roles`
#[instrument(skip_all)]
pub async fn create_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRoleRequest>,
) -> Result<Json<CustomRoleResponse>, ApiError> {
    auth.require_admin()?;
    body.validate()?;
    validate_permissions(&body.permissions)?;

    let org_id = auth.resolve_organization_id(&state.db).await;
    let role = db_core::create_custom_role(
        &state.db,
        body.name,
        body.description,
        body.permissions,
        org_id,
    )
    .await?;

    let response = model_to_response(&state.db, &role).await?;
    Ok(Json(response))
}

/// Update an existing custom role (name and/or permissions).
///
/// `PATCH /api/v1/custom-roles/{id}`
#[instrument(skip_all)]
pub async fn update_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpsertRoleRequest>,
) -> Result<Json<CustomRoleResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Member)?;
    body.validate()?;

    // Validate permissions if provided
    if let Some(Some(ref perms)) = body.permissions {
        validate_permissions(perms)?;
    }

    let role = db_core::update_custom_role(
        &state.db,
        &id,
        body.name,
        body.description,
        body.permissions.flatten(),
    )
    .await
    .map_err(|e| {
        if matches!(e, sea_orm::DbErr::RecordNotFound(_)) {
            ApiError::NotFound(format!("custom role {id} not found"))
        } else {
            ApiError::from(e)
        }
    })?;

    let response = model_to_response(&state.db, &role).await?;
    Ok(Json(response))
}

/// Delete a custom role. Must have no assigned members. Admin only.
///
/// `DELETE /api/v1/custom-roles/{id}`
#[instrument(skip_all)]
pub async fn delete_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    // Verify the role exists
    db_core::find_custom_role_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("custom role {id} not found")))?;

    // Verify no members are assigned to this role before deletion.
    let member_count = db_core::count_members_by_role(&state.db, &id).await?;
    if member_count > 0 {
        return Err(ApiError::Conflict(format!(
            "cannot delete role {id}: {member_count} member(s) are still assigned"
        )));
    }

    db_core::delete_custom_role(&state.db, &id).await?;

    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Get members assigned to a specific role.
///
/// `GET /api/v1/custom-roles/{id}/members`
#[instrument(skip_all)]
pub async fn members_by_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<MemberSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    // Verify the role exists
    db_core::find_custom_role_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("custom role {id} not found")))?;

    let members = db_core::find_members_by_role(&state.db, &id).await?;

    let mut summaries = Vec::new();
    for member in &members {
        // Look up the user to get email and display name
        let user =
            match oxploy_infra::db::services::auth::find_user_by_id(&state.db, &member.user_id)
                .await?
            {
                Some(u) => u,
                None => continue,
            };

        summaries.push(MemberSummary {
            id: member.id.clone(),
            user_id: member.user_id.clone(),
            email: user.email,
            display_name: None,
        });
    }

    Ok(Json(summaries))
}

/// Get the permissions for a specific custom role.
///
/// `GET /api/v1/custom-roles/{id}/permissions`
#[instrument(skip_all)]
pub async fn get_role_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RolePermissionsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    let role = db_core::find_custom_role_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("custom role {id} not found")))?;

    let permissions: Vec<String> = serde_json::from_value(role.permissions).unwrap_or_default();

    Ok(Json(RolePermissionsResponse { id: role.id, permissions }))
}

/// Update the permissions for a specific custom role.
///
/// `PUT /api/v1/custom-roles/{id}/permissions`
#[instrument(skip_all)]
pub async fn update_role_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePermissionsRequest>,
) -> Result<Json<RolePermissionsResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Member)?;
    body.validate()?;
    validate_permissions(&body.permissions)?;

    let role =
        db_core::update_custom_role(&state.db, &id, None, None, Some(body.permissions.clone()))
            .await
            .map_err(|e| {
                if matches!(e, sea_orm::DbErr::RecordNotFound(_)) {
                    ApiError::NotFound(format!("custom role {id} not found"))
                } else {
                    ApiError::from(e)
                }
            })?;

    Ok(Json(RolePermissionsResponse { id: role.id, permissions: body.permissions }))
}

/// Return available permission resources and actions (RBAC matrix metadata).
///
/// `GET /api/v1/custom-roles/statements`
#[instrument(skip_all)]
pub async fn get_statements(
    auth: AuthUser,
) -> Result<Json<PermissionStatementsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    let resource_types: Vec<String> = ResourceType::all().iter().map(|rt| rt.to_string()).collect();

    let actions: Vec<String> = Action::all().iter().map(|a| a.to_string()).collect();

    Ok(Json(PermissionStatementsResponse { resource_types, actions }))
}
