//! SCIM 2.0 provisioning (ships in every build — the cloud gate is gone,
//! IAM-025 / P14.S02).
//!
//! The protocol surface is built from the public specifications only
//! (decision D-12): RFC 7643 for resource shapes and RFC 7644 for the
//! `/Users` and `/Groups` contracts — `201 Created` on POST (§3.3),
//! `200` + resource on GET (§3.4.1), `204 No Content` on DELETE (§3.6),
//! the `ListResponse` envelope (§3.4.2), the `userName eq` filter subset
//! (§3.4.2.2), pagination (§3.4.2.4) and the PATCH `members` subset for
//! Groups (§3.5.2). Pure protocol types, the filter parser and the
//! pagination math live in [`oxploy_domain::scim`] where they are
//! compiled and tested in every build; this module holds only the
//! database-bound handlers, authenticated by the per-provider bearer
//! token stored (hashed) on `scim_provider`.
//!
//! Design mapping (P14.S07): a SCIM Group IS an organization role — the
//! grantable set is exactly `admin` and `member` (`owner` is transfer-only).
//! Deprovisioning (`DELETE /Users/{id}`) disables the user with a
//! permanent ban and revokes their live sessions instead of dropping the
//! row. RFC 7644 §3.6 still holds for that resource: it answers `404` and
//! is left out of every query from then on, and its `userName` no longer
//! counts in conflict calculation — creating it again reactivates the
//! account. `PUT /Users/{id}` (§3.5.1) replaces `active`.
//!
//! Known protocol limits, deliberate: no PATCH on Users, no
//! `/ServiceProviderConfig` discovery, only the `userName eq` filter, and
//! errors are answered as RFC 9457 problem+json rather than SCIM detail
//! objects. Each limit answers 4xx/404 honestly, never a fake success.

#![allow(missing_docs)]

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
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, QueryTrait, Set, TransactionTrait,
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
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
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
#[derive(utoipa::ToSchema)]
pub struct CreateScimProviderRequest {
    pub provider_id: String,
    pub organization_id: Option<String>,
}

/// List SCIM providers (admin).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/scim/providers",
    operation_id = "scim_list_providers",
    tag = "scim",
    responses((status = OK, body = Vec<ScimProviderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<ScimProviderResponse>>, ApiError> {
    auth.require_admin()?;
    use oxploy_infra::db::entities::scim_provider;
    let rows = scim_provider::Entity::find().all(&state.db).await?;
    Ok(Json(
        rows.into_iter()
            .filter(|r| {
                auth.is_platform_admin()
                    || crate::tenancy::sees_org(&auth, r.organization_id.as_deref())
            })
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
///
/// The row stores the token's SHA-256 hash — exactly what
/// [`authenticate_scim`] looks up — so the plaintext exists only in this
/// one response (P14.S07: the previous handler stored the plaintext, and
/// the hashed lookup could never match an admin-created token).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/scim/providers",
    operation_id = "scim_create_provider",
    tag = "scim",
    request_body = CreateScimProviderRequest,
    responses((status = CREATED, body = ScimProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateScimProviderRequest>,
) -> Result<(StatusCode, HeaderMap, Json<ScimProviderResponse>), ApiError> {
    auth.require_admin()?;
    match body.organization_id.as_deref() {
        Some(id) if !auth.is_platform_admin() => {
            crate::tenancy::require_org(&auth, Some(id), "organization")?;
        }
        Some(_) => {}
        None => crate::tenancy::require_operator(&auth, &state.db).await?,
    }
    use oxploy_infra::db::entities::scim_provider;
    if body.provider_id.is_empty() || body.provider_id.len() > 100 {
        return Err(ApiError::BadRequest("provider_id must be 1-100 characters".into()));
    }

    let scim_token = format!("oxploy_scim_{}", oxploy_auth::encryption::generate_key());
    let row = scim_provider::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        provider_id: Set(body.provider_id.clone()),
        scim_token: Set(oxploy_auth::hash_session_token(&scim_token)),
        organization_id: Set(body.organization_id),
    }
    .insert(&state.db)
    .await?;

    let mut out = HeaderMap::new();
    out.insert(
        header::LOCATION,
        HeaderValue::from_str(&format!("/api/v1/scim/providers/{}", row.id))
            .map_err(|_| ApiError::Internal("location header".into()))?,
    );
    Ok((
        StatusCode::CREATED,
        out,
        Json(ScimProviderResponse {
            id: row.id,
            provider_id: row.provider_id,
            organization_id: row.organization_id,
            scim_token: Some(scim_token),
        }),
    ))
}

/// Delete a SCIM provider (admin).
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/scim/providers/{id}",
    operation_id = "scim_delete_provider",
    tag = "scim",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    use oxploy_infra::db::entities::scim_provider;
    let row = scim_provider::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SCIM provider {id} not found")))?;
    if !auth.is_platform_admin() {
        crate::tenancy::require_org(&auth, row.organization_id.as_deref(), "SCIM provider")?;
    }
    let res = scim_provider::Entity::delete_by_id(id.clone()).exec(&state.db).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("SCIM provider {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// SCIM 2.0 protocol surface (bearer-token authenticated, RFC 7644)
// ---------------------------------------------------------------------------

/// The organization roles a SCIM provider may grant (`Groups` map to
/// roles, this step's Do text). `owner` is excluded: ownership is
/// transferred through the organization endpoints, never provisioned by
/// an IdP.
const SCIM_GRANTABLE_ROLES: [&str; 2] = ["admin", "member"];

/// The ban reason deprovisioning sets. It marks the account as the RFC
/// 7644 §3.6 "deleted resource", and it is the only ban provisioning may
/// ever lift: one an administrator set with any other reason is not SCIM's.
const SCIM_DEPROVISION_REASON: &str = "deprovisioned via SCIM";

/// Is this account one a SCIM provider deprovisioned? Disabled through
/// `active: false` it is not: that resource still exists, merely inactive.
fn is_deprovisioned(m: &oxploy_infra::db::entities::user::Model) -> bool {
    m.banned == Some(true) && m.ban_reason.as_deref() == Some(SCIM_DEPROVISION_REASON)
}

/// Refuse to disable a platform admin or the organization owner through
/// SCIM; they are never switched off by a provider's token.
async fn ensure_not_protected(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    target: &oxploy_infra::db::entities::user::Model,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::organization;
    if target.role == "admin" {
        return Err(ApiError::Forbidden("platform admins cannot be deprovisioned via SCIM".into()));
    }
    let org = organization::Entity::find_by_id(org_id)
        .one(db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {org_id} not found")))?;
    if org.owner_id == target.id {
        return Err(ApiError::Forbidden(
            "the organization owner cannot be deprovisioned via SCIM".into(),
        ));
    }
    Ok(())
}

/// The provider organization's member `id`, or `404`.
///
/// One rule for every read and replace of a user: only members of the
/// provider organization exist for its token (anyone else is a `404`,
/// never a cross-tenant read), and so does only an account that is not
/// deprovisioned (RFC 7644 §3.6).
async fn provisioned_member(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    id: &str,
) -> Result<oxploy_infra::db::entities::user::Model, ApiError> {
    use oxploy_infra::db::entities::{member, user};
    let missing = || ApiError::NotFound(format!("user {id} not found"));
    let in_org = member::Entity::find()
        .filter(member::Column::UserId.eq(id))
        .filter(member::Column::OrganizationId.eq(org_id))
        .one(db)
        .await?
        .is_some();
    if !in_org {
        return Err(missing());
    }
    let target = user::Entity::find_by_id(id).one(db).await?.ok_or_else(missing)?;
    if is_deprovisioned(&target) {
        return Err(missing());
    }
    Ok(target)
}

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

/// The provider's bound organization, or 403.
///
/// Every protocol handler fails closed without one, so an unscoped token
/// is never a platform-wide primitive (P14.S02 audit rule).
fn require_bound_org(
    provider: &oxploy_infra::db::entities::scim_provider::Model,
) -> Result<String, ApiError> {
    provider.organization_id.clone().ok_or_else(|| {
        ApiError::Forbidden(
            "SCIM provider has no organization bound; this operation is disabled".into(),
        )
    })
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

/// Query parameters for `GET /Users`/`GET /Groups`.
///
/// `filter` is RFC 7644 §3.4.2.2, `startIndex`/`count` §3.4.2.4. The
/// numbers parse as `i64` so negative values stay reachable — the RFC
/// defines their meaning instead of rejecting them.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ScimListQuery {
    pub filter: Option<String>,
    #[serde(rename = "startIndex", alias = "start_index")]
    pub start_index: Option<i64>,
    pub count: Option<i64>,
}

/// List users; supports `filter=userName eq "..."` (§3.4.2.2) and
/// pagination (§3.4.2.4).
///
/// Scoped to the provider: the provider must be bound to an organization —
/// only members of that organization are listed, so a compromised SCIM
/// token cannot enumerate users outside its tenant. Rows are ordered by id
/// so pages are stable across requests.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/scim/v2/Users",
    operation_id = "scim_scim_list_users",
    tag = "scim",
    params(ScimListQuery),
    responses((status = OK, body = Object)),
)]
pub async fn scim_list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ScimListQuery>,
) -> Result<Json<ScimListResponse>, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;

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
        .order_by_asc(user::Column::Id)
        .all(&state.db)
        .await?;

    let matched: Vec<ScimUser> = users
        .into_iter()
        .filter(|m| !is_deprovisioned(m))
        .map(scim_user_from)
        .filter(|u| user_name_matches(&u.user_name, wanted.as_deref()))
        .collect();
    let page = oxploy_domain::scim::paginate(matched, query.start_index, query.count);
    Ok(Json(ScimListResponse {
        schemas: vec![SCIM_LIST_RESPONSE_SCHEMA.to_owned()],
        total_results: page.total_results,
        start_index: page.start_index,
        items_per_page: page.items_per_page,
        resources: page.items,
    }))
}

/// Retrieve one user by id (RFC 7644 §3.4.1). Organization-scoped like the
/// list: a user outside the provider organization is a 404, never a
/// cross-tenant read.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/scim/v2/Users/{id}",
    operation_id = "scim_scim_get_user",
    tag = "scim",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn scim_get_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ScimUser>, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;

    let target = provisioned_member(&state.db, &org_id, &id).await?;
    Ok(Json(scim_user_from(target)))
}

/// Validate a provisioning `userName` (final-audit fix).
///
/// `userName` is written verbatim into the account's `email` column, so the
/// admin-side registration rule applies here too (`RegisterRequest`:
/// `#[garde(email, length(min = 1, max = 255))]`): an empty, oversized or
/// non-email value is a 400 before anything is written — the previous
/// handler passed `req.user_name` straight through, so an empty string or a
/// megabyte of garbage landed in `user.email`.
fn validate_provisioning_user_name(user_name: &str) -> Result<(), ApiError> {
    let chars = user_name.chars().count();
    if chars == 0 || chars > 255 {
        return Err(ApiError::BadRequest(
            "userName must be 1-255 characters (it becomes the account's email)".into(),
        ));
    }
    garde::rules::email::apply(&user_name, ())
        .map_err(|_| ApiError::BadRequest("userName must be the user's email address".into()))?;
    Ok(())
}

/// Create a user via SCIM provisioning; answers `201` with the resource
/// (RFC 7644 §3.3).
///
/// The user is joined to the provider organization as a plain member —
/// group/role assignment moves them later — so the provider's own queries
/// can see what it provisioned.
///
/// The user row, the optional ban and the membership insert run in ONE
/// transaction (final-audit fix): `create_user` used to commit first and
/// the membership insert ran bare, so a failed insert stranded a user row
/// with no member row — re-creating hit the 409, the member-scoped list
/// could not see them, and deprovisioning answered 403 for a non-member,
/// wedging the account permanently via SCIM.
///
/// Creating a `userName` this provider deprovisioned earlier brings that
/// account back instead of the `409` a live duplicate answers (RFC 7644
/// §3.6: a deleted resource is not in conflict calculation). The kept
/// membership row is the record of who disabled it, so a provider reactivates
/// only accounts it deprovisioned itself, and a returning account starts as
/// a plain member, like a fresh one.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/scim/v2/Users",
    operation_id = "scim_scim_create_user",
    tag = "scim",
    request_body = Object,
    responses((status = CREATED, body = Object)),
)]
pub async fn scim_create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<oxploy_domain::scim::ScimCreateUser>,
) -> Result<(StatusCode, HeaderMap, Json<ScimUser>), ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;

    validate_provisioning_user_name(&req.user_name)?;

    use oxploy_infra::db::entities::{member, user};
    let reactivate =
        match oxploy_infra::db::services::auth::find_user_by_email(&state.db, &req.user_name)
            .await?
        {
            None => None,
            Some(row) if is_deprovisioned(&row) => {
                let disabled_here = member::Entity::find()
                    .filter(member::Column::UserId.eq(&row.id))
                    .filter(member::Column::OrganizationId.eq(&org_id))
                    .one(&state.db)
                    .await?
                    .is_some();
                if disabled_here {
                    Some(row)
                } else {
                    return Err(ApiError::Conflict(format!(
                        "user {} already exists",
                        req.user_name
                    )));
                }
            }
            Some(_) => {
                return Err(ApiError::Conflict(format!("user {} already exists", req.user_name)));
            }
        };

    let txn = state.db.begin().await?;
    let created = async {
        let user = if let Some(row) = reactivate {
            let mut active: user::ActiveModel = row.into();
            active.banned = Set(None);
            active.ban_reason = Set(None);
            active.ban_expires = Set(None);
            let user = active.update(&txn).await?;
            set_member_role(&txn, &org_id, &user.id, "member").await?;
            user
        } else {
            let user =
                oxploy_infra::db::services::auth::create_user(&txn, req.user_name.clone(), false)
                    .await?;
            insert_member_row(&txn, &org_id, &user.id, "member").await?;
            user
        };
        let user = if req.active == Some(false) {
            let mut active: user::ActiveModel = user.into();
            active.banned = Set(Some(true));
            // RFC 7644 §3.3: the 201 must reflect the created resource, so the
            // response is built from the post-update model, not the pre-ban one.
            active.update(&txn).await?
        } else {
            user
        };
        Ok::<_, ApiError>(user)
    }
    .await;
    let user = match created {
        Ok(user) => {
            txn.commit().await?;
            user
        }
        Err(err) => {
            txn.rollback().await?;
            return Err(err);
        }
    };

    let resource = scim_user_from(user);
    let mut out = HeaderMap::new();
    out.insert(
        header::LOCATION,
        HeaderValue::from_str(&format!("/api/v1/scim/v2/Users/{}", resource.id))
            .map_err(|_| ApiError::Internal("location header".into()))?,
    );
    Ok((StatusCode::CREATED, out, Json(resource)))
}

/// Deprovision a user (RFC 7644 §3.6 answers `204`).
///
/// This server DISABLES the user — a permanent ban, the row kept for
/// audit — and ends their sessions by revoking every live one, so the next
/// request with an old cookie fails auth immediately.
///
/// Guards: platform admins and the organization owner are never
/// deprovisioned through SCIM, only members of the provider organization
/// are reachable, and an unbound provider fails closed.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/scim/v2/Users/{id}",
    operation_id = "scim_scim_delete_user",
    tag = "scim",
    params(("id" = String, Path)),
    responses((status = OK)),
)]
pub async fn scim_delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;

    use oxploy_infra::db::entities::{member, user};
    let target = user::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("user {id} not found")))?;
    // RFC 7644 §3.6: every operation on a deleted resource answers 404,
    // a repeated DELETE included.
    if is_deprovisioned(&target) {
        return Err(ApiError::NotFound(format!("user {id} not found")));
    }
    ensure_not_protected(&state.db, &org_id, &target).await?;
    let in_org = member::Entity::find()
        .filter(member::Column::UserId.eq(&id))
        .filter(member::Column::OrganizationId.eq(&org_id))
        .one(&state.db)
        .await?
        .is_some();
    if !in_org {
        return Err(ApiError::Forbidden(format!(
            "user {id} is not a member of the provider organization"
        )));
    }

    let txn = state.db.begin().await?;
    let mut active: user::ActiveModel = target.into();
    active.banned = Set(Some(true));
    active.ban_reason = Set(Some(SCIM_DEPROVISION_REASON.to_owned()));
    active.ban_expires = Set(None);
    active.update(&txn).await?;
    oxploy_infra::db::services::auth::revoke_user_sessions(&txn, &id).await?;
    txn.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Replace a user (RFC 7644 §3.5.1); answers `200` with the resource.
///
/// `active` is the one mutable attribute this server keeps for a provisioned
/// account, so it is what PUT replaces. `active: false` disables the account
/// and ends its sessions, under deprovisioning's guards — but the resource
/// stays, listed and retrievable as inactive. `active: true` lifts that
/// disable only: a ban carrying a reason was an administrator's, and the
/// response reports the account as it then is. An omitted `active` is left
/// alone. `userName` is the account's sign-in address and cannot be renamed
/// through SCIM: a different value is a `400`. `name`, `displayName`,
/// `emails` and `externalId` are accepted and not stored, as on create.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/scim/v2/Users/{id}",
    operation_id = "scim_scim_put_user",
    tag = "scim",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
)]
pub async fn scim_put_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<oxploy_domain::scim::ScimCreateUser>,
) -> Result<Json<ScimUser>, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;

    let target = provisioned_member(&state.db, &org_id, &id).await?;
    if req.user_name != target.email {
        return Err(ApiError::BadRequest(
            "userName cannot be changed through SCIM: it is the account's sign-in address".into(),
        ));
    }
    let disabling = req.active == Some(false);
    if disabling {
        ensure_not_protected(&state.db, &org_id, &target).await?;
    }

    let mut after = target.clone();
    if disabling {
        if after.banned != Some(true) {
            after.banned = Some(true);
            after.ban_expires = None;
        }
    } else if req.active == Some(true) && after.banned == Some(true) && after.ban_reason.is_none() {
        after.banned = None;
        after.ban_expires = None;
    }

    let txn = state.db.begin().await?;
    if after.banned != target.banned || after.ban_expires != target.ban_expires {
        // An explicit column update: an ActiveModel built from the loaded
        // row did not persist these two columns (found by the P14.S07 wire
        // test: PUT answered active:false but GET still read active:true).
        use oxploy_infra::db::entities::user;
        user::Entity::update_many()
            .col_expr(user::Column::Banned, sea_orm::sea_query::Expr::value(after.banned))
            .col_expr(user::Column::BanExpires, sea_orm::sea_query::Expr::value(after.ban_expires))
            .filter(user::Column::Id.eq(id.as_str()))
            .exec(&txn)
            .await?;
    }
    if disabling {
        oxploy_infra::db::services::auth::revoke_user_sessions(&txn, &id).await?;
    }
    txn.commit().await?;
    Ok(Json(scim_user_from(after)))
}

// ---------------------------------------------------------------------------
// Groups (RFC 7643 §4.2) mapped to organization roles
// ---------------------------------------------------------------------------

/// Insert a membership row (defaults mirror `organization.rs
/// create_member_row`, which needs a transaction).
async fn insert_member_row(
    db: &impl ConnectionTrait,
    org_id: &str,
    user_id: &str,
    role: &str,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::member;
    member::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(org_id.to_owned()),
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
    .await?;
    Ok(())
}

/// Build the Group resource for one role: the organization's member rows
/// holding it, with each member's user display name. A deprovisioned
/// account is no longer a member of any group (RFC 7644 §3.6).
async fn group_for_role(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    role: &str,
) -> Result<oxploy_domain::scim::ScimGroup, ApiError> {
    use oxploy_infra::db::entities::{member, user};
    let rows = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(org_id))
        .filter(member::Column::Role.eq(role))
        .order_by_asc(member::Column::UserId)
        .all(db)
        .await?;
    let user_ids: Vec<String> = rows.iter().map(|m| m.user_id.clone()).collect();
    let users = if user_ids.is_empty() {
        Vec::new()
    } else {
        user::Entity::find().filter(user::Column::Id.is_in(user_ids)).all(db).await?
    };
    let display_of = |uid: &str| -> Option<String> {
        users
            .iter()
            .find(|u| u.id == uid)
            .map(|u| format!("{} {}", u.first_name, u.last_name).trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    Ok(oxploy_domain::scim::ScimGroup {
        schemas: vec![oxploy_domain::scim::SCIM_GROUP_SCHEMA.to_owned()],
        id: role.to_owned(),
        display_name: role.to_owned(),
        members: rows
            .into_iter()
            .filter(|m| !users.iter().any(|u| u.id == m.user_id && is_deprovisioned(u)))
            .map(|m| {
                let display = display_of(&m.user_id);
                oxploy_domain::scim::ScimGroupMember { value: m.user_id, display }
            })
            .collect(),
    })
}

/// List the role groups of the provider organization (RFC 7644 §3.4.2
/// envelope, §3.4.2.4 pagination). Both grantable roles always exist — a
/// role bucket exists even when empty; `owner` rows are not a group.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/scim/v2/Groups",
    operation_id = "scim_scim_list_groups",
    tag = "scim",
    params(ScimListQuery),
    responses((status = OK, body = Object)),
)]
pub async fn scim_list_groups(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ScimListQuery>,
) -> Result<Json<oxploy_domain::scim::ScimGroupListResponse>, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;
    if query.filter.is_some() {
        return Err(ApiError::BadRequest(
            "unsupported SCIM filter (Groups support no filter attributes)".into(),
        ));
    }

    let mut groups = Vec::with_capacity(SCIM_GRANTABLE_ROLES.len());
    for role in SCIM_GRANTABLE_ROLES {
        groups.push(group_for_role(&state.db, &org_id, role).await?);
    }
    let page = oxploy_domain::scim::paginate(groups, query.start_index, query.count);
    Ok(Json(oxploy_domain::scim::ScimGroupListResponse {
        schemas: vec![SCIM_LIST_RESPONSE_SCHEMA.to_owned()],
        total_results: page.total_results,
        start_index: page.start_index,
        items_per_page: page.items_per_page,
        resources: page.items,
    }))
}

/// Resolve a Group id (the role name); unknown or non-grantable ids are
/// 404.
fn grantable_role(id: &str) -> Result<&'static str, ApiError> {
    SCIM_GRANTABLE_ROLES
        .iter()
        .find(|r| **r == id)
        .copied()
        .ok_or_else(|| ApiError::NotFound(format!("group {id} not found")))
}

/// Retrieve one group (RFC 7644 §3.4.1).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/scim/v2/Groups/{id}",
    operation_id = "scim_scim_get_group",
    tag = "scim",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn scim_get_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<oxploy_domain::scim::ScimGroup>, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;
    let role = grantable_role(&id)?;
    Ok(Json(group_for_role(&state.db, &org_id, role).await?))
}

/// Extract the user ids from a PATCH `value` array: entries are member
/// objects (`{"value": "<id>"}`, RFC 7643 §4.2) or plain id strings;
/// anything else is a 400.
fn member_ids_from_value(value: &serde_json::Value) -> Result<Vec<String>, ApiError> {
    let bad = || ApiError::BadRequest("value must be an array of member objects".into());
    let arr = value.as_array().ok_or_else(bad)?;
    let mut ids = Vec::with_capacity(arr.len());
    for entry in arr {
        let id = match entry {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Object(map) => match map.get("value").and_then(|v| v.as_str()) {
                Some(s) => s.to_owned(),
                None => return Err(bad()),
            },
            _ => return Err(bad()),
        };
        ids.push(id);
    }
    Ok(ids)
}

/// Validate every referenced user before applying anything: all must
/// exist, none may be the organization owner, and none may belong to
/// another organization — a provider may add its own members and users
/// with no organization at all (new hires), never another tenant's users.
async fn resolve_group_members(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    ids: &[String],
    owner_id: &str,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::{member, user};
    for id in ids {
        let found = user::Entity::find_by_id(id.as_str()).one(db).await?;
        let Some(found) = found else {
            return Err(ApiError::NotFound(format!("user {id} not found")));
        };
        // A deprovisioned account is a deleted resource: no group operation
        // may touch it (RFC 7644 §3.6).
        if is_deprovisioned(&found) {
            return Err(ApiError::NotFound(format!("user {id} not found")));
        }
        if found.id == owner_id {
            return Err(ApiError::Forbidden(
                "the organization owner's role cannot be changed via SCIM".into(),
            ));
        }
        let foreign = member::Entity::find()
            .filter(member::Column::UserId.eq(id.as_str()))
            .filter(member::Column::OrganizationId.ne(org_id))
            .one(db)
            .await?;
        if foreign.is_some() {
            return Err(ApiError::NotFound(format!("user {id} not found")));
        }
    }
    Ok(())
}

/// Create a group (RFC 7644 §3.3).
///
/// `displayName` selects the role this group grants — the grantable set
/// is the platform's closed role list — and the members in the body join
/// (or move to) that role.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/scim/v2/Groups",
    operation_id = "scim_scim_create_group",
    tag = "scim",
    request_body = Object,
    responses((status = CREATED, body = Object)),
)]
pub async fn scim_create_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<oxploy_domain::scim::ScimCreateGroup>,
) -> Result<(StatusCode, HeaderMap, Json<oxploy_domain::scim::ScimGroup>), ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;
    let role = grantable_role(&req.display_name).map_err(|_| {
        ApiError::BadRequest(format!(
            "displayName must be one of the grantable roles {SCIM_GRANTABLE_ROLES:?} — SCIM groups map to platform roles",
        ))
    })?;

    use oxploy_infra::db::entities::organization;
    let org = organization::Entity::find_by_id(&org_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {org_id} not found")))?;

    let ids: Vec<String> = req.members.iter().map(|m| m.value.clone()).collect();
    resolve_group_members(&state.db, &org_id, &ids, &org.owner_id).await?;
    // One transaction for the whole member set: a database failure midway
    // rolls every earlier promotion back, so the create is all-or-nothing,
    // exactly like the up-front validation above it.
    let txn = state.db.begin().await?;
    let applied = async {
        for id in &ids {
            set_member_role(&txn, &org_id, id, role).await?;
        }
        Ok::<(), ApiError>(())
    }
    .await;
    match applied {
        Ok(()) => txn.commit().await?,
        Err(err) => {
            txn.rollback().await?;
            return Err(err);
        }
    }

    let resource = group_for_role(&state.db, &org_id, role).await?;
    let mut out = HeaderMap::new();
    out.insert(
        header::LOCATION,
        HeaderValue::from_str(&format!("/api/v1/scim/v2/Groups/{role}"))
            .map_err(|_| ApiError::Internal("location header".into()))?,
    );
    Ok((StatusCode::CREATED, out, Json(resource)))
}

/// Create-or-update a membership row to `role`. When the role actually
/// changes, the user's sessions are revoked so the new role takes effect
/// on next authentication (same rule as `organization.rs
/// update_member_role`). Runs on whatever connection it is given — a bare
/// connection or an open transaction (the group handlers apply whole
/// member sets inside one).
async fn set_member_role(
    db: &impl ConnectionTrait,
    org_id: &str,
    user_id: &str,
    role: &str,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::member;
    let existing = member::Entity::find()
        .filter(member::Column::OrganizationId.eq(org_id))
        .filter(member::Column::UserId.eq(user_id))
        .one(db)
        .await?;
    match existing {
        Some(m) if m.role != role => {
            let mut active: member::ActiveModel = m.into();
            active.role = Set(role.to_owned());
            active.update(db).await?;
            oxploy_infra::db::services::auth::revoke_user_sessions(db, user_id).await?;
        }
        Some(_) => {}
        None => insert_member_row(db, org_id, user_id, role).await?,
    }
    Ok(())
}

/// Patch a group's members (RFC 7644 §3.5.2, the `members` subset).
///
/// `add` puts users in the role, `remove` takes them out — out of `admin`
/// back to `member`, out of `member` out of the organization. Every other
/// op/path/value shape is a 400, never a fake success.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/scim/v2/Groups/{id}",
    operation_id = "scim_scim_patch_group",
    tag = "scim",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
)]
pub async fn scim_patch_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(patch): Json<oxploy_domain::scim::ScimPatch>,
) -> Result<Json<oxploy_domain::scim::ScimGroup>, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let org_id = require_bound_org(&provider)?;
    let role = grantable_role(&id)?;

    use oxploy_infra::db::entities::{member, organization};
    let org = organization::Entity::find_by_id(&org_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {org_id} not found")))?;

    // Parse the whole patch before touching anything.
    enum MemberOp {
        Add(Vec<String>),
        Remove(Vec<String>),
    }
    let mut ops = Vec::with_capacity(patch.operations.len());
    for op in &patch.operations {
        use oxploy_domain::scim::ScimPatchOperationType;
        let path_is_members = op.path.as_deref().is_some_and(|p| p.eq_ignore_ascii_case("members"));
        if !path_is_members {
            return Err(ApiError::BadRequest(
                "unsupported PATCH path (only 'members' is implemented for Groups)".into(),
            ));
        }
        let Some(value) = op.value.as_ref() else {
            return Err(ApiError::BadRequest("PATCH members requires a value array".into()));
        };
        let ids = member_ids_from_value(value)?;
        match op.op {
            ScimPatchOperationType::Add => ops.push(MemberOp::Add(ids)),
            ScimPatchOperationType::Remove => ops.push(MemberOp::Remove(ids)),
            ScimPatchOperationType::Replace => {
                return Err(ApiError::BadRequest(
                    "unsupported PATCH op (only add/remove of members is implemented for Groups)"
                        .into(),
                ));
            }
        }
    }

    // Validate every referenced user up front: partial patches corrupt
    // role state, so nothing is applied unless everything resolves — and
    // the application below runs in ONE transaction, so a database failure
    // midway rolls back every user already moved, keeping the promise for
    // storage failures too, not just validation ones.
    let all_ids: Vec<String> = ops
        .iter()
        .flat_map(|o| match o {
            MemberOp::Add(ids) | MemberOp::Remove(ids) => ids.clone(),
        })
        .collect();
    resolve_group_members(&state.db, &org_id, &all_ids, &org.owner_id).await?;

    let txn = state.db.begin().await?;
    let applied = async {
        for op in &ops {
            match op {
                MemberOp::Add(ids) => {
                    for user_id in ids {
                        set_member_role(&txn, &org_id, user_id, role).await?;
                    }
                }
                MemberOp::Remove(ids) => {
                    for user_id in ids {
                        if role == "admin" {
                            // Demotion: admins fall back to the member role.
                            set_member_role(&txn, &org_id, user_id, "member").await?;
                        } else {
                            // Leaving the member group leaves the organization;
                            // revoking sessions makes it effective immediately.
                            let deleted = member::Entity::delete_many()
                                .filter(member::Column::OrganizationId.eq(&org_id))
                                .filter(member::Column::UserId.eq(user_id))
                                .exec(&txn)
                                .await?;
                            if deleted.rows_affected > 0 {
                                oxploy_infra::db::services::auth::revoke_user_sessions(
                                    &txn, user_id,
                                )
                                .await?;
                            }
                        }
                    }
                }
            }
        }
        Ok::<(), ApiError>(())
    }
    .await;
    match applied {
        Ok(()) => txn.commit().await?,
        Err(err) => {
            txn.rollback().await?;
            return Err(err);
        }
    }

    Ok(Json(group_for_role(&state.db, &org_id, role).await?))
}

/// Deleting a group is refused honestly (D-13): groups ARE the platform's
/// roles and always exist; membership is managed with PATCH.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/scim/v2/Groups/{id}",
    operation_id = "scim_scim_delete_group",
    tag = "scim",
    params(("id" = String, Path)),
    responses((status = OK)),
)]
pub async fn scim_delete_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;
    let _org_id = require_bound_org(&provider)?;
    grantable_role(&id)?;
    Err(ApiError::BadRequest(
        "SCIM groups map to platform roles and cannot be deleted; remove members with PATCH".into(),
    ))
}
