//! API key management endpoints.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType, TokenScope, TokenScopes};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

const LEGACY_ROOT_WARNING_MSG: &str = "This API key was created before token scopes were introduced and was granted 'root' scope for compatibility. Narrow its scopes or replace it with a least-privilege key.";

/// Schema mirror of `TokenScope`, so the API key schemas do not depend on the
/// domain crate deriving `ToSchema`.
#[derive(Debug, Clone, Copy, serde::Serialize, utoipa::ToSchema)]
#[schema(as = TokenScope)]
pub enum TokenScopeSchema {
    #[serde(rename = "read")]
    Read,
    #[serde(rename = "read:sensitive")]
    ReadSensitive,
    #[serde(rename = "write")]
    Write,
    #[serde(rename = "deploy")]
    Deploy,
    #[serde(rename = "root")]
    Root,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApiKeyResponse {
    pub id: String,
    pub name: Option<String>,
    pub prefix: Option<String>,
    pub enabled: Option<bool>,
    pub rate_limit_enabled: Option<bool>,
    #[schema(value_type = Vec<TokenScopeSchema>)]
    pub scopes: Vec<TokenScope>,
    /// The projects the key is limited to; `null` on a key with no limit (IAM-044).
    pub project_ids: Option<Vec<String>>,
    /// The services the key is limited to; `null` on a key with no limit.
    pub service_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    pub expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expiration_warning_sent_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<oxploy_infra::db::entities::api_key::Model> for ApiKeyResponse {
    fn from(m: oxploy_infra::db::entities::api_key::Model) -> Self {
        let (scopes, is_legacy) = match m.scopes.as_ref() {
            Some(json) => match TokenScopes::parse_json(json) {
                Ok(parsed) => (parsed.into_vec(), m.legacy_root_warning),
                Err(_) => (Vec::new(), m.legacy_root_warning),
            },
            None => (vec![TokenScope::Root], true),
        };
        let warning = is_legacy.then(|| LEGACY_ROOT_WARNING_MSG.to_owned());
        Self {
            id: m.id,
            name: m.name,
            prefix: m.prefix,
            enabled: m.enabled,
            rate_limit_enabled: m.rate_limit_enabled,
            scopes,
            project_ids: m.limit_projects.and_then(|v| serde_json::from_value(v).ok()),
            service_ids: m.limit_services.and_then(|v| serde_json::from_value(v).ok()),
            warning,
            expires_at: m.expires_at.map(|dt| dt.to_string()),
            expiration_warning_sent_at: m.expiration_warning_sent_at.map(|dt| dt.to_string()),
            created_at: m.created_at.to_string(),
            updated_at: m.updated_at.to_string(),
        }
    }
}

/// Response for API key creation — includes the full key (only shown once).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CreateApiKeyResponse {
    pub id: String,
    pub name: Option<String>,
    pub prefix: String,
    pub key: String,
    #[schema(value_type = Vec<TokenScopeSchema>)]
    pub scopes: Vec<TokenScope>,
    pub expires_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateApiKeyRequest {
    pub name: Option<String>,
    pub rate_limit_max: Option<i32>,
    pub rate_limit_time_window: Option<i32>,
    pub expires_in_days: Option<i32>,
    /// Token capability scopes (`read`, `read:sensitive`, `write`, `deploy`, `root`).
    /// Defaults to `["read"]` when omitted (IAM-012).
    #[schema(value_type = Option<Vec<TokenScopeSchema>>)]
    pub scopes: Option<Vec<TokenScope>>,
    /// Limit the key to these projects, on top of its scopes. With `service_ids`
    /// left out or empty too, the key has no limit.
    pub project_ids: Option<Vec<String>>,
    /// Limit the key to these services (applications, compose stacks, databases).
    pub service_ids: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateApiKeyRequest {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub rate_limit_enabled: Option<bool>,
    pub rate_limit_max: Option<i32>,
    pub rate_limit_time_window: Option<i32>,
    /// Replace the token's capability scopes (clears any legacy root warning).
    #[schema(value_type = Option<Vec<TokenScopeSchema>>)]
    pub scopes: Option<Vec<TokenScope>>,
    /// Update expiration to `now + expires_in_days` (resets expiry warning flag).
    pub expires_in_days: Option<i32>,
    /// Replace the projects the key is limited to. When both lists end up
    /// empty the key has no limit.
    pub project_ids: Option<Vec<String>>,
    /// Replace the services the key is limited to.
    pub service_ids: Option<Vec<String>>,
}

pub(crate) fn require_api_key_permission(auth: &AuthUser, action: Action) -> Result<(), ApiError> {
    if auth.require_permission(action, ResourceType::Settings).is_ok()
        || auth.require_permission(action, ResourceType::ApiKey).is_ok()
    {
        Ok(())
    } else {
        Err(ApiError::Forbidden(format!("permission denied: {action} on api_key")))
    }
}

pub(crate) fn parse_requested_scopes(
    raw: Option<Vec<TokenScope>>,
) -> Result<TokenScopes, ApiError> {
    match raw {
        None => Ok(TokenScopes::read_only()),
        Some(list) => TokenScopes::new(list).map_err(|e| ApiError::Validation {
            fields: std::iter::once(("scopes".to_owned(), vec![e.to_string()])).collect(),
        }),
    }
}

fn compute_expires_at(
    now: chrono::NaiveDateTime,
    expires_in_days: Option<i32>,
) -> Result<Option<chrono::NaiveDateTime>, ApiError> {
    let Some(days) = expires_in_days else {
        return Ok(None);
    };
    if days <= 0 {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "expires_in_days".to_owned(),
                vec!["must be at least 1 day".to_owned()],
            ))
            .collect(),
        });
    }
    let duration =
        chrono::Duration::try_days(i64::from(days)).ok_or_else(|| ApiError::Validation {
            fields: std::iter::once((
                "expires_in_days".to_owned(),
                vec!["expiration duration out of range".to_owned()],
            ))
            .collect(),
        })?;
    Ok(Some(now + duration))
}

/// List API keys (admins see all keys; non-admins see their own).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/api-keys",
    operation_id = "api_key_list_api_keys",
    tag = "api_key",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<ApiKeyResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_api_keys(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ApiKeyResponse>>, ApiError> {
    require_api_key_permission(&auth, Action::Read)?;

    let owners = managed_key_owners(&auth, &state.db).await?;
    let Some(owners) = owners else {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::api_key::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        let items: Vec<ApiKeyResponse> =
            result.data.into_iter().map(ApiKeyResponse::from).collect();
        return Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)));
    };

    let keys = oxploy_infra::db::entities::api_key::Entity::find()
        .filter(oxploy_infra::db::entities::api_key::Column::ReferenceId.is_in(owners))
        .all(&state.db)
        .await?;
    let total = keys.len();
    let items: Vec<ApiKeyResponse> = keys.into_iter().map(ApiKeyResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

async fn managed_key_owners(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
) -> Result<Option<std::collections::BTreeSet<String>>, ApiError> {
    if auth.is_admin() {
        return crate::tenancy::visible_users(auth, db).await;
    }
    Ok(Some(std::collections::BTreeSet::from([auth.user_id()])))
}

async fn manages_keys_of(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    owner_id: &str,
) -> Result<bool, ApiError> {
    Ok(managed_key_owners(auth, db).await?.is_none_or(|owners| owners.contains(owner_id)))
}

/// Create a new scoped API key.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/api-keys",
    operation_id = "api_key_create_api_key",
    tag = "api_key",
    request_body = CreateApiKeyRequest,
    responses((status = OK, body = CreateApiKeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateApiKeyRequest>,
) -> Result<Json<CreateApiKeyResponse>, ApiError> {
    auth.require_root_if_api_key()?;
    require_api_key_permission(&auth, Action::Create)?;
    check_limits(&auth, &state.db, body.project_ids.as_deref(), body.service_ids.as_deref())
        .await?;

    let response = issue_api_key(&state.db, &auth.user_id(), &body).await?;
    Ok(Json(response))
}

fn invalid(field: &str, message: &str) -> ApiError {
    ApiError::Validation {
        fields: std::iter::once((field.to_owned(), vec![message.to_owned()])).collect(),
    }
}

pub(crate) async fn check_limits(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    project_ids: Option<&[String]>,
    service_ids: Option<&[String]>,
) -> Result<(), ApiError> {
    for id in project_ids.unwrap_or_default() {
        crate::tenancy::require_project(auth, db, id)
            .await
            .map_err(|_| invalid("project_ids", "unknown project"))?;
    }
    let service_ids = service_ids.unwrap_or_default();
    if service_ids.is_empty() {
        return Ok(());
    }
    let services: std::collections::HashMap<String, String> =
        crate::key_limit::all_services(db).await?.into_iter().collect();
    for id in service_ids {
        let Some(environment) = services.get(id) else {
            return Err(invalid("service_ids", "unknown service"));
        };
        auth.require_env_and_service_access(db, environment, id, Action::Read, "service")
            .await
            .map_err(|_| invalid("service_ids", "unknown service"))?;
    }
    Ok(())
}

async fn forget_what_is_gone(
    db: &sea_orm::DatabaseConnection,
    known: &ApiKeyResponse,
    project_ids: &mut Option<Vec<String>>,
    service_ids: &mut Option<Vec<String>>,
) -> Result<(), ApiError> {
    let asked = |ids: &Option<Vec<String>>| ids.as_ref().is_some_and(|ids| !ids.is_empty());
    let limited = asked(project_ids) || asked(service_ids);
    if !limited {
        return Ok(());
    }
    let projects: std::collections::HashSet<String> =
        oxploy_infra::db::services::core::find_all_projects(db)
            .await?
            .into_iter()
            .map(|project| project.project_id)
            .collect();
    let services: std::collections::HashMap<String, String> =
        crate::key_limit::all_services(db).await?.into_iter().collect();
    let was_known =
        |known: &Option<Vec<String>>, id: &String| known.as_ref().is_some_and(|k| k.contains(id));
    if let Some(ids) = project_ids {
        ids.retain(|id| projects.contains(id) || !was_known(&known.project_ids, id));
    }
    if let Some(ids) = service_ids {
        ids.retain(|id| services.contains_key(id) || !was_known(&known.service_ids, id));
    }
    if !asked(project_ids) && !asked(service_ids) {
        return Err(invalid(
            "project_ids",
            "every project and service of this key was deleted: choose another, or revoke the key",
        ));
    }
    Ok(())
}

fn stored_limits(
    project_ids: Vec<String>,
    service_ids: Vec<String>,
) -> (Option<serde_json::Value>, Option<serde_json::Value>) {
    if project_ids.is_empty() && service_ids.is_empty() {
        (None, None)
    } else {
        (Some(serde_json::json!(project_ids)), Some(serde_json::json!(service_ids)))
    }
}

/// Store a new key owned by `owner_user_id`, and return it with the key
/// itself, which is shown this once. Shared by `POST /api-keys`, which
/// issues a key to its caller, and by the keys of a service user (IAM-034).
pub(crate) async fn issue_api_key(
    db: &impl sea_orm::ConnectionTrait,
    owner_user_id: &str,
    body: &CreateApiKeyRequest,
) -> Result<CreateApiKeyResponse, ApiError> {
    let scopes = parse_requested_scopes(body.scopes.clone())?;
    let now = chrono::Utc::now().naive_utc();
    let expires_at = compute_expires_at(now, body.expires_in_days)?;

    // Key format `oxploy_{random}` — the auth extractor (extractors.rs)
    // strips `oxploy_` and looks the key up by the first 8 chars of the
    // random body, so the stored prefix must be exactly that slice.
    let raw_key = oxploy_auth::api_key::generate_api_key("oxploy")
        .map_err(|e| ApiError::Internal(format!("failed to generate API key: {e}")))?;
    let key_hash = oxploy_auth::api_key::hash_api_key(&raw_key);
    let key_body = raw_key.strip_prefix("oxploy_").unwrap_or(&raw_key);
    let prefix = key_body.get(..8).unwrap_or(key_body).to_string();
    let start = raw_key.get(..16).unwrap_or(&raw_key).to_string();
    let scopes_json = serde_json::to_value(scopes.as_slice())
        .map_err(|e| ApiError::Internal(format!("failed to serialize scopes: {e}")))?;

    let (limit_projects, limit_services) = stored_limits(
        body.project_ids.clone().unwrap_or_default(),
        body.service_ids.clone().unwrap_or_default(),
    );

    let active = oxploy_infra::db::entities::api_key::ActiveModel {
        limit_projects: Set(limit_projects),
        limit_services: Set(limit_services),
        id: Set(oxploy_domain::id::ApiKeyId::new().to_string()),
        name: Set(body.name.clone()),
        start: Set(Some(start)),
        prefix: Set(Some(prefix.clone())),
        key: Set(key_hash),
        config_id: Set("default".to_string()),
        reference_id: Set(owner_user_id.to_owned()),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(body.rate_limit_max.map(|_| true)),
        rate_limit_time_window: Set(body.rate_limit_time_window),
        rate_limit_max: Set(body.rate_limit_max),
        request_count: Set(Some(0)),
        remaining: Set(body.rate_limit_max),
        last_request: Set(None),
        expires_at: Set(expires_at),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
        scopes: Set(Some(scopes_json)),
        legacy_root_warning: Set(false),
        expiration_warning_sent_at: Set(None),
    };

    let result = active
        .insert(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to store API key: {e}")))?;

    Ok(CreateApiKeyResponse {
        id: result.id,
        name: result.name,
        prefix,
        key: raw_key,
        scopes: scopes.into_vec(),
        expires_at: result.expires_at.map(|dt| dt.to_string()),
        created_at: result.created_at.to_string(),
    })
}

/// Get an API key by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/api-keys/{id}",
    operation_id = "api_key_get_api_key",
    tag = "api_key",
    params(("id" = String, Path)),
    responses((status = OK, body = ApiKeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApiKeyResponse>, ApiError> {
    require_api_key_permission(&auth, Action::Read)?;

    let key = oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("API key {id} not found")))?;

    if !manages_keys_of(&auth, &state.db, &key.reference_id).await? {
        return Err(ApiError::NotFound(format!("API key {id} not found")));
    }

    Ok(Json(ApiKeyResponse::from(key)))
}

/// Update an API key (including scopes or expiration).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/api-keys/{id}",
    operation_id = "api_key_update_api_key",
    tag = "api_key",
    params(("id" = String, Path)),
    request_body = UpdateApiKeyRequest,
    responses((status = OK, body = ApiKeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(mut body): Json<UpdateApiKeyRequest>,
) -> Result<Json<ApiKeyResponse>, ApiError> {
    auth.require_root_if_api_key()?;
    if auth.require_permission(Action::Update, ResourceType::Settings).is_err()
        && auth.require_permission(Action::Create, ResourceType::ApiKey).is_err()
    {
        return Err(ApiError::Forbidden("permission denied: update on api_key".into()));
    }

    let existing = oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("API key {id} not found")))?;

    if !manages_keys_of(&auth, &state.db, &existing.reference_id).await? {
        return Err(ApiError::NotFound(format!("API key {id} not found")));
    }

    let new_scopes = body
        .scopes
        .map(|list| {
            TokenScopes::new(list).map_err(|e| ApiError::Validation {
                fields: std::iter::once(("scopes".to_owned(), vec![e.to_string()])).collect(),
            })
        })
        .transpose()?;

    let now = chrono::Utc::now().naive_utc();
    let new_expires_at = compute_expires_at(now, body.expires_in_days)?;
    let new_limits = if body.project_ids.is_some() || body.service_ids.is_some() {
        let current = ApiKeyResponse::from(existing.clone());
        forget_what_is_gone(&state.db, &current, &mut body.project_ids, &mut body.service_ids)
            .await?;
        check_limits(&auth, &state.db, body.project_ids.as_deref(), body.service_ids.as_deref())
            .await?;
        Some(stored_limits(
            body.project_ids.or(current.project_ids).unwrap_or_default(),
            body.service_ids.or(current.service_ids).unwrap_or_default(),
        ))
    } else {
        None
    };

    let mut active: oxploy_infra::db::entities::api_key::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(Some(name));
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(Some(enabled));
    }
    if let Some(rate_limit_enabled) = body.rate_limit_enabled {
        active.rate_limit_enabled = Set(Some(rate_limit_enabled));
    }
    if let Some(rate_limit_max) = body.rate_limit_max {
        active.rate_limit_max = Set(Some(rate_limit_max));
    }
    if let Some(rate_limit_time_window) = body.rate_limit_time_window {
        active.rate_limit_time_window = Set(Some(rate_limit_time_window));
    }
    if let Some(scopes) = new_scopes {
        let scopes_json = serde_json::to_value(scopes.as_slice())
            .map_err(|e| ApiError::Internal(format!("failed to serialize scopes: {e}")))?;
        active.scopes = Set(Some(scopes_json));
        active.legacy_root_warning = Set(false);
    }
    if let Some(expires_at) = new_expires_at {
        active.expires_at = Set(Some(expires_at));
        active.expiration_warning_sent_at = Set(None);
    }
    if let Some((limit_projects, limit_services)) = new_limits {
        active.limit_projects = Set(limit_projects);
        active.limit_services = Set(limit_services);
    }
    active.updated_at = Set(now);

    let updated = active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to update API key: {e}")))?;

    Ok(Json(ApiKeyResponse::from(updated)))
}

/// Revoke (soft-delete) an API key.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/api-keys/{id}/revoke",
    operation_id = "api_key_revoke_api_key",
    tag = "api_key",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn revoke_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_root_if_api_key()?;
    require_api_key_permission(&auth, Action::Delete)?;

    let existing = oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("API key {id} not found")))?;

    if !manages_keys_of(&auth, &state.db, &existing.reference_id).await? {
        return Err(ApiError::NotFound(format!("API key {id} not found")));
    }

    let mut active: oxploy_infra::db::entities::api_key::ActiveModel = existing.into();
    active.enabled = Set(Some(false));
    active.updated_at = Set(chrono::Utc::now().naive_utc());
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to revoke API key: {e}")))?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Delete an API key permanently.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/api-keys/{id}",
    operation_id = "api_key_delete_api_key",
    tag = "api_key",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_api_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_root_if_api_key()?;
    require_api_key_permission(&auth, Action::Delete)?;

    let existing = oxploy_infra::db::entities::api_key::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("api key {id} not found")))?;

    if !manages_keys_of(&auth, &state.db, &existing.reference_id).await? {
        return Err(ApiError::NotFound(format!("api key {id} not found")));
    }

    oxploy_infra::db::entities::api_key::Entity::delete_by_id(id.as_str())
        .exec(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// Run the API token expiration warning check immediately (admin-only, IAM-013).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/api-keys/check-expiry",
    operation_id = "api_key_check_api_key_expiry",
    tag = "api_key",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn check_api_key_expiry(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<oxploy_jobs::token_expiry::TokenExpiryReport>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let report = oxploy_jobs::token_expiry::check_api_token_expiry(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to check API token expiry: {e}")))?;
    Ok(Json(report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_api_key_response_serialization() {
        let resp = ApiKeyResponse {
            id: "key_01".to_string(),
            name: Some("CI/CD Key".to_string()),
            prefix: Some("oxp".to_string()),
            enabled: Some(true),
            rate_limit_enabled: Some(true),
            scopes: vec![TokenScope::Read],
            project_ids: None,
            service_ids: None,
            warning: None,
            expires_at: Some("2025-12-31T23:59:59Z".to_string()),
            expiration_warning_sent_at: None,
            created_at: "2025-01-01T00:00:00Z".to_string(),
            updated_at: "2025-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "key_01");
        assert_eq!(json["name"], "CI/CD Key");
        assert_eq!(json["prefix"], "oxp");
        assert_eq!(json["enabled"], true);
    }

    #[test]
    fn test_create_api_key_request_deserialize() {
        let json = r#"{"name":"My Key","rate_limit_max":100,"rate_limit_time_window":3600}"#;
        let req: CreateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, Some("My Key".to_string()));
        assert_eq!(req.rate_limit_max, Some(100));
        assert_eq!(req.rate_limit_time_window, Some(3600));
    }

    #[test]
    fn test_create_api_key_request_minimal() {
        let json = r#"{}"#;
        let req: CreateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert!(req.name.is_none());
        assert!(req.rate_limit_max.is_none());
    }

    #[test]
    fn test_create_api_key_request_with_expiration() {
        let json = r#"{"name":"Temp Key","expires_in_days":30}"#;
        let req: CreateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.expires_in_days, Some(30));
    }

    #[test]
    fn test_update_api_key_request_deserialize() {
        let json = r#"{"name":"Updated","enabled":false,"rate_limit_max":50}"#;
        let req: UpdateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, Some("Updated".to_string()));
        assert_eq!(req.enabled, Some(false));
        assert_eq!(req.rate_limit_max, Some(50));
    }

    #[test]
    fn test_update_api_key_request_partial() {
        let json = r#"{"enabled":true}"#;
        let req: UpdateApiKeyRequest = serde_json::from_str(json).unwrap();
        assert!(req.name.is_none());
        assert_eq!(req.enabled, Some(true));
    }

    #[test]
    fn test_create_api_key_response_serialization() {
        let resp = CreateApiKeyResponse {
            id: "key_01".to_string(),
            name: Some("CI Key".to_string()),
            prefix: "oxp".to_string(),
            key: "oxp_abc123def456".to_string(),
            scopes: vec![TokenScope::Read],
            expires_at: None,
            created_at: "2025-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "key_01");
        assert_eq!(json["key"], "oxp_abc123def456");
        assert_eq!(json["prefix"], "oxp");
    }
}
