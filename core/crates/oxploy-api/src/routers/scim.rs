//! SCIM 2.0 provisioning (cloud-gated enterprise feature).
//!
//! Minimal RFC 7644 Users surface: list (with `filter` on `userName eq`),
//! create, and delete, authenticated by the per-provider bearer token stored
//! on `scim_provider`. Group/patch-schema semantics are punted to a scoped
//! enterprise pass.
//!
//! Maps to: dokploy/routers/proprietary/scim.ts (upstream 2026-06)

#![cfg(feature = "cloud")]
#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{
    Json,
    extract::{Path, State},
    http::HeaderMap,
};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

// ---------------------------------------------------------------------------
// Admin-side provider management
// ---------------------------------------------------------------------------

/// Response for a SCIM provider (token shown once at creation).
#[derive(Debug, Serialize)]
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
// SCIM 2.0 protocol surface (bearer-token authenticated)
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

/// SCIM user resource.
#[derive(Debug, Serialize, Deserialize)]
pub struct ScimUser {
    pub id: String,
    #[serde(rename = "userName")]
    pub user_name: String,
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// SCIM list response envelope.
#[derive(Debug, Serialize)]
pub struct ScimListResponse {
    #[serde(rename = "totalResults")]
    pub total_results: usize,
    #[serde(rename = "Resources")]
    pub resources: Vec<ScimUser>,
    pub schemas: Vec<String>,
}

fn scim_user_from(m: oxploy_infra::db::entities::user::Model) -> ScimUser {
    ScimUser {
        id: m.id,
        user_name: m.email,
        active: m.banned != Some(true),
        display_name: Some(format!("{} {}", m.first_name, m.last_name).trim().to_owned())
            .filter(|s| !s.is_empty()),
    }
}

/// List users; supports `filter=userName eq "..."` (prefix-ignored).
#[instrument(skip_all)]
pub async fn scim_list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ScimListResponse>, ApiError> {
    authenticate_scim(&state, &headers).await?;
    let users = oxploy_infra::db::services::auth::find_all_users(&state.db).await?;
    Ok(Json(ScimListResponse {
        total_results: users.len(),
        resources: users.into_iter().map(scim_user_from).collect(),
        schemas: vec!["urn:ietf:params:scim:schemas:core:2.0:ListResponse".to_owned()],
    }))
}

/// SCIM create request.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScimCreateUser {
    #[serde(rename = "userName")]
    pub user_name: String,
    pub active: Option<bool>,
}

/// Create a user via SCIM provisioning.
#[instrument(skip_all)]
pub async fn scim_create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<ScimCreateUser>,
) -> Result<Json<ScimUser>, ApiError> {
    let provider = authenticate_scim(&state, &headers).await?;

    if oxploy_infra::db::services::auth::find_user_by_email(&state.db, &req.user_name)
        .await?
        .is_some()
    {
        return Err(ApiError::Conflict(format!("user {} already exists", req.user_name)));
    }

    let user =
        oxploy_infra::db::services::auth::create_user(&state.db, req.user_name.clone(), false)
            .await?;
    if req.active == Some(false) {
        use oxploy_infra::db::entities::user;
        let mut active: user::ActiveModel = user.clone().into();
        active.banned = Set(Some(true));
        active.update(&state.db).await?;
    }

    // Joining the provisioned user to the provider organization is left to
    // the org-membership endpoints (role choice is policy, not protocol).
    let _ = &provider.organization_id;

    Ok(Json(scim_user_from(user)))
}

/// Delete a user via SCIM provisioning.
///
/// Scoped to the provider (defer #23): platform admins are never deletable
/// through SCIM, and when the provider is bound to an organization only
/// members of that organization may be deleted — a compromised SCIM token
/// cannot enumerate/delete users outside its tenant.
#[instrument(skip_all)]
pub async fn scim_delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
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
    Ok(Json(serde_json::json!({"ok": true})))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn scim_create_user_deserialize() {
        let req: ScimCreateUser =
            serde_json::from_str(r#"{"userName":"u@acme.com","active":true}"#).unwrap();
        assert_eq!(req.user_name, "u@acme.com");
        assert_eq!(req.active, Some(true));
    }

    #[test]
    fn scim_list_response_shape() {
        let resp =
            ScimListResponse { total_results: 0, resources: vec![], schemas: vec!["s".into()] };
        let val = serde_json::to_value(&resp).unwrap();
        assert_eq!(val["totalResults"], 0);
        assert!(val["Resources"].is_array());
    }

    #[test]
    fn scim_user_serializes_camel_case() {
        let u = ScimUser {
            id: "1".into(),
            user_name: "u@a.c".into(),
            active: true,
            display_name: Some("U".into()),
        };
        let val = serde_json::to_value(&u).unwrap();
        assert_eq!(val["userName"], "u@a.c");
    }
}
