//! SSO (Single Sign-On) provider management and sign-in flows.
//!
//! Self-hosted (NOT cloud-gated, auth-org plan task 3): providers persist in
//! the `sso_provider` table, the login/callback routes are public, and the
//! OIDC authorization-code exchange is performed for real. Enterprise extras
//! (SCIM, forward-auth) stay behind `cfg(feature = "cloud")`.
//!
//! Derived from public behaviour only (decision D-12): the sign-in flow is
//! the OAuth 2.0 authorization-code exchange (RFC 6749 §4.1) with the
//! OpenID Connect userinfo claims, the provider/secret storage shape
//! follows the Apache-licensed `dokploy/packages/server/src/db/schema/sso.ts`
//! (credited in NOTICE), and the REST surface is ours (decision D-17).

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{
    Json,
    extract::{Path, Query, State},
    http::HeaderMap,
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::sso::{SsoOidcConfig, build_oidc_authorize_url};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::admin::{client_ip, create_full_session, record_auth_audit, user_agent};
use crate::state::AppState;

/// Response for a single SSO provider (secrets never included).
#[derive(Debug, Clone, Serialize)]
pub struct SsoProviderResponse {
    pub id: String,
    /// Unique provider slug used in login/callback URLs.
    pub provider_id: String,
    pub issuer: String,
    pub domain: String,
    pub organization_id: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::sso_provider::Model> for SsoProviderResponse {
    fn from(m: oxploy_infra::db::entities::sso_provider::Model) -> Self {
        Self {
            id: m.id,
            provider_id: m.provider_id,
            issuer: m.issuer,
            domain: m.domain,
            organization_id: m.organization_id,
            created_at: m.created_at.and_utc().to_rfc3339(),
        }
    }
}

/// Request body for creating an SSO provider.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateSsoProviderRequest {
    /// Unique slug ([a-z0-9-]) used in the login/callback URLs.
    #[garde(length(min = 1, max = 100))]
    pub provider_id: String,
    /// OIDC issuer URL (also the base for userinfo discovery).
    #[garde(url)]
    pub issuer: String,
    /// Email domain this provider authenticates (e.g. `example.com`).
    #[garde(length(min = 1, max = 255))]
    pub domain: String,
    /// Organization users are auto-joined into on SSO sign-up.
    #[garde(skip)]
    pub organization_id: Option<String>,
    #[garde(skip)]
    pub oidc: SsoOidcConfig,
}

/// Request body for updating an SSO provider.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct UpdateSsoProviderRequest {
    #[garde(url)]
    pub issuer: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub domain: Option<String>,
    #[garde(skip)]
    pub organization_id: Option<String>,
    /// Full replacement OIDC config (partial updates of secrets are refused
    /// to avoid silently shipping an incomplete config).
    #[garde(skip)]
    pub oidc: Option<SsoOidcConfig>,
}

/// Validate the provider slug used in URLs.
fn validate_provider_slug(slug: &str) -> Result<(), ApiError> {
    let ok = !slug.is_empty()
        && slug.len() <= 100
        && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(ApiError::BadRequest(
            "provider_id must be a [a-z0-9-] slug of at most 100 characters".into(),
        ))
    }
}

async fn find_by_provider_id(
    state: &AppState,
    provider_id: &str,
) -> Result<Option<oxploy_infra::db::entities::sso_provider::Model>, ApiError> {
    use oxploy_infra::db::entities::sso_provider;
    Ok(sso_provider::Entity::find()
        .filter(sso_provider::Column::ProviderId.eq(provider_id))
        .one(&state.db)
        .await?)
}

/// List all configured SSO providers.
#[instrument(skip_all)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<SsoProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    use oxploy_infra::db::entities::sso_provider;
    let providers = sso_provider::Entity::find().all(&state.db).await?;
    Ok(Json(providers.into_iter().map(SsoProviderResponse::from).collect()))
}

/// Add a new SSO provider (persisted — survives restarts).
#[instrument(skip_all)]
pub async fn create_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSsoProviderRequest>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Organization)?;
    body.validate()?;
    validate_provider_slug(&body.provider_id)?;
    if find_by_provider_id(&state, &body.provider_id).await?.is_some() {
        return Err(ApiError::Conflict(format!(
            "SSO provider '{}' already exists",
            body.provider_id
        )));
    }

    use oxploy_infra::db::entities::sso_provider;
    let oidc_json = encrypt_oidc_config(&body.oidc)?;
    let row = sso_provider::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        issuer: Set(body.issuer),
        oidc_config: Set(Some(oidc_json)),
        saml_config: Set(None),
        provider_id: Set(body.provider_id),
        user_id: Set(None),
        organization_id: Set(body.organization_id),
        domain: Set(body.domain),
        created_at: Set(chrono::Utc::now().naive_utc()),
    }
    .insert(&state.db)
    .await?;

    Ok(Json(SsoProviderResponse::from(row)))
}

/// Get details of a specific SSO provider.
#[instrument(skip_all)]
pub async fn get_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    let provider = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;
    Ok(Json(SsoProviderResponse::from(provider)))
}

/// Update an existing SSO provider.
#[instrument(skip_all)]
pub async fn update_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
    Json(body): Json<UpdateSsoProviderRequest>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Organization)?;
    body.validate()?;
    let existing = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    use oxploy_infra::db::entities::sso_provider;
    let mut active: sso_provider::ActiveModel = existing.into();
    if let Some(issuer) = body.issuer {
        active.issuer = Set(issuer);
    }
    if let Some(domain) = body.domain {
        active.domain = Set(domain);
    }
    if let Some(organization_id) = body.organization_id {
        active.organization_id = Set(Some(organization_id));
    }
    if let Some(oidc) = body.oidc {
        active.oidc_config = Set(Some(encrypt_oidc_config(&oidc)?));
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(SsoProviderResponse::from(updated)))
}

/// Delete an SSO provider.
#[instrument(skip_all)]
pub async fn delete_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Organization)?;
    let existing = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    use oxploy_infra::db::entities::sso_provider;
    sso_provider::Entity::delete_by_id(existing.id).exec(&state.db).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Sign-in flow (public routes)
// ---------------------------------------------------------------------------

/// Query parameters for the SSO login start.
#[derive(Debug, Deserialize)]
pub struct SsoLoginQuery {
    /// When set, the flow links the provider account to the *authenticated*
    /// caller instead of signing in. The linking user id never comes from
    /// the query string (defer #24) — it is resolved server-side from the
    /// session cookie and carried inside the signed state.
    pub link: Option<String>,
}

/// Start SSO login: return the IdP authorization URL + signed state.
#[instrument(skip_all)]
pub async fn sso_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Query(query): Query<SsoLoginQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let provider = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    // Link mode: only an authenticated session may start one; the user id is
    // taken from the session, never from a query parameter, so an attacker
    // cannot craft a signed state that links an IdP identity onto someone
    // else's account (defer #24 — same shape as auth.rs oauth_authorize).
    let mut link_user_id = None;
    if query.link.as_deref() == Some("true") {
        if let Some(cookie_header) =
            headers.get(axum::http::header::COOKIE).and_then(|v| v.to_str().ok())
            && let Some(token) = oxploy_auth::extract_session_token(cookie_header)
            && let Some(session) = oxploy_infra::db::services::auth::find_session_by_token(
                &state.db,
                &oxploy_auth::hash_session_token(token),
            )
            .await?
        {
            link_user_id = Some(session.user_id);
        }
        if link_user_id.is_none() {
            return Err(ApiError::Unauthorized);
        }
    }

    let oidc = parse_oidc(&provider)?;
    let state_token = oxploy_auth::sign_state(&oxploy_auth::SsoStatePayload::new(
        provider_id.clone(),
        link_user_id,
    ));
    let redirect_uri = format!(
        "{}/api/v1/sso/{provider_id}/callback",
        state.config.admin_url().trim_end_matches('/')
    );

    Ok(Json(serde_json::json!({
        "redirect_url": build_oidc_authorize_url(&oidc, &redirect_uri, &state_token),
        "provider_id": provider_id,
    })))
}

/// Query parameters for the SSO callback.
#[derive(Debug, Deserialize)]
pub struct SsoCallbackQuery {
    pub code: String,
    pub state: String,
}

/// Handle the IdP callback: exchange the code, resolve the user, issue a session.
#[instrument(skip_all)]
pub async fn sso_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Query(query): Query<SsoCallbackQuery>,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    let provider = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    let payload = oxploy_auth::verify_state(&query.state, &provider_id)
        .map_err(|_| ApiError::BadRequest("invalid or expired state".into()))?;
    let oidc = parse_oidc(&provider)?;

    let redirect_uri = format!(
        "{}/api/v1/sso/{provider_id}/callback",
        state.config.admin_url().trim_end_matches('/')
    );

    // Authorization-code exchange (client_secret_post; never in the URL).
    let http = reqwest::Client::new();
    let token_resp = http
        .post(&oidc.token_url)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", query.code.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("client_id", oidc.client_id.as_str()),
            ("client_secret", oidc.client_secret.as_str()),
        ])
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("token exchange failed: {e}")))?;
    if !token_resp.status().is_success() {
        return Err(ApiError::Upstream(format!("token exchange returned {}", token_resp.status())));
    }
    let tokens: OAuthTokens = token_resp
        .json()
        .await
        .map_err(|e| ApiError::Upstream(format!("token response parse failed: {e}")))?;

    // Userinfo (OIDC default: {issuer}/userinfo).
    let userinfo_url = oidc
        .userinfo_url
        .clone()
        .unwrap_or_else(|| format!("{}/userinfo", provider.issuer.trim_end_matches('/')));
    let claims: OAuthClaims = http
        .get(&userinfo_url)
        .bearer_auth(&tokens.access_token)
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("userinfo fetch failed: {e}")))?
        .error_for_status()
        .map_err(|e| ApiError::Upstream(format!("userinfo fetch failed: {e}")))?
        .json()
        .await
        .map_err(|e| ApiError::Upstream(format!("userinfo parse failed: {e}")))?;

    let email =
        claims.email.clone().or_else(|| claims.sub.clone()).ok_or_else(|| {
            ApiError::Upstream("identity provider returned no email or sub".into())
        })?;

    // Resolve the user: link to an existing account, or auto-create and
    // auto-join the provider's organization with its default role.
    let user_model =
        oxploy_infra::db::services::auth::find_user_by_email(&state.db, &email).await?;
    let user = if let Some(u) = user_model {
        u
    } else {
        if payload.user_id.is_some() {
            return Err(ApiError::NotFound(format!(
                "no account for {email} — sign in first, then link"
            )));
        }
        // Auto-signup only for the provider's authorized email domain.
        let expected = format!("@{}", provider.domain.trim_start_matches('@'));
        if !email.to_ascii_lowercase().ends_with(&expected) {
            return Err(ApiError::Forbidden(
                "email domain is not authorized for this SSO provider".into(),
            ));
        }
        let created =
            oxploy_infra::db::services::auth::create_user(&state.db, email.clone(), false).await?;
        if let Some(org_id) = &provider.organization_id {
            if let Err(e) = auto_join_organization(&state.db, org_id, &created.id).await {
                tracing::warn!(error = %e, org_id = %org_id, "SSO auto-join failed");
            }
        }
        created
    };

    // Expiry-aware ban check (defer #20) — shared with the password path so
    // a lapsed ban signs in again the moment it expires.
    crate::routers::auth::ensure_not_banned(&user)?;

    let (token, _exp) = create_full_session(
        &state.db,
        &user.id,
        client_ip(&headers),
        user_agent(&headers),
        None,
        provider.organization_id.clone(),
    )
    .await?;

    record_auth_audit(
        &state.db,
        provider.organization_id.as_deref(),
        Some(&user.id),
        &user.email,
        &user.role,
        "auth.sso_login",
        "user",
        Some(&user.id),
        Some(&provider_id),
        None,
    )
    .await;

    let cookie = oxploy_auth::create_session_cookie(&token);
    let mut out = HeaderMap::new();
    out.insert(
        axum::http::header::SET_COOKIE,
        cookie.to_string().parse().map_err(|_| ApiError::Internal("cookie parse".into()))?,
    );
    Ok((out, Json(serde_json::json!({"ok": true, "user_id": user.id}))))
}

#[derive(Debug, Deserialize)]
struct OAuthTokens {
    access_token: String,
}

#[derive(Debug, Deserialize)]
struct OAuthClaims {
    sub: Option<String>,
    email: Option<String>,
}

fn parse_oidc(
    provider: &oxploy_infra::db::entities::sso_provider::Model,
) -> Result<SsoOidcConfig, ApiError> {
    let json = provider.oidc_config.as_deref().ok_or_else(|| {
        ApiError::Internal(format!("SSO provider {} has no OIDC config", provider.provider_id))
    })?;
    let mut config: SsoOidcConfig = serde_json::from_str(json)
        .map_err(|e| ApiError::Internal(format!("corrupt OIDC config: {e}")))?;
    // Decrypt the client secret at use time only (never returned to clients).
    config.client_secret = decrypt_secret(&config.client_secret)?;
    Ok(config)
}

/// Marker prefix for AES-256-GCM-encrypted secret values.
const ENC_PREFIX: &str = "enc:";

/// Resolve the platform master key (`OXPLOY_DATA_KEY`, hex).
fn data_key() -> Result<Vec<u8>, ApiError> {
    let hex_key = std::env::var("OXPLOY_DATA_KEY").map_err(|_| {
        ApiError::Internal("OXPLOY_DATA_KEY not set — cannot protect SSO secrets".into())
    })?;
    if hex_key.is_empty() {
        return Err(ApiError::Internal(
            "OXPLOY_DATA_KEY is empty — cannot protect SSO secrets".into(),
        ));
    }
    oxploy_auth::encryption::parse_key(&hex_key).map_err(|e| ApiError::Internal(e.to_string()))
}

/// Serialize an OIDC config with the client secret encrypted at rest
/// (CLAUDE.md: AES-256-GCM via OXPLOY_DATA_KEY).
fn encrypt_oidc_config(config: &SsoOidcConfig) -> Result<String, ApiError> {
    let key = data_key()?;
    let mut sealed = config.clone();
    sealed.client_secret = encrypt_secret_with(&key, &sealed.client_secret)?;
    serde_json::to_string(&sealed).map_err(|e| ApiError::Internal(e.to_string()))
}

/// Decrypt an `enc:`-prefixed secret; values without the prefix are legacy
/// plaintext rows (pre-hardening) passed through unchanged — a backfill
/// migration is punted; re-saving the provider re-encrypts.
fn decrypt_secret(value: &str) -> Result<String, ApiError> {
    match value.strip_prefix(ENC_PREFIX) {
        Some(ciphertext) => {
            let key = data_key()?;
            decrypt_secret_with(&key, ciphertext)
        }
        None => Ok(value.to_owned()),
    }
}

/// Pure decrypt for the `enc:` ciphertext body (no env access).
fn decrypt_secret_with(key: &[u8], ciphertext: &str) -> Result<String, ApiError> {
    oxploy_auth::encryption::decrypt(key, ciphertext).map_err(|e| ApiError::Internal(e.to_string()))
}

/// Pure encrypt producing the `enc:`-prefixed stored form (no env access).
fn encrypt_secret_with(key: &[u8], plaintext: &str) -> Result<String, ApiError> {
    oxploy_auth::encryption::encrypt(key, plaintext)
        .map(|c| format!("{ENC_PREFIX}{c}"))
        .map_err(|e| ApiError::Internal(e.to_string()))
}

/// Auto-join a freshly created SSO user to the provider's organization with
/// the organization's default role.
async fn auto_join_organization(
    db: &sea_orm::DatabaseConnection,
    org_id: &str,
    user_id: &str,
) -> Result<(), sea_orm::DbErr> {
    use oxploy_infra::db::entities::{member, organization};
    let org = organization::Entity::find_by_id(org_id.to_owned()).one(db).await?;
    let Some(org) = org else {
        tracing::warn!(org_id = %org_id, "SSO provider references missing organization");
        return Ok(());
    };
    let role = org.default_role.clone().unwrap_or_else(|| "member".to_owned());
    member::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(org_id.to_owned()),
        user_id: Set(user_id.to_owned()),
        role: Set(role),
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
    }
    .insert(db)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// enforceSSO toggle (auth-org plan task 4)
// ---------------------------------------------------------------------------

/// Request body for the enforce-SSO toggle.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct EnforceSsoRequest {
    #[garde(skip)]
    pub enabled: bool,
}

/// Get the current enforce-SSO flag.
#[instrument(skip_all)]
pub async fn get_enforce_sso(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    Ok(Json(serde_json::json!({"enabled": settings.is_some_and(|s| s.enforce_sso)})))
}

/// Toggle enforce-SSO.
///
/// When enabled, password/passkey/social sign-in are rejected platform-wide
/// (self-hosted, not cloud-gated): once every real account authenticates
/// through a provider, local credentials must not be a bypass.
#[instrument(skip_all)]
pub async fn set_enforce_sso(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<EnforceSsoRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    body.validate()?;
    let existing =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let Some(existing) = existing else {
        return Err(ApiError::Internal("web server settings row missing".into()));
    };

    use oxploy_infra::db::entities::web_server_settings;
    let mut active: web_server_settings::ActiveModel = existing.into();
    active.enforce_sso = Set(body.enabled);
    active.update(&state.db).await?;

    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "settings.enforce_sso",
        "settings",
        Some("default"),
        None,
        Some(if body.enabled { "true" } else { "false" }),
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true, "enabled": body.enabled})))
}

// ---------------------------------------------------------------------------
// Trusted origins (auth-org plan task 12)
// ---------------------------------------------------------------------------

/// Request body for replacing the trusted-origins list.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct TrustedOriginsRequest {
    #[garde(length(min = 1, max = 100))]
    pub origins: Vec<String>,
}

/// Defaults merged into every response: the web-server host + server IP,
/// so the panel's own addresses are always trusted.
async fn default_origins(state: &AppState) -> Vec<String> {
    let settings = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await
        .ok()
        .flatten();
    let mut defaults = Vec::new();
    if let Some(host) = settings.as_ref().and_then(|s| s.host.clone()) {
        if !host.is_empty() {
            defaults.push(format!("https://{host}"));
        }
    }
    if let Some(ip) = settings.as_ref().and_then(|s| s.server_ip.clone()) {
        if !ip.is_empty() {
            defaults.push(format!("https://{ip}"));
        }
    }
    defaults
}

/// List trusted origins (defaults + stored extras).
#[instrument(skip_all)]
pub async fn get_trusted_origins(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;
    let stored: Vec<String> =
        user.trusted_origins.and_then(|j| serde_json::from_value(j).ok()).unwrap_or_default();

    let mut merged = default_origins(&state).await;
    for origin in stored {
        if !merged.contains(&origin) {
            merged.push(origin);
        }
    }
    Ok(Json(serde_json::json!({ "origins": merged })))
}

/// Replace the stored trusted-origins extras.
#[instrument(skip_all)]
pub async fn set_trusted_origins(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<TrustedOriginsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    body.validate()?;
    for origin in &body.origins {
        let valid = origin.starts_with("https://")
            || origin.starts_with("http://")
            || origin.parse::<std::net::IpAddr>().is_ok();
        if !valid {
            return Err(ApiError::BadRequest(format!(
                "origin '{origin}' must be an http(s) URL or bare IP"
            )));
        }
    }

    let user = oxploy_infra::db::services::auth::find_user_by_id(&state.db, &auth.user_id())
        .await?
        .ok_or(ApiError::Unauthorized)?;
    use oxploy_infra::db::entities::user;
    let mut active: user::ActiveModel = user.into();
    active.trusted_origins = Set(Some(serde_json::Value::Array(
        body.origins.iter().map(|o| serde_json::Value::String(o.clone())).collect(),
    )));
    active.update(&state.db).await?;

    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Cloud-gated enterprise extras (auth-org plan task 13)
// ---------------------------------------------------------------------------

/// Per-domain forward-auth proxy settings (cloud-gated).
#[cfg(feature = "cloud")]
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ForwardAuthSettingsRequest {
    #[garde(length(min = 1, max = 255))]
    pub auth_domain: String,
    #[garde(length(min = 1, max = 255))]
    pub base_domain: String,
    #[garde(skip)]
    pub https: bool,
    #[garde(skip)]
    pub certificate_type: String,
    #[garde(length(max = 255))]
    pub custom_cert_resolver: Option<String>,
    #[garde(skip)]
    pub provider_id: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
}

/// Get the forward-auth settings row.
#[cfg(feature = "cloud")]
#[instrument(skip_all)]
pub async fn get_forward_auth(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    use oxploy_infra::db::entities::forward_auth_settings;
    let row = forward_auth_settings::Entity::find().one(&state.db).await?;
    match row {
        Some(r) => Ok(Json(serde_json::json!({
            "auth_domain": r.auth_domain,
            "base_domain": r.base_domain,
            "https": r.https,
            "certificate_type": r.certificate_type,
            "custom_cert_resolver": r.custom_cert_resolver,
            "provider_id": r.provider_id,
            "server_id": r.server_id,
        }))),
        None => Ok(Json(serde_json::json!(null))),
    }
}

/// Upsert the forward-auth settings row.
#[cfg(feature = "cloud")]
#[instrument(skip_all)]
pub async fn set_forward_auth(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ForwardAuthSettingsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use oxploy_infra::db::entities::{enums::CertificateType, forward_auth_settings};
    auth.require_admin()?;
    body.validate()?;
    let certificate_type = match body.certificate_type.as_str() {
        "letsencrypt" => CertificateType::Letsencrypt,
        "none" => CertificateType::None,
        "custom" => CertificateType::Custom,
        other => {
            return Err(ApiError::BadRequest(format!(
                "unknown certificate type '{other}' (letsencrypt|none|custom)"
            )));
        }
    };

    let existing = forward_auth_settings::Entity::find().one(&state.db).await?;
    let row = if let Some(existing) = existing {
        let mut active: forward_auth_settings::ActiveModel = existing.into();
        active.auth_domain = Set(body.auth_domain);
        active.base_domain = Set(body.base_domain);
        active.https = Set(body.https);
        active.certificate_type = Set(certificate_type);
        active.custom_cert_resolver = Set(body.custom_cert_resolver);
        active.provider_id = Set(body.provider_id);
        active.server_id = Set(body.server_id);
        active.update(&state.db).await?
    } else {
        forward_auth_settings::ActiveModel {
            forward_auth_settings_id: Set(ulid::Ulid::new().to_string()),
            auth_domain: Set(body.auth_domain),
            base_domain: Set(body.base_domain),
            https: Set(body.https),
            certificate_type: Set(certificate_type),
            custom_cert_resolver: Set(body.custom_cert_resolver),
            provider_id: Set(body.provider_id),
            server_id: Set(body.server_id),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
        }
        .insert(&state.db)
        .await?
    };

    Ok(Json(serde_json::json!({"ok": true, "id": row.forward_auth_settings_id})))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn provider_slug_validation() {
        assert!(validate_provider_slug("github-org").is_ok());
        assert!(validate_provider_slug("a").is_ok());
        assert!(validate_provider_slug("").is_err());
        assert!(validate_provider_slug("Upper").is_err());
        assert!(validate_provider_slug("under_score").is_err());
        assert!(validate_provider_slug(&"x".repeat(101)).is_err());
    }

    #[test]
    fn create_provider_request_validate() {
        let req: CreateSsoProviderRequest = serde_json::from_str(
            r#"{"provider_id":"acme","issuer":"https://idp.acme.com","domain":"acme.com","oidc":{"client_id":"c","client_secret":"s","authorization_url":"https://idp.acme.com/authorize","token_url":"https://idp.acme.com/token"}}"#,
        )
        .unwrap();
        assert!(req.validate().is_ok());
        assert_eq!(req.oidc.client_id, "c");
        assert_eq!(req.oidc.scopes, "openid email profile");

        let req: CreateSsoProviderRequest = serde_json::from_str(
            r#"{"provider_id":"acme","issuer":"not-a-url","domain":"acme.com","oidc":{"client_id":"c","client_secret":"s","authorization_url":"https://a","token_url":"https://b"}}"#,
        )
        .unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_provider_request_partial() {
        let req: UpdateSsoProviderRequest =
            serde_json::from_str(r#"{"domain":"new.acme.com"}"#).unwrap();
        assert!(req.validate().is_ok());
        assert_eq!(req.domain.as_deref(), Some("new.acme.com"));
        assert!(req.oidc.is_none());
    }

    #[test]
    fn oidc_config_roundtrip_through_stored_json() {
        let cfg = SsoOidcConfig {
            client_id: "c".into(),
            client_secret: "s".into(),
            authorization_url: "https://a".into(),
            token_url: "https://t".into(),
            userinfo_url: None,
            scopes: "openid".into(),
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let back: SsoOidcConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn trusted_origins_request_validate() {
        let req: TrustedOriginsRequest =
            serde_json::from_str(r#"{"origins":["https://app.oxploy.com"]}"#).unwrap();
        assert!(req.validate().is_ok());
        let req: TrustedOriginsRequest = serde_json::from_str(r#"{"origins":[]}"#).unwrap();
        assert!(req.validate().is_err());
    }

    #[test]
    fn oauth_claims_parse() {
        let claims: OAuthClaims = serde_json::from_str(
            r#"{"sub":"1","email":"u@acme.com","name":"U","picture":"https://p"}"#,
        )
        .unwrap();
        assert_eq!(claims.email.as_deref(), Some("u@acme.com"));
    }

    #[test]
    fn secret_roundtrip_with_explicit_key() {
        let key = oxploy_auth::encryption::parse_key(&"00".repeat(32)).unwrap();
        let sealed = encrypt_secret_with(&key, "s3cret").unwrap();
        assert!(sealed.starts_with("enc:"));
        assert_eq!(
            decrypt_secret_with(&key, sealed.strip_prefix("enc:").unwrap()).unwrap(),
            "s3cret"
        );
        // wrong key fails, never passes plaintext through
        let other = oxploy_auth::encryption::parse_key(&"ff".repeat(32)).unwrap();
        assert!(decrypt_secret_with(&other, sealed.strip_prefix("enc:").unwrap()).is_err());
        // garbage ciphertext fails
        assert!(decrypt_secret_with(&key, "garbage").is_err());
    }

    #[test]
    fn oauth_tokens_parse() {
        let tokens: OAuthTokens = serde_json::from_str(r#"{"access_token":"at"}"#).unwrap();
        assert_eq!(tokens.access_token, "at");
    }
}
