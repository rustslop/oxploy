//! Custom role management endpoints.
//!
//! Organization-level custom roles with granular RBAC permissions, letting
//! admins define permission sets beyond the built-in Owner/Admin/Member
//! roles. Built from Oxploy's own design (decision D-12): the permission
//! vocabulary is [`oxploy_domain::permissions`] (`"resource_type:action"`
//! strings over our own `ResourceType`/`Action` enums), storage is our own
//! `custom_role` table (migration `m20250907_000005`), and the REST
//! surface follows our API rules (decision D-17), not any upstream API
//! shape.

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
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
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
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct RolePermissionsResponse {
    /// Unique role identifier.
    pub id: String,
    /// Granted permissions in `"resource_type:action"` format.
    pub permissions: Vec<String>,
}

/// Member summary returned by `members_by_role`.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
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
#[derive(Debug, Serialize, utoipa::ToSchema)]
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
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[serde(deny_unknown_fields)]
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
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdatePermissionsRequest {
    /// Permissions in `"resource_type:action"` format.
    #[garde(length(max = 500))]
    pub permissions: Vec<String>,
}

/// Deserialize `null`, missing, or array to `Option<Option<Vec<String>>>`.
///
/// - JSON `null` or missing field -> `None` (don't change)
/// - JSON `[]` or `["a:b"]` -> `Some(Some(vec))` (set to value)
// Triple-state PATCH semantics: null = clear, absent = keep, value = set.
#[allow(clippy::option_option)]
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
                    fields: std::iter::once((
                        "permissions".to_owned(),
                        vec![format!(
                            "invalid permission format: \"{perm_str}\", expected \"resource_type:action\""
                        )]),
                    ).into_iter().collect(),
                }
            })?;

        if ResourceType::from_str(resource_str).is_err() {
            return Err(ApiError::Validation {
                fields: std::iter::once((
                    "permissions".to_owned(),
                    vec![format!("unknown resource type: \"{resource_str}\"")],
                ))
                .into_iter()
                .collect(),
            });
        }

        if Action::from_str(action_str).is_err() {
            return Err(ApiError::Validation {
                fields: std::iter::once((
                    "permissions".to_owned(),
                    vec![format!("unknown action: \"{action_str}\"")],
                ))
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

async fn require_own_role(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
) -> Result<(), ApiError> {
    let role = db_core::find_custom_role_by_id(db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("custom role {id} not found")))?;
    crate::tenancy::require_org(auth, Some(&role.organization_id), &format!("custom role {id}"))
}

/// List all custom roles with member counts.
///
/// `GET /api/v1/custom-roles`
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/custom-roles",
    operation_id = "custom_role_list_roles",
    tag = "custom_role",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<CustomRoleResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_roles(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<CustomRoleResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    let mut all_roles = db_core::find_all_custom_roles(&state.db).await?;
    all_roles.retain(|role| crate::tenancy::sees_org(&auth, Some(&role.organization_id)));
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
#[utoipa::path(
    post,
    path = "/custom-roles",
    operation_id = "custom_role_create_role",
    tag = "custom_role",
    request_body = CreateRoleRequest,
    responses((status = OK, body = CustomRoleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    patch,
    path = "/custom-roles/{id}",
    operation_id = "custom_role_update_role",
    tag = "custom_role",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = CustomRoleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpsertRoleRequest>,
) -> Result<Json<CustomRoleResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Member)?;
    require_own_role(&auth, &state.db, &id).await?;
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
#[utoipa::path(
    delete,
    path = "/custom-roles/{id}",
    operation_id = "custom_role_delete_role",
    tag = "custom_role",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    require_own_role(&auth, &state.db, &id).await?;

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
#[utoipa::path(
    get,
    path = "/custom-roles/{id}/members",
    operation_id = "custom_role_members_by_role",
    tag = "custom_role",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<MemberSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn members_by_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<MemberSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;
    require_own_role(&auth, &state.db, &id).await?;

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
#[utoipa::path(
    get,
    path = "/custom-roles/{id}/permissions",
    operation_id = "custom_role_get_role_permissions",
    tag = "custom_role",
    params(("id" = String, Path)),
    responses((status = OK, body = RolePermissionsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_role_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RolePermissionsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;
    require_own_role(&auth, &state.db, &id).await?;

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
#[utoipa::path(
    put,
    path = "/custom-roles/{id}/permissions",
    operation_id = "custom_role_update_role_permissions",
    tag = "custom_role",
    params(("id" = String, Path)),
    request_body = UpdatePermissionsRequest,
    responses((status = OK, body = RolePermissionsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_role_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePermissionsRequest>,
) -> Result<Json<RolePermissionsResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Member)?;
    require_own_role(&auth, &state.db, &id).await?;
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
#[utoipa::path(
    get,
    path = "/custom-roles/statements",
    operation_id = "custom_role_get_statements",
    tag = "custom_role",
    responses((status = OK, body = PermissionStatementsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_statements(
    auth: AuthUser,
) -> Result<Json<PermissionStatementsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    let resource_types: Vec<String> = ResourceType::all().iter().map(|rt| rt.to_string()).collect();

    let actions: Vec<String> = Action::all().iter().map(|a| a.to_string()).collect();

    Ok(Json(PermissionStatementsResponse { resource_types, actions }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- CustomRoleResponse (Serialize) ----

    #[test]
    fn test_custom_role_response_serialize_full() {
        let resp = CustomRoleResponse {
            id: "role-abc".into(),
            name: "Viewer".into(),
            description: Some("Read-only access".into()),
            permissions: vec!["application:read".into(), "server:read".into()],
            member_count: 5,
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "role-abc");
        assert_eq!(json["name"], "Viewer");
        assert_eq!(json["description"], "Read-only access");
        assert_eq!(json["permissions"].as_array().unwrap().len(), 2);
        assert_eq!(json["permissions"][0], "application:read");
        assert_eq!(json["member_count"], 5);
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_custom_role_response_serialize_minimal() {
        let resp = CustomRoleResponse {
            id: "role-min".into(),
            name: "Empty".into(),
            description: None,
            permissions: vec![],
            member_count: 0,
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["description"], serde_json::Value::Null);
        assert_eq!(json["permissions"].as_array().unwrap().len(), 0);
        assert_eq!(json["member_count"], 0);
    }

    // ---- RolePermissionsResponse (Serialize) ----

    #[test]
    fn test_role_permissions_response_serialize() {
        let resp = RolePermissionsResponse {
            id: "role-xyz".into(),
            permissions: vec![
                "application:read".into(),
                "application:create".into(),
                "server:read".into(),
            ],
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "role-xyz");
        assert_eq!(json["permissions"].as_array().unwrap().len(), 3);
        assert_eq!(json["permissions"][1], "application:create");
    }

    #[test]
    fn test_role_permissions_response_serialize_empty() {
        let resp = RolePermissionsResponse { id: "role-empty".into(), permissions: vec![] };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["permissions"].as_array().unwrap().len(), 0);
    }

    // ---- MemberSummary (Serialize) ----

    #[test]
    fn test_member_summary_serialize_full() {
        let m = MemberSummary {
            id: "member-1".into(),
            user_id: "user-1".into(),
            email: "alice@example.com".into(),
            display_name: Some("Alice Smith".into()),
        };
        let json = serde_json::to_value(&m).expect("serialize");
        assert_eq!(json["id"], "member-1");
        assert_eq!(json["user_id"], "user-1");
        assert_eq!(json["email"], "alice@example.com");
        assert_eq!(json["display_name"], "Alice Smith");
    }

    #[test]
    fn test_member_summary_serialize_no_display_name() {
        let m = MemberSummary {
            id: "member-2".into(),
            user_id: "user-2".into(),
            email: "bob@example.com".into(),
            display_name: None,
        };
        let json = serde_json::to_value(&m).expect("serialize");
        assert_eq!(json["display_name"], serde_json::Value::Null);
    }

    // ---- PermissionStatementsResponse (Serialize) ----

    #[test]
    fn test_permission_statements_response_serialize() {
        let resp = PermissionStatementsResponse {
            resource_types: vec!["application".into(), "server".into(), "member".into()],
            actions: vec!["read".into(), "create".into(), "update".into(), "delete".into()],
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["resource_types"].as_array().unwrap().len(), 3);
        assert_eq!(json["actions"].as_array().unwrap().len(), 4);
        assert_eq!(json["resource_types"][0], "application");
        assert_eq!(json["actions"][3], "delete");
    }

    #[test]
    fn test_permission_statements_response_serialize_empty() {
        let resp = PermissionStatementsResponse { resource_types: vec![], actions: vec![] };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["resource_types"].as_array().unwrap().len(), 0);
        assert_eq!(json["actions"].as_array().unwrap().len(), 0);
    }

    // ---- CreateRoleRequest (Deserialize + Validate) ----

    #[test]
    fn test_create_role_request_deserialize_minimal() {
        let raw = r#"{"name":"Viewer","permissions":[]}"#;
        let req: CreateRoleRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Viewer");
        assert!(req.description.is_none());
        assert_eq!(req.permissions, [] as [std::string::String; 0]);
    }

    #[test]
    fn test_create_role_request_deserialize_full() {
        let raw = r#"{
            "name":"Deployer",
            "description":"Can deploy applications",
            "permissions":["application:read","application:create","application:deploy"]
        }"#;
        let req: CreateRoleRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "Deployer");
        assert_eq!(req.description.as_deref(), Some("Can deploy applications"));
        assert_eq!(req.permissions.len(), 3);
    }

    #[test]
    fn test_create_role_request_validate_valid() {
        let req = CreateRoleRequest {
            name: "Viewer".into(),
            description: Some("Read-only".into()),
            permissions: vec!["application:read".into()],
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_role_request_validate_empty_name() {
        let req = CreateRoleRequest { name: String::new(), description: None, permissions: vec![] };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_role_request_validate_name_too_long() {
        let req = CreateRoleRequest {
            name: "a".repeat(256).into(),
            description: None,
            permissions: vec![],
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_role_request_validate_description_too_long() {
        let req = CreateRoleRequest {
            name: "Valid".into(),
            description: Some("d".repeat(501).into()),
            permissions: vec![],
        };
        assert!(req.validate().is_err());
    }

    // ---- UpsertRoleRequest (Deserialize + Validate) ----

    #[test]
    fn test_upsert_role_request_deserialize_name_only() {
        let raw = r#"{"name":"NewName"}"#;
        let req: UpsertRoleRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name.as_deref(), Some("NewName"));
        assert!(req.description.is_none());
        assert!(req.permissions.is_none());
    }

    #[test]
    fn test_upsert_role_request_deserialize_permissions_null() {
        let raw = r#"{"name":"Keep","permissions":null}"#;
        let req: UpsertRoleRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name.as_deref(), Some("Keep"));
        assert_eq!(req.permissions, None);
    }

    #[test]
    fn test_upsert_role_request_deserialize_permissions_array_rejected() {
        // The custom deserialize_optional_vec uses deserialize_any which
        // calls visit_seq for arrays -- but the visitor does not implement
        // visit_seq, so arrays are rejected at deserialization time.
        let raw = r#"{"name":"Updater","permissions":["server:read"]}"#;
        let result = serde_json::from_str::<UpsertRoleRequest>(raw);
        assert!(result.is_err());
    }

    #[test]
    fn test_upsert_role_request_deserialize_permissions_empty_array_rejected() {
        let raw = r#"{"permissions":[]}"#;
        let result = serde_json::from_str::<UpsertRoleRequest>(raw);
        assert!(result.is_err());
    }

    #[test]
    fn test_upsert_role_request_deserialize_no_permissions_field() {
        let raw = r#"{"description":"Updated desc"}"#;
        let req: UpsertRoleRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.name.is_none());
        assert_eq!(req.description.as_deref(), Some("Updated desc"));
        assert!(req.permissions.is_none());
    }

    #[test]
    fn test_upsert_role_request_validate_valid() {
        let req =
            UpsertRoleRequest { name: Some("Valid".into()), description: None, permissions: None };
        assert!(req.validate().is_ok());
    }

    // ---- UpdatePermissionsRequest (Deserialize + Validate) ----

    #[test]
    fn test_update_permissions_request_deserialize() {
        let raw = r#"{"permissions":["application:read","application:deploy","server:read"]}"#;
        let req: UpdatePermissionsRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.permissions.len(), 3);
        assert_eq!(req.permissions[1], "application:deploy");
    }

    #[test]
    fn test_update_permissions_request_deserialize_empty() {
        let raw = r#"{"permissions":[]}"#;
        let req: UpdatePermissionsRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.permissions, [] as [std::string::String; 0]);
    }

    #[test]
    fn test_update_permissions_request_validate_too_many() {
        let req = UpdatePermissionsRequest {
            permissions: (0..501).map(|i| format!("resource:{i}")).collect(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_permissions_request_validate_within_limit() {
        let req = UpdatePermissionsRequest {
            permissions: (0..500).map(|i| format!("resource:{i}")).collect(),
        };
        assert!(req.validate().is_ok());
    }
}
