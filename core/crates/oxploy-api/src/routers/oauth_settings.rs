//! Per-provider social OAuth settings management and public discovery (IAM-015).
//!
//! Stores per-provider settings (`client_id`, `client_secret`, `base_url`,
//! `tenant`, `redirect_uri`, `scopes`, `custom_label`) AES-256-GCM encrypted at
//! rest in `oauth_provider_setting.config_encrypted` under `OXPLOY_DATA_KEY`,
//! and provides a single table-driven resolver shared by the OAuth sign-in and
//! callback handlers in `routers::auth`.

#![allow(missing_docs)]

use axum::{
    Json,
    extract::{Path, State},
};
use oxploy_domain::oauth::{
    OAUTH_PROVIDERS, OAuthConfigError, OAuthProviderConfig, OAuthProviderSpec,
    ResolvedOAuthEndpoints, find_oauth_provider, normalize_base_url, resolve_endpoints,
    validate_for_enable, validate_optional_fields, validate_redirect_uri, validate_tenant,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::admin::record_auth_audit;
use crate::state::AppState;

const ENC_PREFIX: &str = "enc:";

/// Decrypted, validated configuration for an active OAuth provider ready to
/// serve an authorization redirect or callback exchange.
#[derive(Debug, Clone)]
pub(crate) struct ActiveOAuthProvider {
    pub spec: &'static OAuthProviderSpec,
    pub config: OAuthProviderConfig,
    pub endpoints: ResolvedOAuthEndpoints,
    pub client_id: String,
    pub client_secret: String,
}

/// Admin API response for one social OAuth provider (secrets never returned).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct OAuthProviderSettingResponse {
    pub provider: &'static str,
    pub display_name: &'static str,
    pub enabled: bool,
    pub configured: bool,
    pub source: &'static str,
    pub client_id: Option<String>,
    pub has_client_secret: bool,
    pub redirect_uri: Option<String>,
    pub default_redirect_uri: String,
    pub tenant: Option<String>,
    pub base_url: Option<String>,
    pub scopes: Option<String>,
    pub default_scopes: &'static str,
    pub custom_label: Option<String>,
    pub requires_base_url: bool,
    pub requires_tenant: bool,
    pub supports_tenant: bool,
    pub updated_at: Option<String>,
}

/// Public login-screen entry for an enabled social OAuth provider.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct PublicOAuthProviderResponse {
    pub provider: &'static str,
    pub display_name: String,
    pub authorize_path: String,
}

/// Admin request body for creating or updating one OAuth provider's settings.
///
/// Omitted fields preserve their stored value; sending an empty string clears
/// an optional string field (including `client_secret`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpsertOAuthProviderRequest {
    pub enabled: Option<bool>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub redirect_uri: Option<String>,
    pub tenant: Option<String>,
    pub base_url: Option<String>,
    pub scopes: Option<String>,
    pub custom_label: Option<String>,
}

/// Default callback URI for a built-in OAuth provider.
#[must_use]
pub(crate) fn default_redirect_uri(state: &AppState, provider: &str) -> String {
    format!(
        "{}/api/v1/auth/oauth/{provider}/callback",
        state.config.admin_url().trim_end_matches('/')
    )
}

fn require_encryption_key(state: &AppState) -> Result<&Vec<u8>, ApiError> {
    state.encryption_key.as_deref().ok_or_else(|| {
        ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not set, so OAuth provider settings cannot be stored encrypted"
                .into(),
        )
    })
}

fn encrypt_provider_config(
    state: &AppState,
    config: &OAuthProviderConfig,
) -> Result<String, ApiError> {
    let key = require_encryption_key(state)?;
    let json = serde_json::to_string(config)
        .map_err(|e| ApiError::Internal(format!("OAuth config serialize failed: {e}")))?;
    let ciphertext = oxploy_auth::encrypt(key, &json)
        .map_err(|e| ApiError::Internal(format!("OAuth config encryption failed: {e}")))?;
    Ok(format!("{ENC_PREFIX}{ciphertext}"))
}

fn decrypt_provider_config(
    state: &AppState,
    stored: &str,
) -> Result<OAuthProviderConfig, ApiError> {
    let plaintext = match stored.strip_prefix(ENC_PREFIX) {
        Some(ciphertext) => {
            let key = require_encryption_key(state)?;
            oxploy_auth::decrypt(key, ciphertext)
                .map_err(|e| ApiError::Internal(format!("OAuth config decryption failed: {e}")))?
        }
        None => stored.to_owned(),
    };
    serde_json::from_str(&plaintext)
        .map_err(|e| ApiError::Internal(format!("corrupt OAuth provider config: {e}")))
}

fn env_provider_config(provider: &str) -> Option<OAuthProviderConfig> {
    let upper = provider.to_ascii_uppercase();
    let client_id = non_empty_env(&format!("OXPLOY_OAUTH_{upper}_CLIENT_ID"))?;
    let client_secret = non_empty_env(&format!("OXPLOY_OAUTH_{upper}_CLIENT_SECRET"))?;
    Some(OAuthProviderConfig {
        client_id: Some(client_id),
        client_secret: Some(client_secret),
        redirect_uri: non_empty_env(&format!("OXPLOY_OAUTH_{upper}_REDIRECT_URI")),
        tenant: non_empty_env(&format!("OXPLOY_OAUTH_{upper}_TENANT")),
        base_url: non_empty_env(&format!("OXPLOY_OAUTH_{upper}_BASE_URL")),
        scopes: non_empty_env(&format!("OXPLOY_OAUTH_{upper}_SCOPES")),
        custom_label: non_empty_env(&format!("OXPLOY_OAUTH_{upper}_CUSTOM_LABEL")),
    })
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn merge_optional_field(existing: Option<String>, incoming: Option<String>) -> Option<String> {
    incoming.map_or(existing, |raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() { None } else { Some(trimmed.to_owned()) }
    })
}

fn merge_secret_field(existing: Option<String>, incoming: Option<String>) -> Option<String> {
    incoming.map_or(existing, |raw| (!raw.is_empty()).then_some(raw))
}

fn map_config_err(err: OAuthConfigError) -> ApiError {
    ApiError::BadRequest(err.to_string())
}

fn build_response(
    state: &AppState,
    spec: &'static OAuthProviderSpec,
    row: Option<&oxploy_infra::db::entities::oauth_provider_setting::Model>,
) -> Result<OAuthProviderSettingResponse, ApiError> {
    let default_uri = default_redirect_uri(state, spec.id);

    if let Some(row) = row {
        let cfg = decrypt_provider_config(state, &row.config_encrypted)?;
        let configured = validate_for_enable(spec, &cfg).is_ok();
        let has_client_secret = cfg.client_secret.as_deref().is_some_and(|s| !s.is_empty());
        return Ok(OAuthProviderSettingResponse {
            provider: spec.id,
            display_name: spec.display_name,
            enabled: row.enabled,
            configured,
            source: "database",
            client_id: cfg.client_id,
            has_client_secret,
            redirect_uri: cfg.redirect_uri,
            default_redirect_uri: default_uri,
            tenant: cfg.tenant,
            base_url: cfg.base_url,
            scopes: cfg.scopes,
            default_scopes: spec.default_scopes,
            custom_label: cfg.custom_label,
            requires_base_url: spec.requires_base_url,
            requires_tenant: spec.requires_tenant,
            supports_tenant: spec.supports_tenant,
            updated_at: Some(row.updated_at.and_utc().to_rfc3339()),
        });
    }

    if let Some(cfg) = env_provider_config(spec.id) {
        let configured = validate_for_enable(spec, &cfg).is_ok();
        let has_client_secret = cfg.client_secret.as_deref().is_some_and(|s| !s.is_empty());
        return Ok(OAuthProviderSettingResponse {
            provider: spec.id,
            display_name: spec.display_name,
            enabled: configured,
            configured,
            source: "env",
            client_id: cfg.client_id,
            has_client_secret,
            redirect_uri: cfg.redirect_uri,
            default_redirect_uri: default_uri,
            tenant: cfg.tenant,
            base_url: cfg.base_url,
            scopes: cfg.scopes,
            default_scopes: spec.default_scopes,
            custom_label: cfg.custom_label,
            requires_base_url: spec.requires_base_url,
            requires_tenant: spec.requires_tenant,
            supports_tenant: spec.supports_tenant,
            updated_at: None,
        });
    }

    Ok(OAuthProviderSettingResponse {
        provider: spec.id,
        display_name: spec.display_name,
        enabled: false,
        configured: false,
        source: "unconfigured",
        client_id: None,
        has_client_secret: false,
        redirect_uri: None,
        default_redirect_uri: default_uri,
        tenant: None,
        base_url: None,
        scopes: None,
        default_scopes: spec.default_scopes,
        custom_label: None,
        requires_base_url: spec.requires_base_url,
        requires_tenant: spec.requires_tenant,
        supports_tenant: spec.supports_tenant,
        updated_at: None,
    })
}

/// Resolve an enabled and configured OAuth provider for sign-in or callback.
///
/// Stored database settings take precedence over environment variables; an
/// explicitly disabled database row refuses sign-in without falling back to
/// environment variables.
pub(crate) async fn resolve_active_provider(
    state: &AppState,
    provider_name: &str,
) -> Result<ActiveOAuthProvider, ApiError> {
    let spec = find_oauth_provider(provider_name).ok_or_else(|| {
        ApiError::BadRequest(format!("unsupported OAuth provider '{provider_name}'"))
    })?;

    use oxploy_infra::db::entities::oauth_provider_setting;
    let row = oauth_provider_setting::Entity::find()
        .filter(oauth_provider_setting::Column::Provider.eq(spec.id))
        .one(&state.db)
        .await?;

    let config = if let Some(row) = row {
        if !row.enabled {
            return Err(ApiError::Forbidden(format!("OAuth provider '{}' is disabled", spec.id)));
        }
        decrypt_provider_config(state, &row.config_encrypted)?
    } else if let Some(env_cfg) = env_provider_config(spec.id) {
        env_cfg
    } else {
        return Err(ApiError::Unavailable(format!(
            "OAuth provider '{}' is not configured (configure it under /settings/oauth/{} or set OXPLOY_OAUTH_{}_CLIENT_ID/SECRET)",
            spec.id,
            spec.id,
            spec.id.to_ascii_uppercase()
        )));
    };

    validate_for_enable(spec, &config).map_err(|e| ApiError::Unavailable(e.to_string()))?;
    let endpoints =
        resolve_endpoints(spec, &config).map_err(|e| ApiError::Unavailable(e.to_string()))?;

    let client_id = config
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            ApiError::Unavailable(format!("OAuth provider '{}' is missing client_id", spec.id))
        })?;
    let client_secret = config
        .client_secret
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            ApiError::Unavailable(format!("OAuth provider '{}' is missing client_secret", spec.id))
        })?;

    Ok(ActiveOAuthProvider { spec, config, endpoints, client_id, client_secret })
}

/// List all built-in OAuth providers and their current configuration status.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/oauth",
    operation_id = "oauth_settings_list_providers",
    tag = "oauth_settings",
    responses((status = OK, body = Vec<OAuthProviderSettingResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<OAuthProviderSettingResponse>>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    use oxploy_infra::db::entities::oauth_provider_setting;
    let rows = oauth_provider_setting::Entity::find().all(&state.db).await?;
    let mut out = Vec::with_capacity(OAUTH_PROVIDERS.len());
    for spec in OAUTH_PROVIDERS {
        let row = rows.iter().find(|r| r.provider == spec.id);
        out.push(build_response(&state, spec, row)?);
    }
    Ok(Json(out))
}

/// Get settings for one built-in OAuth provider.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/oauth/{provider}",
    operation_id = "oauth_settings_get_provider",
    tag = "oauth_settings",
    params(("provider" = String, Path)),
    responses((status = OK, body = OAuthProviderSettingResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider): Path<String>,
) -> Result<Json<OAuthProviderSettingResponse>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let spec = find_oauth_provider(&provider)
        .ok_or_else(|| ApiError::BadRequest(format!("unsupported OAuth provider '{provider}'")))?;
    use oxploy_infra::db::entities::oauth_provider_setting;
    let row = oauth_provider_setting::Entity::find()
        .filter(oauth_provider_setting::Column::Provider.eq(spec.id))
        .one(&state.db)
        .await?;
    Ok(Json(build_response(&state, spec, row.as_ref())?))
}

/// Create or update encrypted settings for one built-in OAuth provider.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/settings/oauth/{provider}",
    operation_id = "oauth_settings_upsert_provider",
    tag = "oauth_settings",
    params(("provider" = String, Path)),
    request_body = UpsertOAuthProviderRequest,
    responses((status = OK, body = OAuthProviderSettingResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn upsert_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Json(body): Json<UpsertOAuthProviderRequest>,
) -> Result<Json<OAuthProviderSettingResponse>, ApiError> {
    auth.require_platform_admin()?;
    let spec = find_oauth_provider(&provider)
        .ok_or_else(|| ApiError::BadRequest(format!("unsupported OAuth provider '{provider}'")))?;

    // Fail fast before any DB write if OXPLOY_DATA_KEY is missing.
    let _ = require_encryption_key(&state)?;

    use oxploy_infra::db::entities::oauth_provider_setting;
    let existing = oauth_provider_setting::Entity::find()
        .filter(oauth_provider_setting::Column::Provider.eq(spec.id))
        .one(&state.db)
        .await?;

    let existing_cfg = match &existing {
        Some(row) => decrypt_provider_config(&state, &row.config_encrypted)?,
        None => OAuthProviderConfig::default(),
    };

    let mut merged = OAuthProviderConfig {
        client_id: merge_optional_field(existing_cfg.client_id, body.client_id),
        client_secret: merge_secret_field(existing_cfg.client_secret, body.client_secret),
        redirect_uri: merge_optional_field(existing_cfg.redirect_uri, body.redirect_uri),
        tenant: merge_optional_field(existing_cfg.tenant, body.tenant),
        base_url: merge_optional_field(existing_cfg.base_url, body.base_url),
        scopes: merge_optional_field(existing_cfg.scopes, body.scopes),
        custom_label: merge_optional_field(existing_cfg.custom_label, body.custom_label),
    };

    // Normalize validated fields before storing.
    if let Some(ref raw_base) = merged.base_url {
        merged.base_url = Some(normalize_base_url(raw_base).map_err(map_config_err)?);
    }
    if let Some(ref raw_tenant) = merged.tenant {
        merged.tenant = Some(validate_tenant(raw_tenant).map_err(map_config_err)?);
    }
    if let Some(ref raw_uri) = merged.redirect_uri {
        merged.redirect_uri =
            Some(validate_redirect_uri(spec.id, raw_uri).map_err(map_config_err)?);
    }

    let enabled = body.enabled.unwrap_or_else(|| existing.as_ref().is_some_and(|r| r.enabled));
    if enabled {
        validate_for_enable(spec, &merged).map_err(map_config_err)?;
    } else {
        validate_optional_fields(spec, &merged).map_err(map_config_err)?;
    }

    let encrypted = encrypt_provider_config(&state, &merged)?;
    let now = chrono::Utc::now().naive_utc();

    let saved = if let Some(existing_row) = existing {
        let mut active: oauth_provider_setting::ActiveModel = existing_row.into();
        active.enabled = Set(enabled);
        active.config_encrypted = Set(encrypted);
        active.updated_at = Set(now);
        active.update(&state.db).await?
    } else {
        oauth_provider_setting::ActiveModel {
            id: Set(ulid::Ulid::new().to_string()),
            provider: Set(spec.id.to_owned()),
            enabled: Set(enabled),
            config_encrypted: Set(encrypted),
            created_at: Set(now),
            updated_at: Set(now),
        }
        .insert(&state.db)
        .await?
    };

    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "settings.oauth_provider.upsert",
        "oauth_provider_setting",
        Some(spec.id),
        None,
        Some(if enabled { "enabled" } else { "disabled" }),
    )
    .await;

    Ok(Json(build_response(&state, spec, Some(&saved))?))
}

/// Delete stored encrypted settings for one built-in OAuth provider.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/settings/oauth/{provider}",
    operation_id = "oauth_settings_delete_provider",
    tag = "oauth_settings",
    params(("provider" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_platform_admin()?;
    let spec = find_oauth_provider(&provider)
        .ok_or_else(|| ApiError::BadRequest(format!("unsupported OAuth provider '{provider}'")))?;

    use oxploy_infra::db::entities::oauth_provider_setting;
    let existing = oauth_provider_setting::Entity::find()
        .filter(oauth_provider_setting::Column::Provider.eq(spec.id))
        .one(&state.db)
        .await?;

    if let Some(row) = existing {
        oauth_provider_setting::Entity::delete_by_id(row.id).exec(&state.db).await?;
        record_auth_audit(
            &state.db,
            None,
            Some(&auth.user_id()),
            "",
            "admin",
            "settings.oauth_provider.delete",
            "oauth_provider_setting",
            Some(spec.id),
            None,
            None,
        )
        .await;
    }

    Ok(Json(serde_json::json!({"ok": true, "provider": spec.id})))
}

/// Public list of enabled and configured social OAuth providers for the login page.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/auth/oauth/providers",
    operation_id = "oauth_settings_list_public_providers",
    tag = "oauth_settings",
    responses((status = OK, body = Vec<PublicOAuthProviderResponse>)),
)]
pub async fn list_public_providers(
    State(state): State<AppState>,
) -> Result<Json<Vec<PublicOAuthProviderResponse>>, ApiError> {
    use oxploy_infra::db::entities::oauth_provider_setting;
    let rows = oauth_provider_setting::Entity::find().all(&state.db).await?;
    let mut out = Vec::new();

    for spec in OAUTH_PROVIDERS {
        let row = rows.iter().find(|r| r.provider == spec.id);
        let label = if let Some(row) = row {
            if !row.enabled {
                continue;
            }
            let Ok(cfg) = decrypt_provider_config(&state, &row.config_encrypted) else {
                continue;
            };
            if validate_for_enable(spec, &cfg).is_err() {
                continue;
            }
            cfg.custom_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(spec.display_name)
                .to_owned()
        } else if let Some(cfg) = env_provider_config(spec.id) {
            if validate_for_enable(spec, &cfg).is_err() {
                continue;
            }
            cfg.custom_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(spec.display_name)
                .to_owned()
        } else {
            continue;
        };

        out.push(PublicOAuthProviderResponse {
            provider: spec.id,
            display_name: label,
            authorize_path: format!("/api/v1/auth/oauth/{}", spec.id),
        });
    }

    Ok(Json(out))
}
