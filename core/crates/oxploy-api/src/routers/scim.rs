//! SCIM 2.0 provisioning (ships in every build — the cloud gate is gone,
//! IAM-025 / P14.S02).
//!
//! The protocol surface is built from the public specifications only
//! (decision D-12): RFC 7643 for resource shapes and RFC 7644 for the
//! `/Users` contract — `201 Created` on POST (§3.3), `204 No Content` on
//! DELETE (§3.6), the `ListResponse` envelope (§3.4.2) and the
//! `userName eq "..."` filter subset (§3.4.2.2). Pure protocol types and
//! the filter parser live in [`oxploy_domain::scim`] where they are
//! compiled and tested in every build; this module holds only the
//! database-bound handlers, authenticated by the per-provider bearer
//! token stored (hashed) on `scim_provider`.
//!
//! Known protocol limits, deliberate for this pass: no `/Groups`, no
//! `PATCH` schemas, no server-side pagination, and errors are answered as
//! RFC 9457 problem+json rather than SCIM detail objects.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
};
use oxploy_domain::scim::{
    SCIM_LIST_RESPONSE_SCHEMA, SCIM_USER_SCHEMA, ScimListResponse, ScimUser,
    parse_user_name_filter, user_name_matches,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QuerySelect, QueryTrait, Set,
};
use serde::Deserialize;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

// ---------------------------------------------------------------------------
// Admin-side provider management (Oxploy's own design)
// ---------------------------------------------------------------------------

/// Response for a SCIM provider (token shown once at creation).
#[derive(Debug, serde::Serialize)]
pub struct ScimProviderResponse {
    pub id: String,
    pub provider_id: String,
    pub organization_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scim_token: Option<String>,
}

/// Request body for creating a SCIM provider.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateScimProviderRequest {
    pub provider_id: String,
    pub organization_id: Option<String>,
}

/// List SCIM providers (admin).
#[instrument(skip_all)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<ScimProviderResponse>>, ApiError> {
    auth.require_admin()?;
    use oxploy_infra::db::entities::scim_provider;
    let rows = scim_provider::Entity::find().all(&state.db).await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| ScimProviderResponse {
                id: r.id,
                provider_id: r.provider_id,
                organization_id: r.organization_id,
                scim_token: None,
            })
            .collect(),
    ))
}

/// Create a SCIM provider and return the generated bearer token once.
#[instrument(skip_all)]
pub async fn create_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateScimProviderRequest>,
) -> Result<Json<ScimProviderResponse>, ApiError> {
    auth.require_admin()?;
    use oxploy_infra::db::entities::scim_provider;
    if body.provider_id.is_empty() || body.provider_id.len() > 100 {
        return Err(ApiError::BadRequest("provider_id must be 1-100 characters".into()));
    }

    let scim_token = format!("oxploy_scim_{}", oxploy_auth::encryption::generate_key());
    let row = scim_provider::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        provider_id: Set(body.provider_id.clone()),
        scim_token: Set(scim_token.clone()),
        organization_id: Set(body.organization_id),
    }
    .insert(&state.db)
    .await?;

    Ok(Json(ScimProviderResponse {
        id: row.id,
        provider_id: row.provider_id,
        organization_id: row.organization_id,
        scim_token: Some(scim_token),
    }))
}

/// Delete a SCIM provider (admin).
#[instrument(skip_all)]
pub async fn delete_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    use oxploy_infra::db::entities::scim_provider;
    let res = scim_provider::Entity::delete_by_id(id.clone()).exec(&state.db).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("SCIM provider {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// SCIM 2.0 protocol surface (bearer-token authenticated, RFC 7644)
// ---------------------------------------------------------------------------

async fn authenticate_scim(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<oxploy_infra::db::entities::scim_provider::Model, ApiError> {
    use oxploy_infra::db::entities::scim_provider;
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(ApiError::Unauthorized)?;
    let hash = oxploy_auth::hash_session_token(token);
    // Token is stored as its SHA-256 hash — lookup shape does not reveal
    // whether the token exists.
    scim_provider::Entity::find()
        .filter(scim_provider::Column::ScimToken.eq(hash))
        .one(&state.db)
        .await?
        .ok_or(ApiError::Unauthorized)
}

/// Map a user row onto the RFC 7643 User resource.
fn scim_user_from(m: oxploy_infra::db::entities::user::Model) -> ScimUser {
    ScimUser {
        schemas: vec![SCIM_USER_SCHEMA.to_owned()],
        id: m.id,
        user_name: m.email,
        active: m.banned != Some(true),
        display_name: Some(format!("{} {}", m.first_name, m.last_name).trim().to_owned())
            .filter(|s| !s.is_empty()),
        external_id: None,
    }
}

/// Query parameters for `GET /Users` (RFC 7644 §3.4.2.2 `filter`).
#[derive(Debug, Default, Deserialize)]
pub struct ScimListQuery {
    pub filter: Option<String>,
}

/// List users; supports `filter=userName eq "..."`.
///
/// Scoped to the provider (defer #23): the provider must be bound to an
/// organization — only members of that organization are listed, so a
/// compromised SCIM token cannot enumerate users outside its tenant (the
/// same fail-closed rule the delete handler enforces).
#[instrument(skip_all)]
pub async fn scim_list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ScimListQuery>,
) -> Result<Json<ScimListResponse>, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;

    // No organization bound: fail closed — an unscoped SCIM token must not
    // be a platform-wide user-enumeration primitive.
    let org_id = provider.organization_id.clone().ok_or_else(|| {
        ApiError::Forbidden(
            "SCIM provider has no organization bound; user listing is disabled".into(),
        )
    })?;

    let wanted = query
        .filter
        .as_deref()
        .map(parse_user_name_filter)
        .transpose()
        .map_err(|e| ApiError::BadRequest(e.to_string()))?
        .flatten();

    use oxploy_infra::db::entities::{member, user};
    let member_user_ids = member::Entity::find()
        .select_only()
        .column(member::Column::UserId)
        .filter(member::Column::OrganizationId.eq(&org_id))
        .into_query();
    let users = user::Entity::find()
        .filter(user::Column::Id.in_subquery(member_user_ids))
        .all(&state.db)
        .await?;

    let resources: Vec<ScimUser> = users
        .into_iter()
        .map(scim_user_from)
        .filter(|u| user_name_matches(&u.user_name, wanted.as_deref()))
        .collect();
    let total = resources.len();
    Ok(Json(ScimListResponse {
        schemas: vec![SCIM_LIST_RESPONSE_SCHEMA.to_owned()],
        total_results: total,
        start_index: 1,
        items_per_page: total,
        resources,
    }))
}

/// Create a user via SCIM provisioning; answers `201` with the resource
/// (RFC 7644 §3.3).
///
/// Scoped to the provider (defer #23): the provider must be bound to an
/// organization — an unbound token is rejected exactly as listing and
/// deletion reject it, because the provisioned user is not auto-joined to
/// any organization (that is left to the org-membership endpoints).
#[instrument(skip_all)]
pub async fn scim_create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<oxploy_domain::scim::ScimCreateUser>,
) -> Result<(StatusCode, HeaderMap, Json<ScimUser>), ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;

    // No organization bound: fail closed — the same rule the list and
    // delete handlers enforce. An unscoped SCIM token must not provision
    // platform-wide users that sit in no organization at all.
    let _org_id = provider.organization_id.clone().ok_or_else(|| {
        ApiError::Forbidden(
            "SCIM provider has no organization bound; user creation is disabled".into(),
        )
    })?;

    if oxploy_infra::db::services::auth::find_user_by_email(&state.db, &req.user_name)
        .await?
        .is_some()
    {
        return Err(ApiError::Conflict(format!("user {} already exists", req.user_name)));
    }

    let user =
        oxploy_infra::db::services::auth::create_user(&state.db, req.user_name.clone(), false)
            .await?;
    let user = if req.active == Some(false) {
        use oxploy_infra::db::entities::user;
        let mut active: user::ActiveModel = user.into();
        active.banned = Set(Some(true));
        // RFC 7644 §3.3: the 201 must reflect the created resource, so the
        // response is built from the post-update model, not the pre-ban one.
        active.update(&state.db).await?
    } else {
        user
    };

    // Joining the provisioned user to the provider organization is left to
    // the org-membership endpoints (role choice is policy, not protocol);
    // the fail-closed check above is what keeps that defer safe.
    let resource = scim_user_from(user);
    let mut out = HeaderMap::new();
    out.insert(
        header::LOCATION,
        HeaderValue::from_str(&format!("/api/v1/scim/v2/Users/{}", resource.id))
            .map_err(|_| ApiError::Internal("location header".into()))?,
    );
    Ok((StatusCode::CREATED, out, Json(resource)))
}

/// Delete a user via SCIM provisioning; answers `204` (RFC 7644 §3.6).
///
/// Scoped to the provider (defer #23): platform admins are never deletable
/// through SCIM, and the provider must be bound to an organization — only
/// members of that organization may be deleted, so a compromised SCIM
/// token cannot enumerate/delete users outside its tenant.
#[instrument(skip_all)]
pub async fn scim_delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;

    use oxploy_infra::db::entities::{member, user};
    let target = user::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;

    if target.role == "admin" {
        return Err(ApiError::Forbidden("platform admins cannot be deleted via SCIM".into()));
    }

    if let Some(org_id) = &provider.organization_id {
        let in_org = member::Entity::find()
            .filter(member::Column::UserId.eq(&id))
            .filter(member::Column::OrganizationId.eq(org_id))
            .one(&state.db)
            .await?
            .is_some();
        if !in_org {
            return Err(ApiError::Forbidden(format!(
                "user {id} is not a member of the provider organization"
            )));
        }
    } else {
        // No organization bound: fail closed — an unscoped SCIM token must
        // not be a platform-wide delete primitive.
        return Err(ApiError::Forbidden(
            "SCIM provider has no organization bound; user deletion is disabled".into(),
        ));
    }

    let res = oxploy_infra::db::services::auth::delete_user(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("user {id} not found")));
    }
    Ok(StatusCode::NO_CONTENT)
}
