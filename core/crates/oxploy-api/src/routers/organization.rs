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
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set,
    TransactionTrait, sea_query::Expr,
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

#[derive(Debug, Serialize, utoipa::ToSchema)]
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
#[derive(utoipa::ToSchema)]
pub struct CreateOrganizationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(skip)]
    pub owner_id: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/organizations",
    operation_id = "organization_create_organization",
    tag = "organization",
    request_body = CreateOrganizationRequest,
    responses((status = OK, body = OrganizationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    get,
    path = "/organizations/{id}",
    operation_id = "organization_get_organization",
    tag = "organization",
    params(("id" = String, Path)),
    responses((status = OK, body = OrganizationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    patch,
    path = "/organizations/{id}",
    operation_id = "organization_update_organization",
    tag = "organization",
    params(("id" = String, Path)),
    request_body = UpdateOrganizationRequest,
    responses((status = OK, body = OrganizationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    get,
    path = "/organizations",
    operation_id = "organization_list_organizations",
    tag = "organization",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<OrganizationResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_organizations(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<OrganizationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    // A platform admin sees every organization; anyone else only the ones
    // it belongs to (P14.S01: lists filter by membership, never leak).
    if !auth.is_platform_admin() {
        use oxploy_infra::db::entities::{member, organization};
        let memberships = member::Entity::find()
            .filter(member::Column::UserId.eq(auth.user_id()))
            .all(&state.db)
            .await?;
        let org_ids: Vec<String> = memberships.iter().map(|m| m.organization_id.clone()).collect();
        let orgs = if org_ids.is_empty() {
            Vec::new()
        } else {
            organization::Entity::find()
                .filter(organization::Column::Id.is_in(org_ids))
                .all(&state.db)
                .await?
        };
        let total = orgs.len();
        let items: Vec<OrganizationResponse> =
            orgs.into_iter().map(OrganizationResponse::from).collect();
        return Ok(Json(PaginatedResponse::from_slice(items, &params, total)));
    }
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
#[derive(Debug, Serialize, utoipa::ToSchema)]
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
#[utoipa::path(
    get,
    path = "/organizations/{id}/members",
    operation_id = "organization_list_members",
    tag = "organization",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<MemberResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[derive(Debug, Serialize, utoipa::ToSchema)]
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
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    post,
    path = "/organizations/{id}/invitations",
    operation_id = "organization_invite_member",
    tag = "organization",
    params(("id" = String, Path)),
    request_body = InviteMemberRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    get,
    path = "/organizations/{id}/invitations",
    operation_id = "organization_list_invitations",
    tag = "organization",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<InvitationResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_invitations(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<InvitationResponse>>, ApiError> {
    require_org_owner_or_admin_read(&auth, &state, &id).await?;
    use oxploy_infra::db::entities::invitation;
    let invitations = invitation::Entity::find()
        .filter(invitation::Column::OrganizationId.eq(&id))
        .all(&state.db)
        .await?;
    Ok(Json(invitations.into_iter().map(InvitationResponse::from).collect()))
}

/// Revoke (cancel or reject) an invitation.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/organizations/{id}/invitations/{invitation_id}",
    operation_id = "organization_remove_invitation",
    tag = "organization",
    params(("id" = String, Path), ("invitation_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[derive(utoipa::ToSchema)]
pub struct AcceptInvitationRequest {
    #[garde(length(min = 1, max = 128))]
    pub token: String,
    /// Must match the invited email.
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    /// Password used to create an account when the invited email does not have
    /// one yet (allows invite onboarding while public registration is off,
    /// IAM-026).
    #[serde(default)]
    #[garde(length(min = 8, max = 128))]
    pub password: Option<String>,
    /// Optional first name when creating an account during invite acceptance.
    #[serde(default)]
    #[garde(length(max = 100))]
    pub first_name: Option<String>,
    /// Optional last name when creating an account during invite acceptance.
    #[serde(default)]
    #[garde(length(max = 100))]
    pub last_name: Option<String>,
}

/// Accept an invitation (public, rate-limited at the router level).
///
/// Validates token existence, pending status, expiry, and that the accepting
/// email matches the invited one. Succeeds even when public registration is
/// disabled (IAM-026): if no account exists yet and `password` is provided, the
/// user and credentials account are created atomically alongside the
/// membership row.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/accept-invitation",
    operation_id = "organization_accept_invitation",
    tag = "organization",
    request_body = AcceptInvitationRequest,
    responses((status = OK, body = Object)),
)]
pub async fn accept_invitation(
    State(state): State<AppState>,
    Json(body): Json<AcceptInvitationRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    use oxploy_infra::db::entities::{invitation, member, user};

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

    let existing_user =
        oxploy_infra::db::services::auth::find_user_by_email(&state.db, &invitation.email).await?;

    let password_hash = if existing_user.is_none() {
        let raw_password = body.password.as_deref().ok_or_else(|| {
            ApiError::BadRequest(
                "no account exists for the invited email — provide a password to create one, or register with the invitation token".into(),
            )
        })?;
        Some(
            oxploy_auth::hash_password(raw_password)
                .map_err(|e| ApiError::Internal(e.to_string()))?,
        )
    } else {
        None
    };

    let invitation_org_id = invitation.organization_id.clone();
    let txn = state.db.begin().await?;

    let user_id = if let Some(u) = existing_user {
        u.id
    } else {
        let mut created =
            oxploy_infra::db::services::auth::create_user(&txn, invitation.email.clone(), false)
                .await?;
        if body.first_name.is_some() || body.last_name.is_some() {
            let mut active: user::ActiveModel = created.into();
            if let Some(first_name) = body.first_name {
                active.first_name = Set(first_name);
            }
            if let Some(last_name) = body.last_name {
                active.last_name = Set(last_name);
            }
            created = active.update(&txn).await?;
        }
        oxploy_infra::db::services::auth::create_account(
            &txn,
            created.id.clone(),
            "credentials".to_owned(),
            created.email.clone(),
            password_hash,
        )
        .await?;
        created.id
    };

    let existing = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&invitation.organization_id))
        .filter(member::Column::UserId.eq(&user_id))
        .one(&txn)
        .await?;
    if existing.is_none() {
        create_member_row_in_txn(
            &txn,
            &invitation.organization_id,
            &user_id,
            invitation.role.as_deref().unwrap_or("member"),
        )
        .await?;
    }
    let mut used: invitation::ActiveModel = invitation.into();
    used.status = Set("accepted".to_owned());
    used.update(&txn).await?;
    txn.commit().await?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "organization_id": invitation_org_id,
        "user_id": user_id,
    })))
}

/// The invitation a token names, or the uniform refusal every token route
/// answers for a missing, spent or expired one (UI-043): no oracle for
/// which tokens exist.
async fn invitation_by_token(
    state: &AppState,
    token: &str,
) -> Result<oxploy_infra::db::entities::invitation::Model, ApiError> {
    use oxploy_infra::db::entities::invitation;
    let found = invitation::Entity::find_by_id(oxploy_auth::hash_token(token.trim()))
        .one(&state.db)
        .await?;
    match found {
        Some(invitation)
            if invitation.status == "pending"
                && invitation.expires_at >= chrono::Utc::now().naive_utc() =>
        {
            Ok(invitation)
        }
        _ => Err(ApiError::BadRequest("invalid or expired invitation".to_owned())),
    }
}

/// The invitation one token names, as the Accept Invitation page reads it.
///
/// The page reads it before it offers Accept (UI-043). The token itself is
/// the credential: whoever holds the emailed link may read who it invites,
/// by whom and until when.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/invitations/{token}",
    operation_id = "organization_get_invitation_by_token",
    tag = "organization",
    params(("token" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn get_invitation_by_token(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let invitation = invitation_by_token(&state, &token).await?;
    let invited_by = oxploy_infra::db::entities::user::Entity::find_by_id(&invitation.inviter_id)
        .one(&state.db)
        .await?
        .map_or_else(|| invitation.inviter_id.clone(), |inviter| inviter.email);
    Ok(Json(serde_json::json!({
        "token": token,
        "email": invitation.email,
        "invited_by": invited_by,
        "created_at": invitation.created_at.and_utc().to_rfc3339(),
        "expires_at": invitation.expires_at.and_utc().to_rfc3339(),
        "status": invitation.status,
    })))
}

/// Accept the invitation one token names, for the account that already exists.
///
/// The account is the one under the invited email (UI-043). An email with no
/// account is refused: the page that calls this offers no password to create
/// one with; registration with the token stays the way in for it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/invitations/{token}/accept",
    operation_id = "organization_accept_invitation_by_token",
    tag = "organization",
    params(("token" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn accept_invitation_by_token(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use oxploy_infra::db::entities::member;
    let invitation = invitation_by_token(&state, &token).await?;
    let user =
        oxploy_infra::db::services::auth::find_user_by_email(&state.db, &invitation.email)
            .await?
            .ok_or_else(|| {
                ApiError::BadRequest(
                    "no account exists for the invited email — register first, then open this link again"
                        .to_owned(),
                )
            })?;
    let organization_id = invitation.organization_id.clone();
    let role = invitation.role.clone().unwrap_or_else(|| "member".to_owned());
    let txn = state.db.begin().await?;
    let existing = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&invitation.organization_id))
        .filter(member::Column::UserId.eq(&user.id))
        .one(&txn)
        .await?;
    if existing.is_none() {
        create_member_row_in_txn(&txn, &invitation.organization_id, &user.id, &role).await?;
    }
    let mut used: oxploy_infra::db::entities::invitation::ActiveModel = invitation.into();
    used.status = Set("accepted".to_owned());
    used.update(&txn).await?;
    txn.commit().await?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "organization_id": organization_id,
        "user_id": user.id,
    })))
}

/// Decline the invitation one token names (UI-043).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/invitations/{token}/decline",
    operation_id = "organization_decline_invitation_by_token",
    tag = "organization",
    params(("token" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn decline_invitation_by_token(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use oxploy_infra::db::entities::invitation;
    let invitation = invitation_by_token(&state, &token).await?;
    let mut declined: invitation::ActiveModel = invitation.into();
    declined.status = Set("declined".to_owned());
    declined.update(&state.db).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
/// Request body for changing a member's role.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateMemberRoleRequest {
    #[garde(length(min = 1, max = 64))]
    pub role: String,
}

/// Change a member's role. The organization owner cannot be demoted.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/organizations/{id}/members/{member_id}/role",
    operation_id = "organization_update_member_role",
    tag = "organization",
    params(("id" = String, Path), ("member_id" = String, Path)),
    request_body = UpdateMemberRoleRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
    // A service user is a member and stays one: its keys hold what its
    // groups grant, never the rights of an admin or an owner (IAM-034).
    if body.role != "member"
        && oxploy_infra::db::services::groups::is_service_user(&state.db, &target.user_id).await?
    {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "role".to_owned(),
                vec!["a service user has the member role".to_owned()],
            ))
            .collect(),
        });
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
#[utoipa::path(
    delete,
    path = "/organizations/{id}/members/{member_id}",
    operation_id = "organization_remove_member",
    tag = "organization",
    params(("id" = String, Path), ("member_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
pub(crate) async fn create_member_row_in_txn(
    db: &impl ConnectionTrait,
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

/// Ensure the caller is the organization owner or a platform admin (and
/// holds `root` scope when authenticated via an API token).
async fn require_org_owner_or_admin(
    auth: &AuthUser,
    state: &AppState,
    org_id: &str,
) -> Result<(), ApiError> {
    auth.require_root_if_api_key()?;
    require_org_owner_or_admin_read(auth, state, org_id).await
}

/// Ensure the caller is the organization owner or a platform admin for
/// read-only organization administration endpoints.
async fn require_org_owner_or_admin_read(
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
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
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
#[utoipa::path(
    patch,
    path = "/organizations/{id}/members/{member_id}/permissions",
    operation_id = "organization_update_member_permissions",
    tag = "organization",
    params(("id" = String, Path), ("member_id" = String, Path)),
    request_body = UpdateMemberPermissionsRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
// Organization lifecycle (auth-org plan task 2 + P14.S03 IAM-022 / IAM-030)
// ---------------------------------------------------------------------------

/// Request body for transferring organization ownership to another member (IAM-022).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct TransferOwnershipRequest {
    /// User ID of the existing organization member who will become the owner.
    #[garde(length(min = 1, max = 128))]
    pub new_owner_id: String,
}

/// Transfer organization ownership to another member of the organization (IAM-022).
///
/// Only the current organization owner or a platform admin may transfer
/// ownership. Promotes the target member to `"owner"` with unrestricted
/// permissions, updates `organization.owner_id`, and demotes the previous
/// owner's membership row to `"admin"` so the former owner can subsequently
/// leave or delete their account.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/organizations/{id}/transfer-ownership",
    operation_id = "organization_transfer_ownership",
    tag = "organization",
    params(("id" = String, Path)),
    request_body = TransferOwnershipRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn transfer_ownership(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<TransferOwnershipRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;
    body.validate()?;

    use oxploy_infra::db::entities::{member, organization};
    let org = organization::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    if org.owner_id == body.new_owner_id {
        return Err(ApiError::BadRequest("user is already the organization owner".into()));
    }

    let target_member = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&id))
        .filter(member::Column::UserId.eq(&body.new_owner_id))
        .one(&state.db)
        .await?
        .ok_or_else(|| {
            ApiError::BadRequest("new owner must already be a member of this organization".into())
        })?;

    let previous_owner_id = org.owner_id.clone();
    let txn = state.db.begin().await?;

    let mut org_active: organization::ActiveModel = org.into();
    org_active.owner_id = Set(body.new_owner_id.clone());
    org_active.update(&txn).await?;

    let mut new_owner_active: member::ActiveModel = target_member.into();
    new_owner_active.role = Set("owner".to_owned());
    new_owner_active.can_create_projects = Set(true);
    new_owner_active.can_access_to_ssh_keys = Set(true);
    new_owner_active.can_create_services = Set(true);
    new_owner_active.can_delete_projects = Set(true);
    new_owner_active.can_delete_services = Set(true);
    new_owner_active.can_access_to_docker = Set(true);
    new_owner_active.can_access_to_api = Set(true);
    new_owner_active.can_access_to_git_providers = Set(true);
    new_owner_active.can_access_to_traefik_files = Set(true);
    new_owner_active.can_delete_environments = Set(true);
    new_owner_active.can_create_environments = Set(true);
    new_owner_active.accessed_projects = Set(None);
    new_owner_active.accessed_environments = Set(None);
    new_owner_active.accessed_services = Set(None);
    new_owner_active.accessed_git_providers = Set(None);
    new_owner_active.accessed_servers = Set(None);
    new_owner_active.environment_access_tiers = Set(None);
    new_owner_active.update(&txn).await?;

    if let Some(prev_member) = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(&id))
        .filter(member::Column::UserId.eq(&previous_owner_id))
        .one(&txn)
        .await?
    {
        let mut prev_active: member::ActiveModel = prev_member.into();
        prev_active.role = Set("admin".to_owned());
        prev_active.update(&txn).await?;
    }

    txn.commit().await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        Some(&id),
        Some(&auth.user_id()),
        "",
        "owner",
        "organization.transfer_ownership",
        "organization",
        Some(&id),
        None,
        Some(&body.new_owner_id),
    )
    .await;

    Ok(Json(serde_json::json!({
        "ok": true,
        "organization_id": id,
        "previous_owner_id": previous_owner_id,
        "owner_id": body.new_owner_id,
    })))
}

/// Summary of one resource that will be removed when an organization is deleted.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ResourceSummary {
    pub id: String,
    pub name: String,
}

/// Breakdown of every resource owned by an organization (IAM-030).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct OrganizationDeletionResources {
    pub projects: Vec<ResourceSummary>,
    pub environments_count: usize,
    pub applications: Vec<ResourceSummary>,
    pub composes: Vec<ResourceSummary>,
    pub databases: Vec<ResourceSummary>,
    pub servers: Vec<ResourceSummary>,
    pub git_providers: Vec<ResourceSummary>,
    pub ssh_keys: Vec<ResourceSummary>,
    pub registries: Vec<ResourceSummary>,
    pub destinations: Vec<ResourceSummary>,
    pub certificates: Vec<ResourceSummary>,
    pub notifications: Vec<ResourceSummary>,
    pub networks: Vec<ResourceSummary>,
    pub dns_providers: Vec<ResourceSummary>,
    pub vault_providers: Vec<ResourceSummary>,
    pub telemetry_providers: Vec<ResourceSummary>,
    pub cloud_provider_tokens: Vec<ResourceSummary>,
    pub cloud_init_scripts: Vec<ResourceSummary>,
    pub ai_providers: Vec<ResourceSummary>,
    pub custom_roles: Vec<ResourceSummary>,
    pub sso_providers: Vec<ResourceSummary>,
    pub scim_providers: Vec<ResourceSummary>,
    pub tags: Vec<ResourceSummary>,
    pub schedules: Vec<ResourceSummary>,
    pub members_count: usize,
    pub invitations_count: usize,
}

/// Preview response listing every resource that organization deletion removes (IAM-030).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct OrganizationDeletionPreview {
    pub organization_id: String,
    pub organization_name: String,
    /// Exact text the caller must supply in `confirm_name` when calling
    /// `DELETE /organizations/{id}`.
    pub confirmation_text: String,
    pub total_resources: usize,
    pub resources: OrganizationDeletionResources,
}

/// Request body for deleting an organization with typed confirmation (IAM-030).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DeleteOrganizationRequest {
    /// Typed confirmation matching the organization's exact name.
    #[garde(length(min = 1, max = 255))]
    pub confirm_name: String,
}

/// Internal ID snapshot collected alongside the preview so the purge removes
/// the exact set of resources reported.
struct OrgCleanupIds {
    project_ids: Vec<String>,
    environment_ids: Vec<String>,
    application_ids: Vec<String>,
    compose_ids: Vec<String>,
    postgres_ids: Vec<String>,
    mysql_ids: Vec<String>,
    mariadb_ids: Vec<String>,
    mongo_ids: Vec<String>,
    redis_ids: Vec<String>,
    libsql_ids: Vec<String>,
    engine_database_ids: Vec<String>,
    server_ids: Vec<String>,
    git_provider_ids: Vec<String>,
    destination_ids: Vec<String>,
    notifications: Vec<oxploy_infra::db::entities::notification::Model>,
    member_user_ids: Vec<String>,
}

async fn collect_organization_deletion_data(
    db: &impl ConnectionTrait,
    org: &oxploy_infra::db::entities::organization::Model,
) -> Result<(OrganizationDeletionPreview, OrgCleanupIds), ApiError> {
    use oxploy_infra::db::entities::{
        ai, application, certificate, cloud_init_script, cloud_provider_token, compose,
        custom_role, destination, dns_provider, engine_database, environment, git_provider,
        invitation, libsql, mariadb, member, mongo, mysql, network, notification, postgres,
        project, redis, registry, schedule, scim_provider, server, ssh_key, sso_provider, tag,
        telemetry_provider, vault_provider,
    };

    let org_id = &org.id;

    let projects_rows =
        project::Entity::find().filter(project::Column::OrganizationId.eq(org_id)).all(db).await?;
    let project_ids: Vec<String> = projects_rows.iter().map(|p| p.project_id.clone()).collect();
    let projects: Vec<ResourceSummary> = projects_rows
        .into_iter()
        .map(|p| ResourceSummary { id: p.project_id, name: p.name })
        .collect();

    let env_rows = if project_ids.is_empty() {
        Vec::new()
    } else {
        environment::Entity::find()
            .filter(environment::Column::ProjectId.is_in(project_ids.clone()))
            .all(db)
            .await?
    };
    let environment_ids: Vec<String> = env_rows.iter().map(|e| e.environment_id.clone()).collect();

    let (
        applications,
        application_ids,
        composes,
        compose_ids,
        databases,
        postgres_ids,
        mysql_ids,
        mariadb_ids,
        mongo_ids,
        redis_ids,
        libsql_ids,
        engine_database_ids,
    ) = if environment_ids.is_empty() {
        (
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    } else {
        let app_rows = application::Entity::find()
            .filter(application::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let app_ids: Vec<String> = app_rows.iter().map(|a| a.application_id.clone()).collect();
        let apps: Vec<ResourceSummary> = app_rows
            .into_iter()
            .map(|a| ResourceSummary { id: a.application_id, name: a.name })
            .collect();

        let comp_rows = compose::Entity::find()
            .filter(compose::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let comp_ids: Vec<String> = comp_rows.iter().map(|c| c.compose_id.clone()).collect();
        let comps: Vec<ResourceSummary> = comp_rows
            .into_iter()
            .map(|c| ResourceSummary { id: c.compose_id, name: c.name })
            .collect();

        let mut dbs = Vec::new();
        let pg_rows = postgres::Entity::find()
            .filter(postgres::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let pg_ids: Vec<String> = pg_rows.iter().map(|r| r.postgres_id.clone()).collect();
        dbs.extend(
            pg_rows.into_iter().map(|r| ResourceSummary { id: r.postgres_id, name: r.name }),
        );

        let my_rows = mysql::Entity::find()
            .filter(mysql::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let my_ids: Vec<String> = my_rows.iter().map(|r| r.mysql_id.clone()).collect();
        dbs.extend(my_rows.into_iter().map(|r| ResourceSummary { id: r.mysql_id, name: r.name }));

        let ma_rows = mariadb::Entity::find()
            .filter(mariadb::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let ma_ids: Vec<String> = ma_rows.iter().map(|r| r.mariadb_id.clone()).collect();
        dbs.extend(ma_rows.into_iter().map(|r| ResourceSummary { id: r.mariadb_id, name: r.name }));

        let mo_rows = mongo::Entity::find()
            .filter(mongo::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let mo_ids: Vec<String> = mo_rows.iter().map(|r| r.mongo_id.clone()).collect();
        dbs.extend(mo_rows.into_iter().map(|r| ResourceSummary { id: r.mongo_id, name: r.name }));

        let re_rows = redis::Entity::find()
            .filter(redis::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let re_ids: Vec<String> = re_rows.iter().map(|r| r.redis_id.clone()).collect();
        dbs.extend(re_rows.into_iter().map(|r| ResourceSummary { id: r.redis_id, name: r.name }));

        let li_rows = libsql::Entity::find()
            .filter(libsql::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let li_ids: Vec<String> = li_rows.iter().map(|r| r.libsql_id.clone()).collect();
        dbs.extend(li_rows.into_iter().map(|r| ResourceSummary { id: r.libsql_id, name: r.name }));

        let ed_rows = engine_database::Entity::find()
            .filter(engine_database::Column::EnvironmentId.is_in(environment_ids.clone()))
            .all(db)
            .await?;
        let ed_ids: Vec<String> = ed_rows.iter().map(|r| r.engine_database_id.clone()).collect();
        dbs.extend(
            ed_rows.into_iter().map(|r| ResourceSummary { id: r.engine_database_id, name: r.name }),
        );

        (
            apps, app_ids, comps, comp_ids, dbs, pg_ids, my_ids, ma_ids, mo_ids, re_ids, li_ids,
            ed_ids,
        )
    };

    let server_rows =
        server::Entity::find().filter(server::Column::OrganizationId.eq(org_id)).all(db).await?;
    let server_ids: Vec<String> = server_rows.iter().map(|s| s.server_id.clone()).collect();
    let servers: Vec<ResourceSummary> = server_rows
        .into_iter()
        .map(|s| ResourceSummary { id: s.server_id, name: s.name })
        .collect();

    let gp_rows = git_provider::Entity::find()
        .filter(git_provider::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?;
    let git_provider_ids: Vec<String> = gp_rows.iter().map(|g| g.git_provider_id.clone()).collect();
    let git_providers: Vec<ResourceSummary> = gp_rows
        .into_iter()
        .map(|g| ResourceSummary { id: g.git_provider_id, name: g.name })
        .collect();

    let ssh_keys: Vec<ResourceSummary> = ssh_key::Entity::find()
        .filter(ssh_key::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|k| ResourceSummary { id: k.ssh_key_id, name: k.name })
        .collect();

    let registries: Vec<ResourceSummary> = registry::Entity::find()
        .filter(registry::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|r| ResourceSummary { id: r.registry_id, name: r.registry_name })
        .collect();

    let dest_rows = destination::Entity::find()
        .filter(destination::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?;
    let destination_ids: Vec<String> = dest_rows.iter().map(|d| d.destination_id.clone()).collect();
    let destinations: Vec<ResourceSummary> = dest_rows
        .into_iter()
        .map(|d| ResourceSummary { id: d.destination_id, name: d.name })
        .collect();

    let certificates: Vec<ResourceSummary> = certificate::Entity::find()
        .filter(certificate::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|c| ResourceSummary { id: c.certificate_id, name: c.name })
        .collect();

    let notif_rows = notification::Entity::find()
        .filter(notification::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?;
    let notifications: Vec<ResourceSummary> = notif_rows
        .iter()
        .map(|n| ResourceSummary { id: n.notification_id.clone(), name: n.name.clone() })
        .collect();

    let networks: Vec<ResourceSummary> = network::Entity::find()
        .filter(network::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|n| ResourceSummary { id: n.network_id, name: n.name })
        .collect();

    let dns_providers: Vec<ResourceSummary> = dns_provider::Entity::find()
        .filter(dns_provider::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|d| ResourceSummary { id: d.dns_provider_id, name: d.name })
        .collect();

    let vault_providers: Vec<ResourceSummary> = vault_provider::Entity::find()
        .filter(vault_provider::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|v| ResourceSummary { id: v.vault_provider_id, name: v.name })
        .collect();

    let telemetry_providers: Vec<ResourceSummary> = telemetry_provider::Entity::find()
        .filter(telemetry_provider::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|t| ResourceSummary { id: t.telemetry_provider_id, name: t.name })
        .collect();

    let cloud_provider_tokens: Vec<ResourceSummary> = cloud_provider_token::Entity::find()
        .filter(cloud_provider_token::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|t| ResourceSummary { id: t.cloud_provider_token_id, name: t.name })
        .collect();

    let cloud_init_scripts: Vec<ResourceSummary> = cloud_init_script::Entity::find()
        .filter(cloud_init_script::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|s| ResourceSummary { id: s.cloud_init_script_id, name: s.name })
        .collect();

    let ai_providers: Vec<ResourceSummary> = ai::Entity::find()
        .filter(ai::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|a| ResourceSummary { id: a.ai_id, name: a.name })
        .collect();

    let custom_roles: Vec<ResourceSummary> = custom_role::Entity::find()
        .filter(custom_role::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|r| ResourceSummary { id: r.id, name: r.name })
        .collect();

    let sso_providers: Vec<ResourceSummary> = sso_provider::Entity::find()
        .filter(sso_provider::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|p| ResourceSummary { id: p.id, name: p.provider_id })
        .collect();

    let scim_providers: Vec<ResourceSummary> = scim_provider::Entity::find()
        .filter(scim_provider::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|p| ResourceSummary { id: p.id, name: p.provider_id })
        .collect();

    let tags: Vec<ResourceSummary> = tag::Entity::find()
        .filter(tag::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|t| ResourceSummary { id: t.tag_id, name: t.name })
        .collect();

    let schedules: Vec<ResourceSummary> = schedule::Entity::find()
        .filter(schedule::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .into_iter()
        .map(|s| ResourceSummary { id: s.schedule_id, name: s.name })
        .collect();

    let member_rows =
        member::Entity::find().filter(member::Column::OrganizationId.eq(org_id)).all(db).await?;
    let members_count = member_rows.len();
    let member_user_ids: Vec<String> = member_rows.into_iter().map(|m| m.user_id).collect();

    let invitations_count = invitation::Entity::find()
        .filter(invitation::Column::OrganizationId.eq(org_id))
        .all(db)
        .await?
        .len();

    let total_resources = projects.len()
        + applications.len()
        + composes.len()
        + databases.len()
        + servers.len()
        + git_providers.len()
        + ssh_keys.len()
        + registries.len()
        + destinations.len()
        + certificates.len()
        + notifications.len()
        + networks.len()
        + dns_providers.len()
        + vault_providers.len()
        + telemetry_providers.len()
        + cloud_provider_tokens.len()
        + cloud_init_scripts.len()
        + ai_providers.len()
        + custom_roles.len()
        + sso_providers.len()
        + scim_providers.len()
        + tags.len()
        + schedules.len();

    let preview = OrganizationDeletionPreview {
        organization_id: org.id.clone(),
        organization_name: org.name.clone(),
        confirmation_text: org.name.clone(),
        total_resources,
        resources: OrganizationDeletionResources {
            projects,
            environments_count: environment_ids.len(),
            applications,
            composes,
            databases,
            servers,
            git_providers,
            ssh_keys,
            registries,
            destinations,
            certificates,
            notifications,
            networks,
            dns_providers,
            vault_providers,
            telemetry_providers,
            cloud_provider_tokens,
            cloud_init_scripts,
            ai_providers,
            custom_roles,
            sso_providers,
            scim_providers,
            tags,
            schedules,
            members_count,
            invitations_count,
        },
    };

    let ids = OrgCleanupIds {
        project_ids,
        environment_ids,
        application_ids,
        compose_ids,
        postgres_ids,
        mysql_ids,
        mariadb_ids,
        mongo_ids,
        redis_ids,
        libsql_ids,
        engine_database_ids,
        server_ids,
        git_provider_ids,
        destination_ids,
        notifications: notif_rows,
        member_user_ids,
    };

    Ok((preview, ids))
}

/// Purge all project/environment/service/database records owned by an organization.
async fn purge_project_subtree(
    txn: &sea_orm::DatabaseTransaction,
    org_id: &str,
    ids: &OrgCleanupIds,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::{
        application, application_health_monitor, application_health_result, application_server,
        backup, backup_execution, build, ci_token, compose, compose_policy,
        compose_service_database, deployment, domain, engine_database, environment, libsql,
        mariadb, mongo, mount, mysql, patch, port, postgres, preview_deployment, project,
        project_tag, redirect, redis, resource_status, resource_transfer, rollback, schedule,
        schedule_execution, security, service_dependency, volume_backup, volume_backup_hold,
    };

    // Collect all schedules tied to this org, its apps, composes, or servers.
    let mut sched_cond = sea_orm::Condition::any().add(schedule::Column::OrganizationId.eq(org_id));
    if !ids.application_ids.is_empty() {
        sched_cond =
            sched_cond.add(schedule::Column::ApplicationId.is_in(ids.application_ids.clone()));
    }
    if !ids.compose_ids.is_empty() {
        sched_cond = sched_cond.add(schedule::Column::ComposeId.is_in(ids.compose_ids.clone()));
    }
    if !ids.server_ids.is_empty() {
        sched_cond = sched_cond.add(schedule::Column::ServerId.is_in(ids.server_ids.clone()));
    }
    let sched_ids: Vec<String> = schedule::Entity::find()
        .filter(sched_cond.clone())
        .all(txn)
        .await?
        .into_iter()
        .map(|s| s.schedule_id)
        .collect();
    if !sched_ids.is_empty() {
        schedule_execution::Entity::delete_many()
            .filter(schedule_execution::Column::ScheduleId.is_in(sched_ids.clone()))
            .exec(txn)
            .await?;
        schedule::Entity::delete_many()
            .filter(schedule::Column::ScheduleId.is_in(sched_ids))
            .exec(txn)
            .await?;
    }

    // Backups & volume backups linked to org destinations or org resources.
    let mut backup_cond = sea_orm::Condition::any();
    if !ids.destination_ids.is_empty() {
        backup_cond = backup_cond
            .add(backup::Column::DestinationId.is_in(ids.destination_ids.clone()))
            .add(backup::Column::ReplicaDestinationId.is_in(ids.destination_ids.clone()));
    }
    if !ids.compose_ids.is_empty() {
        backup_cond = backup_cond.add(backup::Column::ComposeId.is_in(ids.compose_ids.clone()));
    }
    if !ids.postgres_ids.is_empty() {
        backup_cond = backup_cond.add(backup::Column::PostgresId.is_in(ids.postgres_ids.clone()));
    }
    if !ids.mysql_ids.is_empty() {
        backup_cond = backup_cond.add(backup::Column::MysqlId.is_in(ids.mysql_ids.clone()));
    }
    if !ids.mariadb_ids.is_empty() {
        backup_cond = backup_cond.add(backup::Column::MariadbId.is_in(ids.mariadb_ids.clone()));
    }
    if !ids.mongo_ids.is_empty() {
        backup_cond = backup_cond.add(backup::Column::MongoId.is_in(ids.mongo_ids.clone()));
    }
    if !ids.libsql_ids.is_empty() {
        backup_cond = backup_cond.add(backup::Column::LibsqlId.is_in(ids.libsql_ids.clone()));
    }
    if !ids.engine_database_ids.is_empty() {
        backup_cond = backup_cond
            .add(backup::Column::EngineDatabaseId.is_in(ids.engine_database_ids.clone()));
    }
    if !backup_cond.is_empty() {
        let backup_ids: Vec<String> = backup::Entity::find()
            .filter(backup_cond)
            .all(txn)
            .await?
            .into_iter()
            .map(|b| b.backup_id)
            .collect();
        if !backup_ids.is_empty() {
            backup_execution::Entity::delete_many()
                .filter(backup_execution::Column::BackupId.is_in(backup_ids.clone()))
                .exec(txn)
                .await?;
            backup::Entity::delete_many()
                .filter(backup::Column::BackupId.is_in(backup_ids))
                .exec(txn)
                .await?;
        }
    }

    let mut vb_cond = sea_orm::Condition::any();
    if !ids.destination_ids.is_empty() {
        vb_cond = vb_cond
            .add(volume_backup::Column::DestinationId.is_in(ids.destination_ids.clone()))
            .add(volume_backup::Column::ReplicaDestinationId.is_in(ids.destination_ids.clone()));
    }
    if !ids.application_ids.is_empty() {
        vb_cond =
            vb_cond.add(volume_backup::Column::ApplicationId.is_in(ids.application_ids.clone()));
    }
    if !ids.compose_ids.is_empty() {
        vb_cond = vb_cond.add(volume_backup::Column::ComposeId.is_in(ids.compose_ids.clone()));
    }
    if !vb_cond.is_empty() {
        volume_backup::Entity::delete_many().filter(vb_cond).exec(txn).await?;
    }

    // Deployments & rollbacks.
    let mut dep_cond = sea_orm::Condition::any();
    if !ids.application_ids.is_empty() {
        dep_cond =
            dep_cond.add(deployment::Column::ApplicationId.is_in(ids.application_ids.clone()));
    }
    if !ids.compose_ids.is_empty() {
        dep_cond = dep_cond.add(deployment::Column::ComposeId.is_in(ids.compose_ids.clone()));
    }
    if !ids.server_ids.is_empty() {
        dep_cond = dep_cond.add(deployment::Column::ServerId.is_in(ids.server_ids.clone()));
    }
    if !dep_cond.is_empty() {
        let dep_ids: Vec<String> = deployment::Entity::find()
            .filter(dep_cond)
            .all(txn)
            .await?
            .into_iter()
            .map(|d| d.deployment_id)
            .collect();
        if !dep_ids.is_empty() {
            rollback::Entity::delete_many()
                .filter(rollback::Column::DeploymentId.is_in(dep_ids.clone()))
                .exec(txn)
                .await?;
            deployment::Entity::delete_many()
                .filter(deployment::Column::DeploymentId.is_in(dep_ids))
                .exec(txn)
                .await?;
        }
    }

    // Application-scoped children.
    if !ids.application_ids.is_empty() {
        let a = ids.application_ids.clone();
        application_health_result::Entity::delete_many()
            .filter(application_health_result::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        application_health_monitor::Entity::delete_many()
            .filter(application_health_monitor::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        application_server::Entity::delete_many()
            .filter(application_server::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        ci_token::Entity::delete_many()
            .filter(ci_token::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        preview_deployment::Entity::delete_many()
            .filter(preview_deployment::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        domain::Entity::delete_many()
            .filter(domain::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        port::Entity::delete_many()
            .filter(port::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        redirect::Entity::delete_many()
            .filter(redirect::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        security::Entity::delete_many()
            .filter(security::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        patch::Entity::delete_many()
            .filter(patch::Column::ApplicationId.is_in(a.clone()))
            .exec(txn)
            .await?;
        mount::Entity::delete_many()
            .filter(mount::Column::ApplicationId.is_in(a))
            .exec(txn)
            .await?;
    }

    // Compose-scoped children.
    if !ids.compose_ids.is_empty() {
        let c = ids.compose_ids.clone();
        compose_service_database::Entity::delete_many()
            .filter(compose_service_database::Column::ComposeId.is_in(c.clone()))
            .exec(txn)
            .await?;
        domain::Entity::delete_many()
            .filter(domain::Column::ComposeId.is_in(c.clone()))
            .exec(txn)
            .await?;
        patch::Entity::delete_many()
            .filter(patch::Column::ComposeId.is_in(c.clone()))
            .exec(txn)
            .await?;
        mount::Entity::delete_many().filter(mount::Column::ComposeId.is_in(c)).exec(txn).await?;
    }

    // Database-scoped mounts.
    let mut db_mount_cond = sea_orm::Condition::any();
    if !ids.postgres_ids.is_empty() {
        db_mount_cond =
            db_mount_cond.add(mount::Column::PostgresId.is_in(ids.postgres_ids.clone()));
    }
    if !ids.mysql_ids.is_empty() {
        db_mount_cond = db_mount_cond.add(mount::Column::MysqlId.is_in(ids.mysql_ids.clone()));
    }
    if !ids.mariadb_ids.is_empty() {
        db_mount_cond = db_mount_cond.add(mount::Column::MariadbId.is_in(ids.mariadb_ids.clone()));
    }
    if !ids.mongo_ids.is_empty() {
        db_mount_cond = db_mount_cond.add(mount::Column::MongoId.is_in(ids.mongo_ids.clone()));
    }
    if !ids.redis_ids.is_empty() {
        db_mount_cond = db_mount_cond.add(mount::Column::RedisId.is_in(ids.redis_ids.clone()));
    }
    if !ids.libsql_ids.is_empty() {
        db_mount_cond = db_mount_cond.add(mount::Column::LibsqlId.is_in(ids.libsql_ids.clone()));
    }
    if !ids.engine_database_ids.is_empty() {
        db_mount_cond = db_mount_cond
            .add(mount::Column::EngineDatabaseId.is_in(ids.engine_database_ids.clone()));
    }
    if !db_mount_cond.is_empty() {
        mount::Entity::delete_many().filter(db_mount_cond).exec(txn).await?;
    }

    // Resource status entries for all org resources.
    let all_resource_ids: Vec<String> = ids
        .application_ids
        .iter()
        .chain(ids.compose_ids.iter())
        .chain(ids.postgres_ids.iter())
        .chain(ids.mysql_ids.iter())
        .chain(ids.mariadb_ids.iter())
        .chain(ids.mongo_ids.iter())
        .chain(ids.redis_ids.iter())
        .chain(ids.libsql_ids.iter())
        .chain(ids.engine_database_ids.iter())
        .cloned()
        .collect();
    if !all_resource_ids.is_empty() {
        resource_status::Entity::delete_many()
            .filter(resource_status::Column::ResourceId.is_in(all_resource_ids))
            .exec(txn)
            .await?;
    }

    // Environment-scoped services, databases, builds, and transfers.
    if !ids.environment_ids.is_empty() {
        let e = ids.environment_ids.clone();
        resource_transfer::Entity::delete_many()
            .filter(resource_transfer::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        build::Entity::delete_many()
            .filter(build::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        application::Entity::delete_many()
            .filter(application::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        compose::Entity::delete_many()
            .filter(compose::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        postgres::Entity::delete_many()
            .filter(postgres::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        mysql::Entity::delete_many()
            .filter(mysql::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        mariadb::Entity::delete_many()
            .filter(mariadb::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        mongo::Entity::delete_many()
            .filter(mongo::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        redis::Entity::delete_many()
            .filter(redis::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        libsql::Entity::delete_many()
            .filter(libsql::Column::EnvironmentId.is_in(e.clone()))
            .exec(txn)
            .await?;
        engine_database::Entity::delete_many()
            .filter(engine_database::Column::EnvironmentId.is_in(e))
            .exec(txn)
            .await?;
    }

    if !ids.server_ids.is_empty() {
        volume_backup_hold::Entity::delete_many()
            .filter(volume_backup_hold::Column::ServerId.is_in(ids.server_ids.clone()))
            .exec(txn)
            .await?;
    }

    if !ids.project_ids.is_empty() {
        let p = ids.project_ids.clone();
        project_tag::Entity::delete_many()
            .filter(project_tag::Column::ProjectId.is_in(p.clone()))
            .exec(txn)
            .await?;
        service_dependency::Entity::delete_many()
            .filter(service_dependency::Column::ProjectId.is_in(p.clone()))
            .exec(txn)
            .await?;
        compose_policy::Entity::delete_many()
            .filter(compose_policy::Column::ProjectId.is_in(p.clone()))
            .exec(txn)
            .await?;
        environment::Entity::delete_many()
            .filter(environment::Column::ProjectId.is_in(p))
            .exec(txn)
            .await?;
    }

    project::Entity::delete_many()
        .filter(project::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;

    Ok(())
}

/// Purge all servers, notifications, git providers, and org-scoped settings
/// tables owned by an organization.
async fn purge_org_infra_and_channels(
    txn: &sea_orm::DatabaseTransaction,
    org_id: &str,
    ids: &OrgCleanupIds,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::{
        ai, bitbucket, certificate, cloud_init_script, cloud_provider_token, custom_notification,
        custom_role, destination, discord, dns_provider, docker_cleanup_execution,
        email_notification, forward_auth_settings, git_provider, gitea, github, gitlab, gotify,
        job, lark, mattermost, network, notification, notification_route_channel, ntfy,
        organization_role, pushover, registry, resend, scim_provider, server, server_certificate,
        server_health, server_import, server_registry, server_traffic, server_transfer, slack,
        ssh_key, sso_provider, tag, teams, telegram, telemetry_provider, traffic_rollup,
        vault_provider,
    };

    // Server children and servers (must precede `cloud_provider_token` due to
    // ON DELETE RESTRICT on `server.cloudProviderTokenId`).
    server_import::Entity::delete_many()
        .filter(server_import::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    if !ids.server_ids.is_empty() {
        let s = ids.server_ids.clone();
        server_certificate::Entity::delete_many()
            .filter(server_certificate::Column::ServerId.is_in(s.clone()))
            .exec(txn)
            .await?;
        server_health::Entity::delete_many()
            .filter(server_health::Column::ServerId.is_in(s.clone()))
            .exec(txn)
            .await?;
        server_registry::Entity::delete_many()
            .filter(server_registry::Column::ServerId.is_in(s.clone()))
            .exec(txn)
            .await?;
        server_traffic::Entity::delete_many()
            .filter(server_traffic::Column::ServerId.is_in(s.clone()))
            .exec(txn)
            .await?;
        server_transfer::Entity::delete_many()
            .filter(server_transfer::Column::ServerId.is_in(s.clone()))
            .exec(txn)
            .await?;
        traffic_rollup::Entity::delete_many()
            .filter(traffic_rollup::Column::ServerId.is_in(s.clone()))
            .exec(txn)
            .await?;
        docker_cleanup_execution::Entity::delete_many()
            .filter(docker_cleanup_execution::Column::ServerId.is_in(s.clone()))
            .exec(txn)
            .await?;
        forward_auth_settings::Entity::delete_many()
            .filter(forward_auth_settings::Column::ServerId.is_in(s.clone()))
            .exec(txn)
            .await?;
        job::Entity::delete_many().filter(job::Column::ServerId.is_in(s)).exec(txn).await?;
    }
    server::Entity::delete_many()
        .filter(server::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;

    // Notification channels and their detail rows.
    if !ids.notifications.is_empty() {
        let notif_ids: Vec<String> =
            ids.notifications.iter().map(|n| n.notification_id.clone()).collect();
        notification_route_channel::Entity::delete_many()
            .filter(notification_route_channel::Column::NotificationId.is_in(notif_ids))
            .exec(txn)
            .await?;
        notification::Entity::delete_many()
            .filter(notification::Column::OrganizationId.eq(org_id))
            .exec(txn)
            .await?;

        let slack_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.slack_id.clone()).collect();
        if !slack_ids.is_empty() {
            slack::Entity::delete_many()
                .filter(slack::Column::SlackId.is_in(slack_ids))
                .exec(txn)
                .await?;
        }
        let telegram_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.telegram_id.clone()).collect();
        if !telegram_ids.is_empty() {
            telegram::Entity::delete_many()
                .filter(telegram::Column::TelegramId.is_in(telegram_ids))
                .exec(txn)
                .await?;
        }
        let discord_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.discord_id.clone()).collect();
        if !discord_ids.is_empty() {
            discord::Entity::delete_many()
                .filter(discord::Column::DiscordId.is_in(discord_ids))
                .exec(txn)
                .await?;
        }
        let email_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.email_id.clone()).collect();
        if !email_ids.is_empty() {
            email_notification::Entity::delete_many()
                .filter(email_notification::Column::EmailId.is_in(email_ids))
                .exec(txn)
                .await?;
        }
        let resend_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.resend_id.clone()).collect();
        if !resend_ids.is_empty() {
            resend::Entity::delete_many()
                .filter(resend::Column::ResendId.is_in(resend_ids))
                .exec(txn)
                .await?;
        }
        let gotify_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.gotify_id.clone()).collect();
        if !gotify_ids.is_empty() {
            gotify::Entity::delete_many()
                .filter(gotify::Column::GotifyId.is_in(gotify_ids))
                .exec(txn)
                .await?;
        }
        let ntfy_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.ntfy_id.clone()).collect();
        if !ntfy_ids.is_empty() {
            ntfy::Entity::delete_many()
                .filter(ntfy::Column::NtfyId.is_in(ntfy_ids))
                .exec(txn)
                .await?;
        }
        let mattermost_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.mattermost_id.clone()).collect();
        if !mattermost_ids.is_empty() {
            mattermost::Entity::delete_many()
                .filter(mattermost::Column::MattermostId.is_in(mattermost_ids))
                .exec(txn)
                .await?;
        }
        let custom_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.custom_id.clone()).collect();
        if !custom_ids.is_empty() {
            custom_notification::Entity::delete_many()
                .filter(custom_notification::Column::CustomId.is_in(custom_ids))
                .exec(txn)
                .await?;
        }
        let lark_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.lark_id.clone()).collect();
        if !lark_ids.is_empty() {
            lark::Entity::delete_many()
                .filter(lark::Column::LarkId.is_in(lark_ids))
                .exec(txn)
                .await?;
        }
        let pushover_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.pushover_id.clone()).collect();
        if !pushover_ids.is_empty() {
            pushover::Entity::delete_many()
                .filter(pushover::Column::PushoverId.is_in(pushover_ids))
                .exec(txn)
                .await?;
        }
        let teams_ids: Vec<String> =
            ids.notifications.iter().filter_map(|n| n.teams_id.clone()).collect();
        if !teams_ids.is_empty() {
            teams::Entity::delete_many()
                .filter(teams::Column::TeamsId.is_in(teams_ids))
                .exec(txn)
                .await?;
        }
    }

    // Git providers and provider-specific rows.
    if !ids.git_provider_ids.is_empty() {
        let gp = ids.git_provider_ids.clone();
        github::Entity::delete_many()
            .filter(github::Column::GitProviderId.is_in(gp.clone()))
            .exec(txn)
            .await?;
        gitlab::Entity::delete_many()
            .filter(gitlab::Column::GitProviderId.is_in(gp.clone()))
            .exec(txn)
            .await?;
        bitbucket::Entity::delete_many()
            .filter(bitbucket::Column::GitProviderId.is_in(gp.clone()))
            .exec(txn)
            .await?;
        gitea::Entity::delete_many()
            .filter(gitea::Column::GitProviderId.is_in(gp))
            .exec(txn)
            .await?;
    }
    git_provider::Entity::delete_many()
        .filter(git_provider::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;

    // Remaining org-scoped tables.
    cloud_provider_token::Entity::delete_many()
        .filter(cloud_provider_token::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    cloud_init_script::Entity::delete_many()
        .filter(cloud_init_script::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    ssh_key::Entity::delete_many()
        .filter(ssh_key::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    registry::Entity::delete_many()
        .filter(registry::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    destination::Entity::delete_many()
        .filter(destination::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    certificate::Entity::delete_many()
        .filter(certificate::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    network::Entity::delete_many()
        .filter(network::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    dns_provider::Entity::delete_many()
        .filter(dns_provider::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    vault_provider::Entity::delete_many()
        .filter(vault_provider::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    telemetry_provider::Entity::delete_many()
        .filter(telemetry_provider::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    ai::Entity::delete_many().filter(ai::Column::OrganizationId.eq(org_id)).exec(txn).await?;
    tag::Entity::delete_many().filter(tag::Column::OrganizationId.eq(org_id)).exec(txn).await?;
    custom_role::Entity::delete_many()
        .filter(custom_role::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    organization_role::Entity::delete_many()
        .filter(organization_role::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    let org_sso_provider_ids: Vec<String> = sso_provider::Entity::find()
        .filter(sso_provider::Column::OrganizationId.eq(org_id))
        .all(txn)
        .await?
        .into_iter()
        .map(|p| p.provider_id)
        .collect();
    if !org_sso_provider_ids.is_empty() {
        use oxploy_infra::db::entities::{saml_pending_request, saml_replay_entry};
        saml_pending_request::Entity::delete_many()
            .filter(saml_pending_request::Column::ProviderId.is_in(org_sso_provider_ids.clone()))
            .exec(txn)
            .await?;
        saml_replay_entry::Entity::delete_many()
            .filter(saml_replay_entry::Column::ProviderId.is_in(org_sso_provider_ids))
            .exec(txn)
            .await?;
    }
    sso_provider::Entity::delete_many()
        .filter(sso_provider::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;
    scim_provider::Entity::delete_many()
        .filter(scim_provider::Column::OrganizationId.eq(org_id))
        .exec(txn)
        .await?;

    Ok(())
}

/// Preview every resource that will be removed if the organization is deleted (IAM-030).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/organizations/{id}/delete-preview",
    operation_id = "organization_preview_organization_deletion",
    tag = "organization",
    params(("id" = String, Path)),
    responses((status = OK, body = OrganizationDeletionPreview)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn preview_organization_deletion(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OrganizationDeletionPreview>, ApiError> {
    require_org_owner_or_admin_read(&auth, &state, &id).await?;

    use oxploy_infra::db::entities::organization as org_entity;
    let org = org_entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    let (preview, _) = collect_organization_deletion_data(&state.db, &org).await?;
    Ok(Json(preview))
}

/// Delete an organization and clean up all of its Oxploy records in one
/// transaction (IAM-030, owner/admin only).
///
/// Requires `confirm_name` matching the organization's exact name. Nothing is
/// stopped on remote servers; all projects, environments, applications,
/// composes, databases, servers, keys, registries, providers, notifications,
/// schedules, memberships, and invitations owned by the organization are
/// removed from Oxploy.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/organizations/{id}",
    operation_id = "organization_delete_organization",
    tag = "organization",
    params(("id" = String, Path)),
    request_body = DeleteOrganizationRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DeleteOrganizationRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_org_owner_or_admin(&auth, &state, &id).await?;
    body.validate()?;

    // Admins bypass require_org_owner_or_admin's lookup, so the existence
    // check here is what guarantees 404 (not ok:true) on a missing id.
    use oxploy_infra::db::entities::{invitation, member, organization, session};
    let org = organization::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;

    if body.confirm_name.trim() != org.name {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "confirm_name".to_owned(),
                vec![format!("must match the organization name \"{}\"", org.name)],
            ))
            .collect(),
        });
    }

    let txn = state.db.begin().await?;
    let (preview, ids) = collect_organization_deletion_data(&txn, &org).await?;

    purge_project_subtree(&txn, &id, &ids).await?;
    purge_org_infra_and_channels(&txn, &id, &ids).await?;

    // Clear active_organization_id on every session pointing at this org, and
    // revoke other members' sessions bound to it.
    session::Entity::update_many()
        .col_expr(session::Column::ActiveOrganizationId, Expr::value(Option::<String>::None))
        .filter(session::Column::ActiveOrganizationId.eq(&id))
        .exec(&txn)
        .await?;
    let other_member_ids: Vec<String> =
        ids.member_user_ids.into_iter().filter(|uid| uid != &auth.user_id()).collect();
    if !other_member_ids.is_empty() {
        session::Entity::update_many()
            .col_expr(session::Column::IsRevoked, Expr::value(true))
            .filter(session::Column::UserId.is_in(other_member_ids))
            .filter(session::Column::IsRevoked.eq(false))
            .exec(&txn)
            .await?;
    }

    member::Entity::delete_many().filter(member::Column::OrganizationId.eq(&id)).exec(&txn).await?;
    invitation::Entity::delete_many()
        .filter(invitation::Column::OrganizationId.eq(&id))
        .exec(&txn)
        .await?;
    organization::Entity::delete_by_id(id.clone()).exec(&txn).await?;
    txn.commit().await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "owner",
        "organization.delete",
        "organization",
        Some(&id),
        Some(&org.name),
        None,
    )
    .await;

    Ok(Json(serde_json::json!({
        "ok": true,
        "deleted": preview,
    })))
}

/// Set the caller's default (active on login) organization.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/organizations/{id}/set-default",
    operation_id = "organization_set_default_organization",
    tag = "organization",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    get,
    path = "/organizations/mine",
    operation_id = "organization_list_my_organizations",
    tag = "organization",
    responses((status = OK, body = Vec<OrganizationResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    post,
    path = "/organizations/{id}/activate",
    operation_id = "organization_activate_organization",
    tag = "organization",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
            // Sealed at rest (P15.S03); a row stored before reads as it is.
            password: crate::crypto::decrypt_value(
                state.encryption_key.as_deref(),
                &config.password,
            )
            .map_err(|e| format!("email password: {e}"))?,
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
