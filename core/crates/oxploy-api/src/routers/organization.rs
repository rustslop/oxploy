//! Organization management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize)]
pub struct OrganizationResponse {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
    pub logo: Option<String>,
    pub owner_id: String,
}

impl From<oxploy_infra::db::entities::organization::Model> for OrganizationResponse {
    fn from(m: oxploy_infra::db::entities::organization::Model) -> Self {
        Self { id: m.id, name: m.name, slug: m.slug, logo: m.logo, owner_id: m.owner_id }
    }
}

#[derive(Debug, Deserialize, Validate)]
pub struct CreateOrganizationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(skip)]
    pub owner_id: String,
}

#[instrument(skip_all)]
pub async fn create_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateOrganizationRequest>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Organization)?;
    body.validate()?;
    let org =
        oxploy_infra::db::services::core::create_organization(&state.db, body.name, body.owner_id)
            .await?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[instrument(skip_all)]
pub async fn get_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    let org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[derive(Debug, Deserialize, Validate)]
pub struct UpdateOrganizationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 255))]
    pub slug: Option<String>,
}

#[instrument(skip_all)]
pub async fn update_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateOrganizationRequest>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Organization)?;
    body.validate()?;
    let org =
        oxploy_infra::db::services::core::update_organization(&state.db, &id, body.name, body.slug)
            .await?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[instrument(skip_all)]
pub async fn list_organizations(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<OrganizationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::organization::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<OrganizationResponse> =
        result.data.into_iter().map(OrganizationResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Delete an organization by ID.
#[instrument(skip_all)]
pub async fn delete_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Organization)?;

    use oxploy_infra::db::entities::organization::Entity;
    use sea_orm::{EntityTrait, ModelTrait};

    let org = Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    org.delete(&state.db).await?;
    tracing::info!(organization_id = %id, "organization deleted");
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Set an organization as the default for the current user.
#[instrument(skip_all)]
pub async fn set_default_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Organization)?;

    let org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    // Mark this organization's membership as the user's default.
    use oxploy_infra::db::entities::member::{ActiveModel, Column, Entity};
    use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

    let member = Entity::find()
        .filter(Column::UserId.eq(auth.user_id()))
        .filter(Column::OrganizationId.eq(&id))
        .one(&state.db)
        .await?
        .ok_or_else(|| {
            ApiError::NotFound(format!("membership for user in organization {id} not found"))
        })?;

    // Unset default on all memberships for this user, then set on the target.
    Entity::update_many()
        .col_expr(Column::IsDefault, sea_orm::sea_query::Expr::value(false))
        .filter(Column::UserId.eq(auth.user_id()))
        .exec(&state.db)
        .await?;

    let mut active: ActiveModel = member.into();
    active.is_default = Set(true);
    active.update(&state.db).await?;

    tracing::info!(
        user_id = %auth.user_id(),
        organization_id = %id,
        "default organization set"
    );

    Ok(Json(OrganizationResponse::from(org)))
}

// ---------------------------------------------------------------------------
// Invitation and member management endpoints
// ---------------------------------------------------------------------------

/// Request body for inviting a member to an organization.
#[derive(Debug, Deserialize, Validate)]
pub struct InviteMemberRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    #[garde(length(min = 1, max = 100))]
    pub role: Option<String>,
}

/// Invite a member to the organization.
#[instrument(skip_all)]
pub async fn invite_member(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<InviteMemberRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Member)?;
    body.validate()?;

    let _org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    use oxploy_infra::db::entities::invitation::ActiveModel;
    use sea_orm::{ActiveModelTrait, Set};

    let now = chrono::Utc::now().naive_utc();
    let expires = now + chrono::Duration::days(7);

    let invitation = ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(id),
        email: Set(body.email.clone()),
        role: Set(body.role),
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
        organization_id = %model.organization_id,
        "member invited to organization"
    );

    Ok(Json(serde_json::json!({
        "id": model.id,
        "email": model.email,
        "role": model.role,
        "status": model.status,
        "expires_at": model.expires_at.to_string(),
    })))
}

/// List pending invitations for an organization.
#[instrument(skip_all)]
pub async fn list_invitations(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Member)?;

    let _org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    use oxploy_infra::db::entities::invitation::{Column, Entity};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

    let invitations = Entity::find()
        .filter(Column::OrganizationId.eq(&id))
        .filter(Column::Status.eq("pending"))
        .order_by_desc(Column::CreatedAt)
        .all(&state.db)
        .await?;

    let items: Vec<serde_json::Value> = invitations
        .iter()
        .map(|inv| {
            serde_json::json!({
                "id": inv.id,
                "email": inv.email,
                "role": inv.role,
                "status": inv.status,
                "expires_at": inv.expires_at.to_string(),
                "inviter_id": inv.inviter_id,
                "created_at": inv.created_at.to_string(),
            })
        })
        .collect();

    Ok(Json(serde_json::json!({ "data": items, "total": items.len() })))
}

/// Remove a pending invitation from an organization.
#[instrument(skip_all)]
pub async fn remove_invitation(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, inv_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Member)?;

    let _org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    use oxploy_infra::db::entities::invitation::Entity;
    use sea_orm::EntityTrait;

    let inv_id_clone = inv_id.clone();
    Entity::delete_by_id(inv_id)
        .exec(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    tracing::info!(
        invitation_id = %inv_id_clone,
        organization_id = %id,
        "invitation removed"
    );

    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Request body for updating a member's role.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateMemberRoleRequest {
    #[garde(length(min = 1, max = 100))]
    pub role: String,
}

/// Update a member's role in the organization.
#[instrument(skip_all)]
pub async fn update_member_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, member_id)): Path<(String, String)>,
    Json(body): Json<UpdateMemberRoleRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Member)?;
    body.validate()?;

    let _org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    use oxploy_infra::db::entities::member::{ActiveModel, Column, Entity};
    use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};

    let member = Entity::find()
        .filter(Column::UserId.eq(&member_id))
        .filter(Column::OrganizationId.eq(&id))
        .one(&state.db)
        .await?
        .ok_or_else(|| {
            ApiError::NotFound(format!("membership for user {member_id} in organization {id} not found"))
        })?;

    let mut active: ActiveModel = member.into();
    let new_role = body.role.clone();
    active.role = Set(body.role);
    active.update(&state.db).await?;

    tracing::info!(
        user_id = %member_id,
        organization_id = %id,
        new_role = %new_role,
        "member role updated"
    );

    Ok(Json(serde_json::json!({ "ok": true, "user_id": member_id, "role": new_role })))
}

/// Get the current user's active/default organization.
#[instrument(skip_all)]
pub async fn get_active_organization(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;

    use oxploy_infra::db::entities::member::{Column, Entity};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let member = Entity::find()
        .filter(Column::UserId.eq(auth.user_id()))
        .filter(Column::IsDefault.eq(true))
        .one(&state.db)
        .await?;

    let org_id = if let Some(m) = member {
        m.organization_id
    } else {
        // Fall back to the first membership.
        let any = Entity::find()
            .filter(Column::UserId.eq(auth.user_id()))
            .one(&state.db)
            .await?
            .ok_or_else(|| {
                ApiError::NotFound("user has no organization memberships".to_owned())
            })?;
        any.organization_id
    };

    let org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &org_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {org_id} not found")))?;

    Ok(Json(OrganizationResponse::from(org)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // --- OrganizationResponse (Serialize) ---

    #[test]
    fn organization_response_serialize_all_fields() {
        let resp = OrganizationResponse {
            id: "org_01ABC".into(),
            name: "Acme Corp".into(),
            slug: Some("acme-corp".into()),
            logo: Some("https://example.com/logo.png".into()),
            owner_id: "usr_42".into(),
        };
        let val = serde_json::to_value(&resp).expect("serialize should succeed");
        assert_eq!(val["id"], "org_01ABC");
        assert_eq!(val["name"], "Acme Corp");
        assert_eq!(val["slug"], "acme-corp");
        assert_eq!(val["logo"], "https://example.com/logo.png");
        assert_eq!(val["owner_id"], "usr_42");
    }

    #[test]
    fn organization_response_serialize_optional_none() {
        let resp = OrganizationResponse {
            id: "org_02".into(),
            name: "NoBrand".into(),
            slug: None,
            logo: None,
            owner_id: "usr_1".into(),
        };
        let val = serde_json::to_value(&resp).expect("serialize should succeed");
        assert_eq!(val["slug"], serde_json::Value::Null);
        assert_eq!(val["logo"], serde_json::Value::Null);
    }

    // --- CreateOrganizationRequest (Deserialize + Validate) ---

    #[test]
    fn create_organization_request_deserialize_valid() {
        let json = r#"{
            "name": "New Org",
            "owner_id": "usr_99"
        }"#;
        let req: CreateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, "New Org");
        assert_eq!(req.owner_id, "usr_99");
    }

    #[test]
    fn create_organization_request_validate_passes() {
        let req = CreateOrganizationRequest { name: "valid".into(), owner_id: "usr_1".into() };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_organization_request_validate_name_empty() {
        let req = CreateOrganizationRequest { name: "".into(), owner_id: "usr_1".into() };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_organization_request_validate_name_too_long() {
        let req = CreateOrganizationRequest { name: "a".repeat(256), owner_id: "usr_1".into() };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_organization_request_validate_name_max_boundary() {
        let req = CreateOrganizationRequest { name: "a".repeat(255), owner_id: "usr_1".into() };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_organization_request_validate_owner_id_skipped() {
        // owner_id has #[garde(skip)] so empty is allowed
        let req = CreateOrganizationRequest { name: "ok".into(), owner_id: "".into() };
        assert!(req.validate().is_ok());
    }

    // --- UpdateOrganizationRequest (Deserialize + Validate) ---

    #[test]
    fn update_organization_request_deserialize_full() {
        let json = r#"{
            "name": "Renamed",
            "slug": "renamed"
        }"#;
        let req: UpdateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, Some("Renamed".into()));
        assert_eq!(req.slug, Some("renamed".into()));
    }

    #[test]
    fn update_organization_request_deserialize_empty_object() {
        let json = r#"{}"#;
        let req: UpdateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, None);
        assert_eq!(req.slug, None);
    }

    #[test]
    fn update_organization_request_deserialize_partial_name_only() {
        let json = r#"{"name": "Partial"}"#;
        let req: UpdateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, Some("Partial".into()));
        assert_eq!(req.slug, None);
    }

    #[test]
    fn update_organization_request_deserialize_partial_slug_only() {
        let json = r#"{"slug": "just-slug"}"#;
        let req: UpdateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, None);
        assert_eq!(req.slug, Some("just-slug".into()));
    }

    #[test]
    fn update_organization_request_validate_passes_all_fields() {
        let req = UpdateOrganizationRequest {
            name: Some("valid".into()),
            slug: Some("valid-slug".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_empty_object() {
        let req = UpdateOrganizationRequest { name: None, slug: None };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_name_empty() {
        let req = UpdateOrganizationRequest { name: Some("".into()), slug: None };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_name_too_long() {
        let req = UpdateOrganizationRequest { name: Some("a".repeat(256)), slug: None };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_slug_empty_allowed() {
        // slug has only max=255 (no min), so empty is valid
        let req = UpdateOrganizationRequest { name: None, slug: Some("".into()) };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_slug_too_long() {
        let req = UpdateOrganizationRequest { name: None, slug: Some("s".repeat(256)) };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_slug_max_boundary() {
        let req = UpdateOrganizationRequest { name: None, slug: Some("s".repeat(255)) };
        assert!(req.validate().is_ok());
    }
}
