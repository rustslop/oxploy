//! SSO (Single Sign-On) provider management and sign-in flows (OIDC and SAML 2.0).
//!
//! Self-hosted (never cloud-gated, auth-org plan task 3): providers persist
//! in the `sso_provider` table, the login/callback/metadata/ACS routes are
//! public, OIDC uses the authorization-code exchange, and SAML 2.0 implements
//! SP-initiated Web Browser SSO via `saml-rs` + `bergshamra` (`aws-lc`). The
//! forward-auth status below also ships in every build since IAM-025
//! (P14.S02) removed the cloud gate. Deploying the auth service itself is
//! `routers::forward_auth` (P09.S04).
//!
//! Derived from public behaviour only (decision D-12): OIDC follows RFC 6749
//! §4.1 + OpenID Connect userinfo, SAML 2.0 follows OASIS SAML 2.0 Core /
//! Bindings / Profiles / Metadata, the provider/secret storage shape follows
//! the Apache-licensed `dokploy/packages/server/src/db/schema/sso.ts`
//! (credited in NOTICE), and the REST surface is ours (decision D-17).

#![allow(missing_docs)]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{
    Form, Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use garde::Validate;
use oxploy_auth::saml::{
    SamlAuthError, SamlOutbound, SamlServiceProvider, SerializedPendingAuthnRequest,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::sso::{
    SsoOidcConfig, SsoProtocol, SsoSamlConfig, build_oidc_authorize_url, default_saml_acs_url,
    default_saml_metadata_url, default_sp_entity_id, email_matches_domain,
    extract_saml_display_name, extract_saml_email, saml_account_provider_id,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, EntityTrait, QueryFilter, Set,
    Statement, TransactionTrait, sea_query::Expr,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::{AuthUser, ClientIp, own_session_user_id};
use crate::routers::admin::record_auth_audit;
use crate::routers::second_factor::{
    Flow, Method, SignIn, complete_sign_in, second_factor_response,
};
use crate::state::AppState;

/// Response for a single SSO provider (secrets never included).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct SsoProviderResponse {
    pub id: String,
    /// Unique provider slug used in login/callback URLs.
    pub provider_id: String,
    /// Protocol configured for this provider (`oidc` or `saml`).
    pub protocol: SsoProtocol,
    pub issuer: String,
    pub domain: String,
    pub organization_id: Option<String>,
    /// SAML SP Entity ID (populated for SAML providers).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sp_entity_id: Option<String>,
    /// SAML Assertion Consumer Service (ACS) HTTP-POST URL (populated for SAML providers).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acs_url: Option<String>,
    /// Public SAML SP Metadata XML URL (populated for SAML providers).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata_url: Option<String>,
    pub created_at: String,
}

impl SsoProviderResponse {
    fn from_model(m: oxploy_infra::db::entities::sso_provider::Model, admin_url: &str) -> Self {
        let is_saml = m.saml_config.is_some() && m.oidc_config.is_none();
        let (protocol, sp_entity_id, acs_url, metadata_url) = if is_saml {
            let custom_entity_id = m
                .saml_config
                .as_deref()
                .and_then(|raw| serde_json::from_str::<SsoSamlConfig>(raw).ok())
                .and_then(|cfg| cfg.sp_entity_id)
                .filter(|v| !v.trim().is_empty());
            let entity_id =
                custom_entity_id.unwrap_or_else(|| default_sp_entity_id(admin_url, &m.provider_id));
            (
                SsoProtocol::Saml,
                Some(entity_id),
                Some(default_saml_acs_url(admin_url, &m.provider_id)),
                Some(default_saml_metadata_url(admin_url, &m.provider_id)),
            )
        } else {
            (SsoProtocol::Oidc, None, None, None)
        };
        Self {
            id: m.id,
            provider_id: m.provider_id,
            protocol,
            issuer: m.issuer,
            domain: m.domain,
            organization_id: m.organization_id,
            sp_entity_id,
            acs_url,
            metadata_url,
            created_at: m.created_at.and_utc().to_rfc3339(),
        }
    }
}

/// Request body for creating an SSO provider (either OIDC or SAML 2.0).
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateSsoProviderRequest {
    /// Unique slug ([a-z0-9-]) used in the login/callback URLs.
    #[garde(length(min = 1, max = 100))]
    pub provider_id: String,
    /// OIDC issuer URL or SAML IdP Entity ID URI.
    #[garde(url)]
    pub issuer: String,
    /// Email domain this provider authenticates (e.g. `example.com`).
    #[garde(length(min = 1, max = 255))]
    pub domain: String,
    /// Organization users are auto-joined into on SSO sign-up.
    #[garde(skip)]
    pub organization_id: Option<String>,
    /// OIDC configuration (mutually exclusive with `saml`).
    #[garde(skip)]
    #[serde(default)]
    pub oidc: Option<SsoOidcConfig>,
    /// SAML 2.0 configuration (mutually exclusive with `oidc`).
    #[garde(skip)]
    #[serde(default)]
    pub saml: Option<SsoSamlConfig>,
}

/// Request body for updating an SSO provider.
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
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
    #[serde(default)]
    pub oidc: Option<SsoOidcConfig>,
    /// Full replacement SAML 2.0 config (mutually exclusive with `oidc`).
    #[garde(skip)]
    #[serde(default)]
    pub saml: Option<SsoSamlConfig>,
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

async fn managed_provider(
    auth: &AuthUser,
    state: &AppState,
    provider_id: &str,
) -> Result<oxploy_infra::db::entities::sso_provider::Model, ApiError> {
    find_by_provider_id(state, provider_id)
        .await?
        .filter(|provider| manages(auth, provider.organization_id.as_deref()))
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))
}

fn manages(auth: &AuthUser, organization_id: Option<&str>) -> bool {
    auth.is_platform_admin()
        || organization_id.is_some_and(|org| auth.organization_id().as_deref() == Some(org))
}

async fn require_free_domain(
    state: &AppState,
    domain: &str,
    organization_id: Option<&str>,
    provider_id: &str,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::sso_provider;
    let normalized = |d: &str| d.trim().trim_start_matches('@').to_ascii_lowercase();
    let wanted = normalized(domain);
    let held = sso_provider::Entity::find().all(&state.db).await?.into_iter().any(|other| {
        other.provider_id != provider_id
            && other.organization_id.as_deref() != organization_id
            && normalized(&other.domain) == wanted
    });
    if held {
        return Err(ApiError::Conflict(format!(
            "domain '{wanted}' is held by another SSO provider"
        )));
    }
    Ok(())
}

fn account_namespaces(provider_id: &str) -> [String; 2] {
    [format!("oidc:{provider_id}"), saml_account_provider_id(provider_id)]
}

async fn forget_links(
    db: &impl ConnectionTrait,
    provider_id: &str,
    admins_only: bool,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::{account, user};
    let mut delete = account::Entity::delete_many()
        .filter(account::Column::ProviderId.is_in(account_namespaces(provider_id)));
    if admins_only {
        let admins = user::Entity::find().filter(user::Column::Role.eq("admin")).all(db).await?;
        delete =
            delete.filter(account::Column::UserId.is_in(admins.into_iter().map(|admin| admin.id)));
    }
    delete.exec(db).await?;
    Ok(())
}

fn resolved_sp_entity_id(admin_url: &str, provider_id: &str, config: &SsoSamlConfig) -> String {
    config
        .sp_entity_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| default_sp_entity_id(admin_url, provider_id), ToOwned::to_owned)
}

fn build_saml_sp(
    admin_url: &str,
    provider_id: &str,
    issuer: &str,
    config: &SsoSamlConfig,
) -> Result<SamlServiceProvider, ApiError> {
    let sp_entity_id = resolved_sp_entity_id(admin_url, provider_id, config);
    let acs_url = default_saml_acs_url(admin_url, provider_id);
    SamlServiceProvider::from_config(issuer, &sp_entity_id, &acs_url, config)
        .map_err(|e| ApiError::BadRequest(e.to_string()))
}

/// List all configured SSO providers.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/sso/providers",
    operation_id = "sso_list_providers",
    tag = "sso",
    responses((status = OK, body = Vec<SsoProviderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<SsoProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    use oxploy_infra::db::entities::sso_provider;
    let mut providers = sso_provider::Entity::find().all(&state.db).await?;
    providers.retain(|provider| manages(&auth, provider.organization_id.as_deref()));
    let admin_url = state.config.admin_url();
    Ok(Json(providers.into_iter().map(|p| SsoProviderResponse::from_model(p, admin_url)).collect()))
}

/// Add a new SSO provider (OIDC or SAML 2.0, persisted — survives restarts).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/sso/providers",
    operation_id = "sso_create_provider",
    tag = "sso",
    request_body = CreateSsoProviderRequest,
    responses((status = OK, body = SsoProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSsoProviderRequest>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Organization)?;
    body.validate()?;
    validate_provider_slug(&body.provider_id)?;
    let organization_id = if auth.is_platform_admin() {
        body.organization_id.clone()
    } else {
        let own = auth
            .organization_id()
            .ok_or_else(|| ApiError::Forbidden("an organization is required".into()))?;
        if body.organization_id.as_ref().is_some_and(|wanted| *wanted != own) {
            return Err(ApiError::Forbidden(
                "an SSO provider can only be created for your own organization".into(),
            ));
        }
        Some(own)
    };
    require_free_domain(&state, &body.domain, organization_id.as_deref(), &body.provider_id)
        .await?;
    if find_by_provider_id(&state, &body.provider_id).await?.is_some() {
        return Err(ApiError::Conflict(format!(
            "SSO provider '{}' already exists",
            body.provider_id
        )));
    }

    let admin_url = state.config.admin_url();
    let (oidc_config, saml_config) = match (body.oidc, body.saml) {
        (Some(oidc), None) => (Some(encrypt_oidc_config(&oidc)?), None),
        (None, Some(saml)) => {
            // Validate metadata XML, certificates, SP signing/decryption keys,
            // and issuer entity ID match before persisting.
            let _ = build_saml_sp(admin_url, &body.provider_id, &body.issuer, &saml)?;
            (None, Some(encrypt_saml_config(&saml)?))
        }
        (Some(_), Some(_)) | (None, None) => {
            return Err(ApiError::BadRequest(
                "specify exactly one of 'oidc' or 'saml' configuration".into(),
            ));
        }
    };

    use oxploy_infra::db::entities::sso_provider;
    forget_links(&state.db, &body.provider_id, false).await?;
    let row = sso_provider::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        issuer: Set(body.issuer),
        oidc_config: Set(oidc_config),
        saml_config: Set(saml_config),
        provider_id: Set(body.provider_id),
        user_id: Set(None),
        organization_id: Set(organization_id),
        domain: Set(body.domain),
        created_at: Set(chrono::Utc::now().naive_utc()),
    }
    .insert(&state.db)
    .await?;

    Ok(Json(SsoProviderResponse::from_model(row, admin_url)))
}

/// Get details of a specific SSO provider.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/sso/providers/{provider_id}",
    operation_id = "sso_get_provider",
    tag = "sso",
    params(("provider_id" = String, Path)),
    responses((status = OK, body = SsoProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    let provider = managed_provider(&auth, &state, &provider_id).await?;
    Ok(Json(SsoProviderResponse::from_model(provider, state.config.admin_url())))
}

/// Update an existing SSO provider.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/sso/providers/{provider_id}",
    operation_id = "sso_update_provider",
    tag = "sso",
    params(("provider_id" = String, Path)),
    request_body = UpdateSsoProviderRequest,
    responses((status = OK, body = SsoProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
    Json(body): Json<UpdateSsoProviderRequest>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Organization)?;
    body.validate()?;
    if body.oidc.is_some() && body.saml.is_some() {
        return Err(ApiError::BadRequest(
            "cannot supply both 'oidc' and 'saml' configurations simultaneously".into(),
        ));
    }

    let existing = managed_provider(&auth, &state, &provider_id).await?;
    if body.organization_id.is_some()
        && !auth.is_platform_admin()
        && body.organization_id != existing.organization_id
    {
        return Err(ApiError::Forbidden(
            "only the instance administrator can move an SSO provider".into(),
        ));
    }
    let organization_id = body.organization_id.clone().or_else(|| existing.organization_id.clone());
    if body.domain.is_some() || body.organization_id.is_some() {
        let domain = body.domain.as_deref().unwrap_or(&existing.domain);
        require_free_domain(&state, domain, organization_id.as_deref(), &provider_id).await?;
    }
    let issuer_changes = body.issuer.as_ref().is_some_and(|issuer| *issuer != existing.issuer);
    let config_changes = issuer_changes || body.oidc.is_some() || body.saml.is_some();
    let admin_url = state.config.admin_url();
    let effective_issuer = body.issuer.as_deref().unwrap_or(&existing.issuer).to_owned();

    if let Some(ref saml) = body.saml {
        let _ = build_saml_sp(admin_url, &existing.provider_id, &effective_issuer, saml)?;
    } else if body.oidc.is_none() && body.issuer.is_some() && existing.saml_config.is_some() {
        let current_saml = parse_saml(&existing)?;
        let _ = build_saml_sp(admin_url, &existing.provider_id, &effective_issuer, &current_saml)?;
    }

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
        active.saml_config = Set(None);
    } else if let Some(saml) = body.saml {
        active.saml_config = Set(Some(encrypt_saml_config(&saml)?));
        active.oidc_config = Set(None);
    }
    let txn = state.db.begin().await?;
    let updated = active.update(&txn).await?;
    if issuer_changes {
        forget_links(&txn, &provider_id, false).await?;
    } else if config_changes && !auth.is_platform_admin() {
        forget_links(&txn, &provider_id, true).await?;
    }
    txn.commit().await?;
    Ok(Json(SsoProviderResponse::from_model(updated, admin_url)))
}

/// Delete an SSO provider (along with any pending SAML requests and replay entries).
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/sso/providers/{provider_id}",
    operation_id = "sso_delete_provider",
    tag = "sso",
    params(("provider_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Organization)?;
    let existing = managed_provider(&auth, &state, &provider_id).await?;

    use oxploy_infra::db::entities::{saml_pending_request, saml_replay_entry, sso_provider};
    let txn = state.db.begin().await?;
    saml_pending_request::Entity::delete_many()
        .filter(saml_pending_request::Column::ProviderId.eq(&existing.provider_id))
        .exec(&txn)
        .await?;
    saml_replay_entry::Entity::delete_many()
        .filter(saml_replay_entry::Column::ProviderId.eq(&existing.provider_id))
        .exec(&txn)
        .await?;
    forget_links(&txn, &existing.provider_id, false).await?;
    sso_provider::Entity::delete_by_id(existing.id).exec(&txn).await?;
    txn.commit().await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Sign-in flow (public routes — OIDC and SAML 2.0)
// ---------------------------------------------------------------------------

/// Query parameters for the SSO login start.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SsoLoginQuery {
    /// When set, the flow links the provider account to the *authenticated*
    /// caller instead of signing in. The linking user id never comes from
    /// the query string (defer #24) — it is resolved server-side from the
    /// session cookie and carried inside the signed state or pending DB row.
    pub link: Option<String>,
}

/// Publish the SAML 2.0 Service Provider `<md:EntityDescriptor>` metadata XML.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/sso/{provider_id}/metadata",
    operation_id = "sso_saml_metadata",
    tag = "sso",
    params(("provider_id" = String, Path)),
    responses((status = OK, content_type = "text/plain")),
)]
pub async fn saml_metadata(
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
) -> Result<(StatusCode, HeaderMap, String), ApiError> {
    let provider = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    let saml_cfg = parse_saml(&provider)?;
    let sp = build_saml_sp(
        state.config.admin_url(),
        &provider.provider_id,
        &provider.issuer,
        &saml_cfg,
    )?;
    let xml = sp.metadata_xml().to_owned();

    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/samlmetadata+xml; charset=utf-8"),
    );
    Ok((StatusCode::OK, headers, xml))
}

/// Start SSO login: return the IdP authorization URL / POST form + correlation state.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/sso/{provider_id}/login",
    operation_id = "sso_sso_login",
    tag = "sso",
    params(("provider_id" = String, Path), SsoLoginQuery),
    responses((status = OK, body = Object)),
)]
pub async fn sso_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Query(query): Query<SsoLoginQuery>,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    let provider = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    // Link mode: only an authenticated session may start one; the user id is
    // taken from the session, never from a query parameter, so an attacker
    // cannot craft a state that links an IdP identity onto someone else's
    // account (defer #24 — same shape as auth.rs oauth_authorize).
    let link_user_id = if query.link.as_deref() == Some("true") {
        Some(own_session_user_id(&state.db, &headers).await?.ok_or(ApiError::Unauthorized)?)
    } else {
        None
    };

    if provider.saml_config.is_some() && provider.oidc_config.is_none() {
        return start_saml_login(&state, &provider, link_user_id).await;
    }

    let oidc = parse_oidc(&provider)?;
    let payload = oxploy_auth::SsoStatePayload::new(provider_id.clone(), link_user_id);
    let state_token = oxploy_auth::sign_state(&payload);
    let mut out = HeaderMap::new();
    out.insert(header::SET_COOKIE, Flow::Redirect.start(&payload.nonce)?);
    let redirect_uri = format!(
        "{}/api/v1/sso/{provider_id}/callback",
        state.config.admin_url().trim_end_matches('/')
    );

    Ok((
        out,
        Json(serde_json::json!({
            "protocol": "oidc",
            "redirect_url": build_oidc_authorize_url(&oidc, &redirect_uri, &state_token),
            "provider_id": provider_id,
        })),
    ))
}

async fn start_saml_login(
    state: &AppState,
    provider: &oxploy_infra::db::entities::sso_provider::Model,
    link_user_id: Option<String>,
) -> Result<(HeaderMap, Json<serde_json::Value>), ApiError> {
    use oxploy_infra::db::entities::saml_pending_request;

    let saml_cfg = parse_saml(provider)?;
    let sp = build_saml_sp(
        state.config.admin_url(),
        &provider.provider_id,
        &provider.issuer,
        &saml_cfg,
    )?;

    // 16 random bytes = 32 ASCII hex chars, well within SAML Bindings' 80-byte RelayState cap.
    let relay_state = hex::encode(rand::random::<[u8; 16]>());
    let started = sp.start_login(&relay_state).map_err(|e| ApiError::BadRequest(e.to_string()))?;

    let now = chrono::Utc::now().naive_utc();
    let expires_at = now + chrono::Duration::seconds(oxploy_auth::sso_state::STATE_MAX_AGE_SECS);
    let acs_index = started.pending.acs_index.map(i32::from);

    saml_pending_request::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        provider_id: Set(provider.provider_id.clone()),
        request_id: Set(started.pending.request_id.clone()),
        relay_state: Set(started.pending.relay_state.clone()),
        idp_entity_id: Set(started.pending.idp_entity_id.clone()),
        acs_url: Set(started.pending.acs_url.clone()),
        acs_binding: Set(started.pending.acs_binding.clone()),
        expected_binding: Set(started.pending.expected_binding.clone()),
        request_binding: Set(started.pending.request_binding.clone()),
        acs_index: Set(acs_index),
        acs_is_default: Set(started.pending.acs_is_default),
        link_user_id: Set(link_user_id),
        created_at: Set(now),
        expires_at: Set(expires_at),
        consumed_at: Set(None),
    }
    .insert(&state.db)
    .await?;

    let body = match started.outbound {
        SamlOutbound::Redirect { url } => serde_json::json!({
            "protocol": "saml",
            "binding": "redirect",
            "redirect_url": url,
            "request_id": started.pending.request_id,
            "relay_state": started.pending.relay_state,
            "provider_id": provider.provider_id,
        }),
        SamlOutbound::Post { action, fields } => serde_json::json!({
            "protocol": "saml",
            "binding": "post",
            "action_url": action,
            "fields": fields
                .into_iter()
                .map(|(name, value)| serde_json::json!({ "name": name, "value": value }))
                .collect::<Vec<_>>(),
            "request_id": started.pending.request_id,
            "relay_state": started.pending.relay_state,
            "provider_id": provider.provider_id,
        }),
    };

    let mut out = HeaderMap::new();
    out.insert(header::SET_COOKIE, Flow::SamlPost.start(&relay_state)?);
    Ok((out, Json(body)))
}

/// Form payload posted to the SAML 2.0 Assertion Consumer Service (HTTP-POST binding).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct SamlAcsForm {
    /// Base64-encoded SAML 2.0 `<samlp:Response>` XML.
    #[serde(rename = "SAMLResponse")]
    pub saml_response: String,
    /// Opaque RelayState token echoed from the SP-initiated `AuthnRequest`.
    #[serde(rename = "RelayState", default)]
    pub relay_state: Option<String>,
}

/// Handle an SP-initiated SAML 2.0 Assertion Consumer Service (ACS) HTTP-POST callback.
///
/// Enforces XML-DSig verification against IdP metadata certificates, XSW
/// protection, strict `<AudienceRestriction>`, `InResponseTo`, `RelayState`,
/// `Destination`, `Recipient`, time-window validation, atomic single-use
/// consumption of the pending `AuthnRequest`, and atomic durable replay
/// rejection in PostgreSQL before issuing a session cookie.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/sso/{provider_id}/acs",
    operation_id = "sso_saml_acs",
    tag = "sso",
    params(("provider_id" = String, Path)),
    request_body(content = SamlAcsForm, content_type = "application/x-www-form-urlencoded"),
    responses((status = OK, body = Object)),
)]
pub async fn saml_acs(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Form(form): Form<SamlAcsForm>,
) -> Result<Response, ApiError> {
    use oxploy_infra::db::entities::saml_pending_request;

    let provider = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    let saml_cfg = parse_saml(&provider)?;
    if form.saml_response.trim().is_empty() {
        return Err(ApiError::BadRequest("missing SAMLResponse".into()));
    }
    let relay_state =
        form.relay_state.as_deref().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| {
            ApiError::BadRequest(
                "missing RelayState (unsolicited IdP-initiated SAML is disabled)".into(),
            )
        })?;
    let pending_row = saml_pending_request::Entity::find()
        .filter(saml_pending_request::Column::ProviderId.eq(&provider.provider_id))
        .filter(saml_pending_request::Column::RelayState.eq(relay_state))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::BadRequest("unknown or invalid SAML RelayState".into()))?;

    let now_utc = chrono::Utc::now();
    let now_naive = now_utc.naive_utc();
    if pending_row.consumed_at.is_some() {
        return Err(ApiError::BadRequest(
            "SAML login request has already been consumed (replay detected)".into(),
        ));
    }
    if pending_row.expires_at <= now_naive {
        return Err(ApiError::BadRequest("SAML login request has expired".into()));
    }
    Flow::SamlPost.verify(&headers, relay_state)?;

    let pending_snapshot = SerializedPendingAuthnRequest {
        request_id: pending_row.request_id.clone(),
        relay_state: pending_row.relay_state.clone(),
        idp_entity_id: pending_row.idp_entity_id.clone(),
        expected_binding: pending_row.expected_binding.clone(),
        request_binding: pending_row.request_binding.clone(),
        acs_url: pending_row.acs_url.clone(),
        acs_binding: pending_row.acs_binding.clone(),
        acs_index: pending_row.acs_index.and_then(|v| u16::try_from(v).ok()),
        acs_is_default: pending_row.acs_is_default,
    };

    let sp = build_saml_sp(
        state.config.admin_url(),
        &provider.provider_id,
        &provider.issuer,
        &saml_cfg,
    )?;
    let now_sys = SystemTime::now();

    let verified = sp
        .finish_login(&pending_snapshot, &form.saml_response, Some(relay_state), now_sys)
        .map_err(|err| {
            tracing::warn!(
                provider_id = %provider.provider_id,
                reason = %err,
                "SAML ACS verification rejected"
            );
            map_saml_auth_error(err)
        })?;

    let email = extract_saml_email(
        &verified.name_id,
        verified.name_id_format.as_deref(),
        &verified.attributes,
        &saml_cfg.attribute_mapping,
    )
    .ok_or_else(|| {
        ApiError::BadRequest("SAML assertion did not include a valid email address".into())
    })?;

    // Atomically consume the pending AuthnRequest and record every ResponseId /
    // AssertionId in `saml_replay_entry` so concurrent or repeated deliveries
    // are rejected even across process restarts.
    let txn = state.db.begin().await?;
    let claimed = saml_pending_request::Entity::update_many()
        .col_expr(saml_pending_request::Column::ConsumedAt, Expr::value(Some(now_naive)))
        .filter(saml_pending_request::Column::Id.eq(&pending_row.id))
        .filter(saml_pending_request::Column::ConsumedAt.is_null())
        .filter(saml_pending_request::Column::ExpiresAt.gt(now_naive))
        .exec(&txn)
        .await?;
    if claimed.rows_affected != 1 {
        return Err(ApiError::BadRequest(
            "SAML login request has already been consumed or expired (replay detected)".into(),
        ));
    }

    for entry in &verified.replay_entries {
        let scoped_key = format!("{}:{}", provider.provider_id, entry.cache_key);
        let entry_expires = system_time_to_naive_utc(entry.expires_at, now_naive);
        let stmt = Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "INSERT INTO saml_replay_entry (cache_key, provider_id, expires_at, created_at) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (cache_key) DO UPDATE \
               SET provider_id = EXCLUDED.provider_id, \
                   expires_at = EXCLUDED.expires_at, \
                   created_at = EXCLUDED.created_at \
               WHERE saml_replay_entry.expires_at <= $4 \
             RETURNING cache_key",
            [
                scoped_key.into(),
                provider.provider_id.clone().into(),
                entry_expires.into(),
                now_naive.into(),
            ],
        );
        if txn.query_one(stmt).await?.is_none() {
            return Err(ApiError::BadRequest("SAML assertion replay detected".into()));
        }
    }
    txn.commit().await?;

    let is_transient_name_id = verified.name_id_format.as_deref()
        == Some("urn:oasis:names:tc:SAML:2.0:nameid-format:transient");
    let identity = Identity {
        namespace: saml_account_provider_id(&provider.provider_id),
        subject: (!is_transient_name_id).then(|| verified.name_id.clone()),
        email: Some(email),
        email_verified: Some(true),
        display_name: extract_saml_display_name(&verified.attributes, &saml_cfg.attribute_mapping),
    };
    let user = resolve_identity(&state, &provider, identity, pending_row.link_user_id).await?;

    finish_sso(
        &state,
        &headers,
        ClientIp(ip).text(),
        &provider,
        user,
        "auth.saml_login",
        Flow::SamlPost.finish(relay_state)?,
    )
    .await
}

struct Identity {
    namespace: String,
    subject: Option<String>,
    email: Option<String>,
    email_verified: Option<bool>,
    display_name: Option<String>,
}

async fn resolve_identity(
    state: &AppState,
    provider: &oxploy_infra::db::entities::sso_provider::Model,
    identity: Identity,
    link_user_id: Option<String>,
) -> Result<oxploy_infra::db::entities::user::Model, ApiError> {
    use oxploy_infra::db::entities::{account, sso_email_match, user};
    use oxploy_infra::db::services::auth as auth_service;

    let existing = match identity.subject.as_deref() {
        Some(subject) => {
            account::Entity::find()
                .filter(account::Column::ProviderId.eq(&identity.namespace))
                .filter(account::Column::AccountId.eq(subject))
                .one(&state.db)
                .await?
        }
        None => None,
    };

    if let Some(link_user_id) = link_user_id {
        let Some(subject) = identity.subject else {
            return Err(ApiError::BadRequest(
                "a transient identity cannot be linked to an account".into(),
            ));
        };
        if existing.as_ref().is_some_and(|link| link.user_id != link_user_id) {
            return Err(ApiError::Conflict(
                "this identity is already linked to another account".into(),
            ));
        }
        let user = auth_service::find_user_by_id(&state.db, &link_user_id)
            .await?
            .ok_or(ApiError::Unauthorized)?;
        crate::routers::auth::ensure_not_banned(&user)?;
        if existing.is_none() {
            account::Entity::delete_many()
                .filter(account::Column::ProviderId.eq(&identity.namespace))
                .filter(account::Column::UserId.eq(&user.id))
                .exec(&state.db)
                .await?;
            auth_service::create_account(
                &state.db,
                user.id.clone(),
                identity.namespace,
                subject,
                None,
            )
            .await?;
        }
        return Ok(user);
    }

    if let Some(link) = existing {
        return auth_service::find_user_by_id(&state.db, &link.user_id)
            .await?
            .ok_or(ApiError::Unauthorized);
    }

    let email = identity
        .email
        .clone()
        .ok_or_else(|| ApiError::Upstream("identity provider returned no email".into()))?;
    let domain_authorized = email_matches_domain(&email, &provider.domain);

    let user = if let Some(user) = auth_service::find_user_by_email(&state.db, &email).await? {
        let may_link =
            may_link_by_email(state, provider, &identity, &user, domain_authorized).await?;
        if !may_link {
            return Err(ApiError::Forbidden(
                "this account is not linked to this provider: sign in to it and link the \
                 provider"
                    .into(),
            ));
        }
        user
    } else {
        if !domain_authorized || identity.email_verified == Some(false) {
            return Err(ApiError::Forbidden(
                "email domain is not authorized for this SSO provider, or the email is not \
                 verified"
                    .into(),
            ));
        }
        if auth_service::email_taken(&state.db, &email, None).await? {
            return Err(ApiError::Conflict("several accounts use this email".into()));
        }
        let created = auth_service::create_user(&state.db, email, false).await?;
        let mut active: user::ActiveModel = created.into();
        active.email_verified = Set(identity.email_verified == Some(true));
        if let Some(display_name) = identity.display_name {
            let mut parts = display_name.split_whitespace();
            if let Some(first) = parts.next() {
                active.first_name = Set(first.to_owned());
                let rest: Vec<&str> = parts.collect();
                if !rest.is_empty() {
                    active.last_name = Set(rest.join(" "));
                }
            }
        }
        let created = active.update(&state.db).await?;
        let joined = match &provider.organization_id {
            Some(id) => Some(id.clone()),
            None => auth_service::only_organization_id(&state.db).await?,
        };
        if let Some(org_id) = &joined
            && let Err(e) = auto_join_organization(&state.db, org_id, &created.id).await
        {
            tracing::warn!(error = %e, org_id = %org_id, "SSO auto-join failed");
        }
        created
    };

    crate::routers::auth::ensure_not_banned(&user)?;
    if let Some(subject) = identity.subject {
        auth_service::create_account(&state.db, user.id.clone(), identity.namespace, subject, None)
            .await?;
        sso_email_match::Entity::delete_by_id(user.id.clone()).exec(&state.db).await?;
    }
    Ok(user)
}

async fn may_link_by_email(
    state: &AppState,
    provider: &oxploy_infra::db::entities::sso_provider::Model,
    identity: &Identity,
    user: &oxploy_infra::db::entities::user::Model,
    domain_authorized: bool,
) -> Result<bool, ApiError> {
    use oxploy_infra::db::entities::{account, sso_email_match};

    let one_organization =
        oxploy_infra::db::services::auth::only_organization_id(&state.db).await?.is_some();
    let trusted = provider.organization_id.is_none()
        || (is_member(&state.db, provider.organization_id.as_deref(), &user.id).await?
            && (user.role != "admin" || one_organization));
    if !trusted {
        return Ok(false);
    }
    let linked_already = account::Entity::find()
        .filter(account::Column::ProviderId.eq(&identity.namespace))
        .filter(account::Column::UserId.eq(&user.id))
        .one(&state.db)
        .await?
        .is_some();
    if linked_already {
        return Ok(false);
    }
    if identity.email_verified == Some(true) && domain_authorized {
        return Ok(true);
    }
    let from_before_links =
        sso_email_match::Entity::find_by_id(user.id.clone()).one(&state.db).await?.is_some();
    Ok(from_before_links
        && identity.email_verified != Some(false)
        && (domain_authorized || provider.organization_id.is_none() || one_organization))
}

async fn is_member(
    db: &sea_orm::DatabaseConnection,
    organization_id: Option<&str>,
    user_id: &str,
) -> Result<bool, sea_orm::DbErr> {
    use oxploy_infra::db::entities::member;
    let Some(organization_id) = organization_id else {
        return Ok(false);
    };
    Ok(member::Entity::find()
        .filter(member::Column::OrganizationId.eq(organization_id))
        .filter(member::Column::UserId.eq(user_id))
        .one(db)
        .await?
        .is_some())
}

async fn finish_sso(
    state: &AppState,
    headers: &HeaderMap,
    ip: Option<String>,
    provider: &oxploy_infra::db::entities::sso_provider::Model,
    user: oxploy_infra::db::entities::user::Model,
    action: &str,
    finished: header::HeaderValue,
) -> Result<Response, ApiError> {
    crate::routers::auth::ensure_not_banned(&user)?;
    let organization_id =
        if is_member(&state.db, provider.organization_id.as_deref(), &user.id).await? {
            provider.organization_id.clone()
        } else {
            None
        };
    let signed_in =
        complete_sign_in(state, headers, ip, &user, Method::Sso, organization_id.clone()).await?;
    let cookie = match signed_in {
        SignIn::SecondFactor(pending) => {
            let mut response = second_factor_response(state, headers, pending);
            response.headers_mut().append(header::SET_COOKIE, finished);
            return Ok(response);
        }
        SignIn::Session(cookie) => cookie,
    };

    record_auth_audit(
        &state.db,
        organization_id.as_deref(),
        Some(&user.id),
        &user.email,
        &user.role,
        action,
        "user",
        Some(&user.id),
        Some(&provider.provider_id),
        None,
    )
    .await;

    let mut out = HeaderMap::new();
    out.append(header::SET_COOKIE, cookie);
    out.append(header::SET_COOKIE, finished);
    Ok((
        out,
        Json(serde_json::json!({
            "ok": true,
            "user_id": user.id,
            "provider_id": provider.provider_id,
        })),
    )
        .into_response())
}

fn map_saml_auth_error(err: SamlAuthError) -> ApiError {
    match err {
        SamlAuthError::Config(msg)
        | SamlAuthError::SignatureInvalid(msg)
        | SamlAuthError::AudienceMismatch(msg)
        | SamlAuthError::ReplayDetected(msg)
        | SamlAuthError::TimeWindowInvalid(msg)
        | SamlAuthError::CorrelationMismatch(msg)
        | SamlAuthError::ProtocolError(msg) => ApiError::BadRequest(msg),
        other => ApiError::BadRequest(other.to_string()),
    }
}

fn system_time_to_naive_utc(
    time: SystemTime,
    fallback_now: chrono::NaiveDateTime,
) -> chrono::NaiveDateTime {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d: Duration| {
            let secs = i64::try_from(d.as_secs()).ok()?;
            chrono::DateTime::from_timestamp(secs, d.subsec_nanos())
        })
        .map_or_else(|| fallback_now + chrono::Duration::minutes(5), |dt| dt.naive_utc())
}

/// Query parameters for the SSO callback.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SsoCallbackQuery {
    pub code: String,
    pub state: String,
}

/// Handle the IdP callback: exchange the code, resolve the user, issue a session.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/sso/{provider_id}/callback",
    operation_id = "sso_sso_callback",
    tag = "sso",
    params(("provider_id" = String, Path), SsoCallbackQuery),
    responses((status = OK, body = Object)),
)]
pub async fn sso_callback(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Query(query): Query<SsoCallbackQuery>,
) -> Result<Response, ApiError> {
    let provider = find_by_provider_id(&state, &provider_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    let payload = oxploy_auth::verify_state(&query.state, &provider_id)
        .map_err(|_| ApiError::BadRequest("invalid or expired state".into()))?;
    Flow::Redirect.verify(&headers, &payload.nonce)?;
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

    let subject = claims
        .sub
        .filter(|sub| !sub.is_empty())
        .ok_or_else(|| ApiError::Upstream("identity provider returned no sub".into()))?;
    let email = claims
        .email
        .filter(|email| !email.is_empty())
        .or_else(|| subject.contains('@').then(|| subject.clone()));
    let identity = Identity {
        namespace: format!("oidc:{}", provider.provider_id),
        subject: Some(subject),
        email_verified: claims
            .email_verified
            .as_ref()
            .map(|value| value.as_bool() == Some(true) || value.as_str() == Some("true")),
        email,
        display_name: None,
    };
    let user = resolve_identity(&state, &provider, identity, payload.user_id).await?;

    finish_sso(
        &state,
        &headers,
        ClientIp(ip).text(),
        &provider,
        user,
        "auth.sso_login",
        Flow::Redirect.finish(&payload.nonce)?,
    )
    .await
}

#[derive(Debug, Deserialize)]
struct OAuthTokens {
    access_token: String,
}

#[derive(Debug, Deserialize)]
struct OAuthClaims {
    sub: Option<String>,
    email: Option<String>,
    email_verified: Option<serde_json::Value>,
}

pub(crate) fn parse_oidc(
    provider: &oxploy_infra::db::entities::sso_provider::Model,
) -> Result<SsoOidcConfig, ApiError> {
    let json = provider.oidc_config.as_deref().ok_or_else(|| {
        ApiError::BadRequest(format!(
            "SSO provider {} is not configured for OIDC",
            provider.provider_id
        ))
    })?;
    let mut config: SsoOidcConfig = serde_json::from_str(json)
        .map_err(|e| ApiError::Internal(format!("corrupt OIDC config: {e}")))?;
    // Decrypt the client secret at use time only (never returned to clients).
    config.client_secret = decrypt_secret(&config.client_secret)?;
    Ok(config)
}

fn parse_saml(
    provider: &oxploy_infra::db::entities::sso_provider::Model,
) -> Result<SsoSamlConfig, ApiError> {
    let json = provider.saml_config.as_deref().ok_or_else(|| {
        ApiError::BadRequest(format!(
            "SSO provider {} is not configured for SAML 2.0",
            provider.provider_id
        ))
    })?;
    let mut config: SsoSamlConfig = serde_json::from_str(json)
        .map_err(|e| ApiError::Internal(format!("corrupt SAML config: {e}")))?;
    if let Some(ref key) = config.sp_signing_key {
        config.sp_signing_key = Some(decrypt_secret(key)?);
    }
    if let Some(ref key) = config.sp_decryption_key {
        config.sp_decryption_key = Some(decrypt_secret(key)?);
    }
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

/// Serialize a SAML config with any SP private keys encrypted at rest
/// (`enc:` AES-256-GCM under `OXPLOY_DATA_KEY`).
fn encrypt_saml_config(config: &SsoSamlConfig) -> Result<String, ApiError> {
    let mut sealed = config.clone();
    let needs_key = sealed.sp_signing_key.is_some() || sealed.sp_decryption_key.is_some();
    if needs_key {
        let key = data_key()?;
        if let Some(ref signing_key) = sealed.sp_signing_key {
            sealed.sp_signing_key = Some(encrypt_secret_with(&key, signing_key)?);
        }
        if let Some(ref decryption_key) = sealed.sp_decryption_key {
            sealed.sp_decryption_key = Some(encrypt_secret_with(&key, decryption_key)?);
        }
    }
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
        environment_access_tiers: Set(None),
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
#[derive(utoipa::ToSchema)]
pub struct EnforceSsoRequest {
    #[garde(skip)]
    pub enabled: bool,
}

/// Get the current enforce-SSO flag.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/sso/enforce",
    operation_id = "sso_get_enforce_sso",
    tag = "sso",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    put,
    path = "/sso/enforce",
    operation_id = "sso_set_enforce_sso",
    tag = "sso",
    request_body = EnforceSsoRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_enforce_sso(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<EnforceSsoRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_platform_admin()?;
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
#[derive(utoipa::ToSchema)]
pub struct TrustedOriginsRequest {
    #[garde(length(min = 1, max = 100))]
    pub origins: Vec<String>,
}

/// List trusted origins (defaults + stored extras).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/sso/trusted-origins",
    operation_id = "sso_get_trusted_origins",
    tag = "sso",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_trusted_origins(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let origins = crate::middleware::trusted_origins::trusted_origins(&state).await?;
    Ok(Json(serde_json::json!({ "origins": origins })))
}

/// Replace the stored trusted-origins extras.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/sso/trusted-origins",
    operation_id = "sso_set_trusted_origins",
    tag = "sso",
    request_body = TrustedOriginsRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_trusted_origins(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<TrustedOriginsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    body.validate()?;
    for origin in &body.origins {
        if !crate::middleware::trusted_origins::Origin::is_list_entry(origin) {
            return Err(ApiError::BadRequest(format!(
                "origin '{origin}' must be an http(s) origin or a bare IP"
            )));
        }
    }

    use oxploy_infra::db::entities::web_server_settings;
    use sea_orm::ActiveModelTrait;
    let existing =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let creating = existing.is_none();
    let mut active: web_server_settings::ActiveModel = match existing {
        Some(model) => model.into(),
        None => {
            web_server_settings::ActiveModel { id: Set("default".to_owned()), ..Default::default() }
        }
    };
    active.trusted_origins = Set(Some(serde_json::Value::Array(
        body.origins.iter().map(|o| serde_json::Value::String(o.clone())).collect(),
    )));
    if creating {
        active.insert(&state.db).await?;
    } else {
        active.update(&state.db).await?;
    }

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "settings.trusted_origins",
        "settings",
        Some("default"),
        None,
        Some(body.origins.join(" ").as_str()),
    )
    .await;

    Ok(Json(serde_json::json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Enterprise extras (auth-org plan task 13) — in every build since IAM-025
// ---------------------------------------------------------------------------

/// `GET /sso/forward-auth`: how the auth service of the local host stands.
/// `/servers/{id}/forward-auth` answers it for any server (P09.S04).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/sso/forward-auth",
    operation_id = "sso_get_forward_auth",
    tag = "sso",
    responses((status = OK, body = crate::routers::forward_auth::ForwardAuthStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_forward_auth(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<super::forward_auth::ForwardAuthStatus>, ApiError> {
    auth.require_admin()?;
    Ok(Json(super::forward_auth::status_of(&state, None).await?))
}

#[cfg(test)]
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
        let oidc = req.oidc.as_ref().unwrap();
        assert_eq!(oidc.client_id, "c");
        assert_eq!(oidc.scopes, "openid email profile");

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
