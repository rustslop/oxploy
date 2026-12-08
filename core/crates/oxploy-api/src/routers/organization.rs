//! Organization management endpoints.

#![allow(missing_docs)]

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
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set, TransactionTrait, sea_query::Expr,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Valid membership roles (mirrors better-auth / `MemberRole`).
const ROLES: [&str; 3] = ["owner", "admin", "member"];

fn validate_role(role: &str) -> Result<(), ApiError> {
    if ROLES.contains(&role) {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!(
            "invalid role '{role}': expected one of owner/admin/member"
        )))
    }
}

#[derive(Debug, Serialize)]
pub struct OrganizationResponse {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
    pub logo: Option<String>,
    pub owner_id: String,
    /// Default role for new invitations (upstream 0182).
    pub default_role: Option<String>,
}

impl From<oxploy_infra::db::entities::organization::Model> for OrganizationResponse {
    fn from(m: oxploy_infra::db::entities::organization::Model) -> Self {
        Self {
            id: m.id,
            name: m.name,
            slug: m.slug,
            logo: m.logo,
            owner_id: m.owner_id,
            default_role: m.default_role,
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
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
    auth.require_org_match(&org.id, &format!("organization {id}"))?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UpdateOrganizationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 255))]
    pub slug: Option<String>,
    /// Default role assigned to users accepting invitations (upstream 0182).
    #[garde(length(max = 64))]
    pub default_role: Option<String>,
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

    if let Some(default_role) = body.default_role {
        validate_role(&default_role)?;
        let mut active: oxploy_infra::db::entities::organization::ActiveModel = org.clone().into();
        active.default_role = Set(Some(default_role));
        let updated = active.update(&state.db).await?;
        return Ok(Json(OrganizationResponse::from(updated)));
    }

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

// ---------------------------------------------------------------------------
// Membership & invitations (auth-org plan task 1)
// ---------------------------------------------------------------------------

/// A organization membership row.
#[derive(Debug, Serialize)]
pub struct MemberResponse {
    pub id: String,
    pub organization_id: String,
    pub user_id: String,
    pub role: String,
    pub email: Option<String>,
    pub is_default: bool,
    pub created_at: String,
}

async fn member_email(db: &sea_orm::DatabaseConnection, user_id: &str) -> Option<String> {
    oxploy_infra::db::services::auth::find_user_by_id(db, user_id)
        .await
        .ok()
        .flatten()
        .map(|u| u.email)
}

/// List the members of an organization.
#[instrument(skip_all)]
pub async fn list_members(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<MemberResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    use oxploy_infra::db::entities::member;
    let members = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&id))
        .all(&state.db)
        .await?;
    let mut out = Vec::with_capacity(members.len());
    for m in members {
        let email = member_email(&state.db, &m.user_id).await;
        out.push(MemberResponse {
            id: m.id,
            organization_id: m.organization_id,
            user_id: m.user_id,
            role: m.role,
            email,
            is_default: m.is_default,
            created_at: m.created_at.and_utc().to_rfc3339(),
        });
    }
    Ok(Json(out))
}

/// An organization invitation.
#[derive(Debug, Serialize)]
pub struct InvitationResponse {
    pub id: String,
    pub organization_id: String,
    pub email: String,
    pub role: Option<String>,
    pub status: String,
    pub expires_at: String,
}

impl From<oxploy_infra::db::entities::invitation::Model> for InvitationResponse {
    fn from(m: oxploy_infra::db::entities::invitation::Model) -> Self {
        Self {
            id: m.id,
            organization_id: m.organization_id,
            email: m.email,
            role: m.role,
            status: m.status,
            expires_at: m.expires_at.and_utc().to_rfc3339(),
        }
    }
}

/// Request body for inviting a member.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct InviteMemberRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    /// Role for the invitee; defaults to the organization's `default_role`.
    #[garde(length(max = 64))]
    pub role: Option<String>,
}

/// Invite a member by email.
///
/// The invitation id IS the SHA-256 hash of the bearer token (upstream
/// better-auth lookup semantics); the raw token exists only in the invite
/// URL. The invite URL is emailed when an SMTP channel is configured and
/// also returned to the (owner/admin) caller so onboarding is possible
/// without email.
#[instrument(skip_all)]
pub async fn invite_member(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<InviteMemberRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;
    body.validate()?;
    if let Some(role) = &body.role {
        validate_role(role)?;
    }

    let org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    let role =
        body.role.or_else(|| org.default_role.clone()).unwrap_or_else(|| "member".to_owned());

    use oxploy_infra::db::entities::{invitation, member};
    if member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&id))
        .filter(member::Column::UserId.eq(&auth.user_id()))
        .one(&state.db)
        .await?
        .is_none()
        && org.owner_id != auth.user_id()
    {
        // unreachable given the owner/admin check, kept as defense in depth
        return Err(ApiError::Forbidden("not a member of this organization".into()));
    }

    // Only the SHA-256 hash of the token is stored (as the invitation id —
    // better-auth lookup semantics); redemption hashes the presented token
    // and looks up by hash, same shape as session tokens. Rows written
    // before this hardening stored plaintext ids; a backfill would need a
    // one-off script (punted — the table shipped in the same unreleased
    // round as this fix).
    let token = oxploy_auth::generate_invitation_token();
    let now = chrono::Utc::now().naive_utc();
    let expires_at = chrono::DateTime::from_timestamp(
        token.expires_at.unix_timestamp(),
        u32::try_from(token.expires_at.nanosecond()).unwrap_or(0),
    )
    .map_or(now, |dt| dt.naive_utc());

    let invitation = invitation::ActiveModel {
        id: Set(oxploy_auth::hash_token(&token.raw)),
        organization_id: Set(id.clone()),
        email: Set(body.email.clone()),
        role: Set(Some(role)),
        status: Set("pending".to_owned()),
        expires_at: Set(expires_at),
        inviter_id: Set(auth.user_id()),
        team_id: Set(None),
        created_at: Set(now),
    }
    .insert(&state.db)
    .await?;

    let invite_url = oxploy_auth::build_verification_url(
        state.config.admin_url(),
        oxploy_auth::VerificationKind::Invitation,
        &token.raw,
    );
    if let Err(e) = send_invitation_email(&state, &body.email, &invite_url).await {
        tracing::warn!(error = %e, "failed to send invitation email");
    }

    crate::routers::admin::record_auth_audit(
        &state.db,
        Some(&id),
        Some(&auth.user_id()),
        "",
        "member",
        "organization.invite_member",
        "organization",
        Some(&id),
        Some(&body.email),
        None,
    )
    .await;

    Ok(Json(serde_json::json!({
        "invitation": InvitationResponse::from(invitation),
        "invite_url": invite_url,
    })))
}

/// List pending/accepted invitations for an organization.
#[instrument(skip_all)]
pub async fn list_invitations(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<InvitationResponse>>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;
    use oxploy_infra::db::entities::invitation;
    let invitations = invitation::Entity::find()
        .filter(invitation::Column::OrganizationId.eq(&id))
        .all(&state.db)
        .await?;
    Ok(Json(invitations.into_iter().map(InvitationResponse::from).collect()))
}

/// Revoke (cancel or reject) an invitation.
#[instrument(skip_all)]
pub async fn remove_invitation(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, invitation_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;
    use oxploy_infra::db::entities::invitation;
    // Scoped to the path organization: an org owner/admin must not be able
    // to delete another organization's invitations by raw id.
    let res = invitation::Entity::delete_many()
        .filter(invitation::Column::Id.eq(&invitation_id))
        .filter(invitation::Column::OrganizationId.eq(&id))
        .exec(&state.db)
        .await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("invitation {invitation_id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for accepting an invitation (public route).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct AcceptInvitationRequest {
    #[garde(length(min = 1, max = 128))]
    pub token: String,
    /// Must match the invited email.
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
}

/// Accept an invitation (public, rate-limited at the router level).
///
/// Validates token existence, pending status, expiry, and that the accepting
/// email matches the invited one. The invited user must already have an
/// account; membership is created with the invited role.
#[instrument(skip_all)]
pub async fn accept_invitation(
    State(state): State<AppState>,
    Json(body): Json<AcceptInvitationRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    use oxploy_infra::db::entities::{invitation, member};

    // Look up by token hash — plaintext tokens are never stored.
    let invitation = invitation::Entity::find_by_id(oxploy_auth::hash_token(body.token.trim()))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::BadRequest("invalid or expired invitation".into()))?;

    // Uniform error for every failure mode: no invitation enumeration.
    let bad = || ApiError::BadRequest("invalid or expired invitation".into());
    if invitation.status != "pending" {
        return Err(bad());
    }
    if invitation.expires_at < chrono::Utc::now().naive_utc() {
        return Err(bad());
    }
    if !invitation.email.eq_ignore_ascii_case(&body.email) {
        return Err(bad());
    }

    let user = oxploy_infra::db::services::auth::find_user_by_email(&state.db, &invitation.email)
        .await?
        .ok_or_else(|| {
            ApiError::BadRequest(
                "no account exists for the invited email — register first, then accept".into(),
            )
        })?;

    let invitation_org_id = invitation.organization_id.clone();
    let txn = state.db.begin().await?;
    let existing = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&invitation.organization_id))
        .filter(member::Column::UserId.eq(&user.id))
        .one(&txn)
        .await?;
    if existing.is_none() {
        create_member_row(
            &txn,
            &invitation.organization_id,
            &user.id,
            invitation.role.as_deref().unwrap_or("member"),
        )
        .await?;
    }
    let mut used: invitation::ActiveModel = invitation.into();
    used.status = Set("accepted".to_owned());
    used.update(&txn).await?;
    txn.commit().await?;

    Ok(Json(serde_json::json!({"ok": true, "organization_id": invitation_org_id})))
}

/// Request body for changing a member's role.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UpdateMemberRoleRequest {
    #[garde(length(min = 1, max = 64))]
    pub role: String,
}

/// Change a member's role. The organization owner cannot be demoted.
#[instrument(skip_all)]
pub async fn update_member_role(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, member_id)): Path<(String, String)>,
    Json(body): Json<UpdateMemberRoleRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;
    body.validate()?;
    validate_role(&body.role)?;

    use oxploy_infra::db::entities::{member, organization};
    let org = organization::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;
    let target = member::Entity::find_by_id(&member_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("member {member_id} not found")))?;
    if target.organization_id != id {
        return Err(ApiError::NotFound(format!("member {member_id} not found")));
    }
    if target.user_id == org.owner_id {
        return Err(ApiError::Forbidden("the organization owner's role cannot be changed".into()));
    }

    // Privilege change: invalidate the affected user's sessions so the new
    // role takes effect on next authentication.
    let mut active: member::ActiveModel = target.into();
    active.role = Set(body.role.clone());
    let updated = active.update(&state.db).await?;
    revoke_user_sessions(&state.db, &updated.user_id).await?;

    Ok(Json(serde_json::json!({"ok": true, "role": updated.role})))
}

/// Remove a member from an organization. The owner cannot be removed.
#[instrument(skip_all)]
pub async fn remove_member(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, member_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;
    use oxploy_infra::db::entities::{member, organization};
    let org = organization::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;
    let target = member::Entity::find_by_id(&member_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("member {member_id} not found")))?;
    if target.organization_id != id {
        return Err(ApiError::NotFound(format!("member {member_id} not found")));
    }
    if target.user_id == org.owner_id {
        return Err(ApiError::Forbidden("the organization owner cannot be removed".into()));
    }

    let removed_user = target.user_id.clone();
    member::Entity::delete_by_id(member_id).exec(&state.db).await?;
    revoke_user_sessions(&state.db, &removed_user).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Insert a member row with default (all-false) granular permissions.
async fn create_member_row(
    db: &sea_orm::DatabaseTransaction,
    organization_id: &str,
    user_id: &str,
    role: &str,
) -> Result<oxploy_infra::db::entities::member::Model, ApiError> {
    use oxploy_infra::db::entities::member;
    member::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(organization_id.to_owned()),
        user_id: Set(user_id.to_owned()),
        role: Set(role.to_owned()),
        created_at: Set(chrono::Utc::now().naive_utc()),
        team_id: Set(None),
        is_default: Set(false),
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
    .insert(db)
    .await
    .map_err(ApiError::from)
}

/// Revoke every live session for a user (privilege invalidation). The
/// query lives in `services::auth` because SCIM deprovisioning and role
/// changes share it.
async fn revoke_user_sessions(
    db: &sea_orm::DatabaseConnection,
    user_id: &str,
) -> Result<(), ApiError> {
    oxploy_infra::db::services::auth::revoke_user_sessions(db, user_id)
        .await
        .map_err(ApiError::from)
}

/// Ensure the caller is the organization owner or a platform admin.
async fn require_org_owner_or_admin(
    auth: &AuthUser,
    state: &AppState,
    org_id: &str,
) -> Result<(), ApiError> {
    if auth.is_admin() {
        return Ok(());
    }
    use oxploy_infra::db::entities::organization;
    let org = organization::Entity::find_by_id(org_id.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {org_id} not found")))?;
    if org.owner_id == auth.user_id() {
        return Ok(());
    }
    Err(ApiError::Forbidden("organization owner or admin access required".into()))
}

// ---------------------------------------------------------------------------
// Granular member permissions (auth-org plan task 6)
// ---------------------------------------------------------------------------

/// Request body for updating a member's granular permissions.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UpdateMemberPermissionsRequest {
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
    /// IDs of projects the member may access (`null` = unrestricted).
    #[garde(skip)]
    pub accessed_projects: Option<Vec<String>>,
    /// IDs of environments the member may access (`null` = unrestricted).
    #[garde(skip)]
    pub accessed_environments: Option<Vec<String>>,
    /// IDs of services (applications/compose) the member may access (`null` = unrestricted).
    #[garde(skip)]
    pub accessed_services: Option<Vec<String>>,
    /// IDs of servers the member may access (`null` = unrestricted).
    #[garde(skip)]
    pub accessed_servers: Option<Vec<String>>,
    /// IDs of git providers the member may access (`null` = unrestricted).
    #[garde(skip)]
    pub accessed_git_providers: Option<Vec<String>>,
    /// Per-environment access tier overrides (`environment_id -> "read"|"deploy"|"write"|"admin"`).
    #[garde(skip)]
    pub environment_access_tiers:
        Option<std::collections::BTreeMap<String, oxploy_domain::permissions::AccessTier>>,
}

fn ids_json(ids: &[String]) -> sea_orm::prelude::Json {
    serde_json::Value::Array(ids.iter().map(|i| serde_json::Value::String(i.clone())).collect())
}

/// Update a member's granular permission flags and resource scopes.
#[instrument(skip_all)]
pub async fn update_member_permissions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, member_id)): Path<(String, String)>,
    Json(body): Json<UpdateMemberPermissionsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;
    use oxploy_infra::db::entities::member;
    let target = member::Entity::find_by_id(&member_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("member {member_id} not found")))?;
    if target.organization_id != id {
        return Err(ApiError::NotFound(format!("member {member_id} not found")));
    }

    let mut active: member::ActiveModel = target.into();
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
    if let Some(ref ids) = body.accessed_projects {
        active.accessed_projects = Set(Some(ids_json(ids)));
    }
    if let Some(ref ids) = body.accessed_environments {
        active.accessed_environments = Set(Some(ids_json(ids)));
    }
    if let Some(ref ids) = body.accessed_services {
        active.accessed_services = Set(Some(ids_json(ids)));
    }
    if let Some(ref ids) = body.accessed_servers {
        active.accessed_servers = Set(Some(ids_json(ids)));
    }
    if let Some(ref ids) = body.accessed_git_providers {
        active.accessed_git_providers = Set(Some(ids_json(ids)));
    }
    if let Some(ref tiers) = body.environment_access_tiers {
        let json = serde_json::to_value(tiers)
            .map_err(|e| ApiError::Internal(format!("failed to serialize access tiers: {e}")))?;
        active.environment_access_tiers = Set(Some(json));
    }
    let updated = active.update(&state.db).await?;
    revoke_user_sessions(&state.db, &updated.user_id).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Organization lifecycle (auth-org plan task 2)
// ---------------------------------------------------------------------------

/// Delete an organization (owner/admin only, guarded against live children).
#[instrument(skip_all)]
pub async fn delete_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;

    // Admins bypass require_org_owner_or_admin's lookup, so the existence
    // check here is what guarantees 404 (not ok:true) on a missing id.
    use oxploy_infra::db::entities::organization as org_entity;
    if org_entity::Entity::find_by_id(&id).one(&state.db).await?.is_none() {
        return Err(ApiError::NotFound(format!("organization {id} not found")));
    }

    let projects =
        oxploy_infra::db::services::core::find_projects_by_organization(&state.db, &id).await?;
    if !projects.is_empty() {
        return Err(ApiError::Conflict(
            "organization still contains projects — delete or move them first".into(),
        ));
    }

    use oxploy_infra::db::entities::{invitation, member, organization};
    let txn = state.db.begin().await?;
    member::Entity::delete_many().filter(member::Column::OrganizationId.eq(&id)).exec(&txn).await?;
    invitation::Entity::delete_many()
        .filter(invitation::Column::OrganizationId.eq(&id))
        .exec(&txn)
        .await?;
    organization::Entity::delete_by_id(id.clone()).exec(&txn).await?;
    txn.commit().await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Set the caller's default (active on login) organization.
#[instrument(skip_all)]
pub async fn set_default_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use oxploy_infra::db::entities::member;
    let membership = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&id))
        .filter(member::Column::UserId.eq(&auth.user_id()))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("no membership in organization {id}")))?;

    let txn = state.db.begin().await?;
    member::Entity::update_many()
        .col_expr(member::Column::IsDefault, Expr::value(false))
        .filter(member::Column::UserId.eq(&auth.user_id()))
        .exec(&txn)
        .await?;
    let mut active: member::ActiveModel = membership.into();
    active.is_default = Set(true);
    active.update(&txn).await?;
    txn.commit().await?;

    Ok(Json(serde_json::json!({"ok": true, "organization_id": id})))
}

/// List every organization the current user belongs to.
#[instrument(skip_all)]
pub async fn list_my_organizations(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<OrganizationResponse>>, ApiError> {
    use oxploy_infra::db::entities::{member, organization};
    let memberships = member::Entity::find()
        .filter(member::Column::UserId.eq(&auth.user_id()))
        .all(&state.db)
        .await?;
    let org_ids: Vec<String> = memberships.iter().map(|m| m.organization_id.clone()).collect();
    let orgs = organization::Entity::find()
        .filter(organization::Column::Id.is_in(org_ids))
        .all(&state.db)
        .await?;
    Ok(Json(orgs.into_iter().map(OrganizationResponse::from).collect()))
}

/// Switch the caller's active organization for their live sessions.
///
/// Updates `active_organization_id` on every non-revoked session of the
/// caller (the session-level active org drives request scoping).
#[instrument(skip_all)]
pub async fn activate_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use oxploy_infra::db::entities::{member, session};
    let membership = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&id))
        .filter(member::Column::UserId.eq(&auth.user_id()))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("no membership in organization {id}")))?;

    session::Entity::update_many()
        .col_expr(session::Column::ActiveOrganizationId, Expr::value(Some(id.clone())))
        .filter(session::Column::UserId.eq(&auth.user_id()))
        .filter(session::Column::IsRevoked.eq(false))
        .exec(&state.db)
        .await?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "organization_id": id,
        "role": membership.role,
    })))
}

/// Send an invitation email using the first configured SMTP channel.
async fn send_invitation_email(state: &AppState, to: &str, invite_url: &str) -> Result<(), String> {
    use oxploy_infra::db::entities::email_notification;
    let Some(config) = email_notification::Entity::find()
        .one(&state.db)
        .await
        .map_err(|e| format!("db lookup: {e}"))?
    else {
        tracing::info!("no email notification channel configured — skipping invitation email");
        return Ok(());
    };

    let email_sender = oxploy_notifications::channels::EmailSender::new(
        oxploy_notifications::channels::EmailConfig {
            smtp_server: config.smtp_server,
            smtp_port: u16::try_from(config.smtp_port)
                .map_err(|_| "smtp port out of range 0-65535".to_string())?,
            username: config.username,
            password: config.password,
            from_address: config.from_address,
            to_addresses: vec![to.to_owned()],
        },
    )
    .map_err(|e| format!("email sender: {e}"))?;

    let message = oxploy_notifications::types::NotificationMessage {
        title: "You are invited to an Oxploy organization".into(),
        body: format!(
            "Accept your invitation by clicking the link below:\n\n{invite_url}\n\nIf you were not expecting this, ignore this email."
        ),
        severity: oxploy_notifications::types::Severity::Info,
        url: Some(invite_url.to_owned()),
        fields: std::collections::BTreeMap::new(),
    };

    use oxploy_notifications::channels::NotificationSender;
    email_sender.send(&message).await.map_err(|e| format!("send: {e}"))
}

#[cfg(test)]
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
            default_role: Some("member".into()),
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
            default_role: None,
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
        let req = CreateOrganizationRequest { name: String::new(), owner_id: "usr_1".into() };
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
        let req = CreateOrganizationRequest { name: "ok".into(), owner_id: String::new() };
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
            default_role: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_empty_object() {
        let req = UpdateOrganizationRequest { name: None, slug: None, default_role: None };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_name_empty() {
        let req =
            UpdateOrganizationRequest { name: Some(String::new()), slug: None, default_role: None };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_name_too_long() {
        let req = UpdateOrganizationRequest {
            name: Some("a".repeat(256)),
            slug: None,
            default_role: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_slug_empty_allowed() {
        // slug has only max=255 (no min), so empty is valid
        let req =
            UpdateOrganizationRequest { name: None, slug: Some(String::new()), default_role: None };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_slug_too_long() {
        let req = UpdateOrganizationRequest {
            name: None,
            slug: Some("s".repeat(256)),
            default_role: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_slug_max_boundary() {
        let req = UpdateOrganizationRequest {
            name: None,
            slug: Some("s".repeat(255)),
            default_role: None,
        };
        assert!(req.validate().is_ok());
    }

    // --- validate_role ---

    #[test]
    fn validate_role_accepts_known_roles() {
        for role in ["owner", "admin", "member"] {
            assert!(validate_role(role).is_ok());
        }
    }

    #[test]
    fn validate_role_rejects_unknown_role() {
        assert!(validate_role("superuser").is_err());
        assert!(validate_role("").is_err());
    }

    // --- ids_json ---

    #[test]
    fn ids_json_serializes_string_array() {
        let val = ids_json(&["a".into(), "b".into()]);
        assert_eq!(val, serde_json::json!(["a", "b"]));
    }

    // --- UpdateMemberRoleRequest / InviteMemberRequest / AcceptInvitationRequest ---

    #[test]
    fn invite_member_request_deserialize_and_validate() {
        let req: InviteMemberRequest =
            serde_json::from_str(r#"{"email":"a@b.c","role":"admin"}"#).unwrap();
        assert!(req.validate().is_ok());
        let req: InviteMemberRequest =
            serde_json::from_str(r#"{"email":"bad","role":"admin"}"#).unwrap();
        assert!(req.validate().is_err());
        let req: InviteMemberRequest = serde_json::from_str(r#"{"email":"a@b.c"}"#).unwrap();
        assert!(req.validate().is_ok());
        assert!(req.role.is_none());
    }

    #[test]
    fn update_member_role_request_validate() {
        let req: UpdateMemberRoleRequest = serde_json::from_str(r#"{"role":"member"}"#).unwrap();
        assert!(req.validate().is_ok());
        let req: UpdateMemberRoleRequest = serde_json::from_str(r#"{"role":""}"#).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn accept_invitation_request_validate() {
        let req: AcceptInvitationRequest =
            serde_json::from_str(r#"{"token":"t","email":"a@b.c"}"#).unwrap();
        assert!(req.validate().is_ok());
        let req: AcceptInvitationRequest =
            serde_json::from_str(r#"{"token":"","email":"a@b.c"}"#).unwrap();
        assert!(req.validate().is_err());
        let req: AcceptInvitationRequest =
            serde_json::from_str(r#"{"token":"t","email":"nope"}"#).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_member_permissions_request_partial_deserialize() {
        let req: UpdateMemberPermissionsRequest =
            serde_json::from_str(r#"{"can_access_to_docker":true,"accessed_servers":["s1"]}"#)
                .unwrap();
        assert_eq!(req.can_access_to_docker, Some(true));
        assert_eq!(req.accessed_servers.as_deref(), Some(&["s1".to_string()][..]));
        assert!(req.can_create_projects.is_none());
    }

    #[test]
    fn organization_response_includes_default_role() {
        let resp = OrganizationResponse {
            id: "o".into(),
            name: "n".into(),
            slug: None,
            logo: None,
            owner_id: "u".into(),
            default_role: Some("admin".into()),
        };
        let val = serde_json::to_value(&resp).unwrap();
        assert_eq!(val["default_role"], "admin");
    }
}
