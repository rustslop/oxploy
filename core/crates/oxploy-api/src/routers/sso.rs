//! SSO (Single Sign-On) provider management endpoints.
//!
//! Enterprise feature gated behind `#[cfg(feature = "cloud")]`.
//! Provides CRUD for OIDC/SAML identity providers and stub login/callback flows.
//!
//! Maps to: dokploy (enterprise SSO — planned Rust equivalent)

#![cfg(feature = "cloud")]
#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// Supported SSO protocol.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SsoProtocol {
    /// OpenID Connect.
    Oidc,
    /// SAML 2.0.
    Saml,
}

/// Response for a single SSO provider.
#[derive(Debug, Clone, Serialize)]
pub struct SsoProviderResponse {
    pub id: String,
    pub name: String,
    pub protocol: SsoProtocol,
    pub client_id: String,
    /// OIDC: authorization endpoint. SAML: IdP SSO URL.
    pub authorization_url: String,
    /// Scopes (OIDC) or entity ID (SAML).
    pub scopes_or_entity_id: String,
    pub enabled: bool,
    pub created_at: String,
}

/// Request body for creating an SSO provider.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateSsoProviderRequest {
    #[garde(length(min = 1, max = 128))]
    pub name: String,
    pub protocol: SsoProtocol,
    #[garde(length(min = 1, max = 512))]
    pub client_id: String,
    /// OIDC: client secret. SAML: private key / certificate (base64).
    #[garde(length(min = 1, max = 4096))]
    pub client_secret: String,
    /// OIDC: authorization endpoint URL.
    /// SAML: IdP SSO URL.
    #[garde(url)]
    pub authorization_url: String,
    /// OIDC: token endpoint URL. SAML: IdP entity ID.
    #[garde(length(min = 1, max = 512))]
    pub token_url: String,
    /// OIDC: userinfo endpoint URL. SAML: not used.
    pub userinfo_url: Option<String>,
    /// OIDC: space-separated scopes. SAML: not used.
    pub scopes: Option<String>,
    /// OIDC: JWKS URI for token verification. SAML: not used.
    pub jwks_uri: Option<String>,
}

/// Request body for updating an SSO provider.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateSsoProviderRequest {
    #[garde(length(min = 1, max = 128))]
    pub name: Option<String>,
    pub protocol: Option<SsoProtocol>,
    #[garde(length(min = 1, max = 512))]
    pub client_id: Option<String>,
    /// OIDC: client secret. SAML: private key / certificate (base64).
    #[garde(length(min = 1, max = 4096))]
    pub client_secret: Option<String>,
    #[garde(url)]
    pub authorization_url: Option<String>,
    #[garde(length(min = 1, max = 512))]
    pub token_url: Option<String>,
    pub userinfo_url: Option<String>,
    pub scopes: Option<String>,
    pub jwks_uri: Option<String>,
    pub enabled: Option<bool>,
}

/// Query parameters for SSO callback.
#[derive(Debug, Deserialize)]
pub struct SsoCallbackQuery {
    pub code: String,
    pub state: Option<String>,
}

/// SSO callback response (stub).
#[derive(Debug, Serialize)]
pub struct SsoCallbackResponse {
    pub status: String,
    pub message: String,
    /// Placeholder session token.
    pub session_token: String,
}

// ---------------------------------------------------------------------------
// In-memory stub store
// ---------------------------------------------------------------------------

/// Placeholder for a persisted SSO provider.
#[derive(Debug, Clone)]
struct StubProvider {
    id: String,
    name: String,
    protocol: SsoProtocol,
    client_id: String,
    client_secret: String,
    authorization_url: String,
    token_url: String,
    userinfo_url: Option<String>,
    scopes: Option<String>,
    jwks_uri: Option<String>,
    enabled: bool,
    created_at: String,
}

use std::sync::LazyLock;
use tokio::sync::RwLock;
use tracing::instrument;

static SSO_STORE: LazyLock<RwLock<Vec<StubProvider>>> = LazyLock::new(|| RwLock::new(Vec::new()));

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// List all configured SSO providers.
#[instrument(skip_all)]
pub async fn list_providers(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<Vec<SsoProviderResponse>>, ApiError> {
    auth.require_admin()?;

    let store = SSO_STORE.read().await;
    let providers: Vec<SsoProviderResponse> = store
        .iter()
        .map(|p| SsoProviderResponse {
            id: p.id.clone(),
            name: p.name.clone(),
            protocol: p.protocol.clone(),
            client_id: p.client_id.clone(),
            authorization_url: p.authorization_url.clone(),
            scopes_or_entity_id: p.scopes.clone().unwrap_or_default(),
            enabled: p.enabled,
            created_at: p.created_at.clone(),
        })
        .collect();

    Ok(Json(providers))
}

/// Add a new SSO provider.
#[instrument(skip_all)]
pub async fn create_provider(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<CreateSsoProviderRequest>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_admin()?;

    body.validate()?;

    let id = ulid::Ulid::new().to_string();
    let created_at = chrono::Utc::now().to_rfc3339();

    let provider = StubProvider {
        id: id.clone(),
        name: body.name,
        protocol: body.protocol,
        client_id: body.client_id,
        client_secret: body.client_secret,
        authorization_url: body.authorization_url,
        token_url: body.token_url,
        userinfo_url: body.userinfo_url,
        scopes: body.scopes,
        jwks_uri: body.jwks_uri,
        enabled: true,
        created_at: created_at.clone(),
    };

    let mut store = SSO_STORE.write().await;
    store.push(provider);

    let created = store
        .last()
        .ok_or_else(|| ApiError::Internal("SSO provider was not persisted".into()))?;

    let response = SsoProviderResponse {
        id,
        name: created.name.clone(),
        protocol: created.protocol.clone(),
        client_id: created.client_id.clone(),
        authorization_url: created.authorization_url.clone(),
        scopes_or_entity_id: created.scopes.clone().unwrap_or_default(),
        enabled: true,
        created_at,
    };

    Ok(Json(response))
}

/// Get details of a specific SSO provider.
#[instrument(skip_all)]
pub async fn get_provider(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_admin()?;

    let store = SSO_STORE.read().await;
    let provider = store
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {id} not found")))?;

    Ok(Json(SsoProviderResponse {
        id: provider.id.clone(),
        name: provider.name.clone(),
        protocol: provider.protocol.clone(),
        client_id: provider.client_id.clone(),
        authorization_url: provider.authorization_url.clone(),
        scopes_or_entity_id: provider.scopes.clone().unwrap_or_default(),
        enabled: provider.enabled,
        created_at: provider.created_at.clone(),
    }))
}

/// Update an existing SSO provider.
#[instrument(skip_all)]
pub async fn update_provider(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSsoProviderRequest>,
) -> Result<Json<SsoProviderResponse>, ApiError> {
    auth.require_admin()?;

    body.validate()?;

    let mut store = SSO_STORE.write().await;
    let provider = store
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {id} not found")))?;

    if let Some(name) = body.name {
        provider.name = name;
    }
    if let Some(protocol) = body.protocol {
        provider.protocol = protocol;
    }
    if let Some(client_id) = body.client_id {
        provider.client_id = client_id;
    }
    if let Some(client_secret) = body.client_secret {
        provider.client_secret = client_secret;
    }
    if let Some(authorization_url) = body.authorization_url {
        provider.authorization_url = authorization_url;
    }
    if let Some(token_url) = body.token_url {
        provider.token_url = token_url;
    }
    if let Some(userinfo_url) = body.userinfo_url {
        provider.userinfo_url = Some(userinfo_url);
    }
    if let Some(scopes) = body.scopes {
        provider.scopes = Some(scopes);
    }
    if let Some(jwks_uri) = body.jwks_uri {
        provider.jwks_uri = Some(jwks_uri);
    }
    if let Some(enabled) = body.enabled {
        provider.enabled = enabled;
    }

    let response = SsoProviderResponse {
        id: provider.id.clone(),
        name: provider.name.clone(),
        protocol: provider.protocol.clone(),
        client_id: provider.client_id.clone(),
        authorization_url: provider.authorization_url.clone(),
        scopes_or_entity_id: provider.scopes.clone().unwrap_or_default(),
        enabled: provider.enabled,
        created_at: provider.created_at.clone(),
    };

    Ok(Json(response))
}

/// Delete an SSO provider.
#[instrument(skip_all)]
pub async fn delete_provider(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    let mut store = SSO_STORE.write().await;
    let len_before = store.len();
    store.retain(|p| p.id != id);

    if store.len() == len_before {
        return Err(ApiError::NotFound(format!("SSO provider {id} not found")));
    }

    Ok(Json(serde_json::json!({ "status": "ok", "deleted": id })))
}

/// Initiate SSO login — redirect to the identity provider.
///
/// For OIDC: returns the authorization URL the client should redirect to.
/// For SAML: returns the IdP SSO URL with a base64-encoded AuthnRequest.
#[instrument(skip_all)]
pub async fn sso_login(
    auth: AuthUser,
    State(_state): State<AppState>,
    Path(provider_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    let store = SSO_STORE.read().await;
    let provider = store
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    if !provider.enabled {
        return Err(ApiError::Forbidden(format!(
            "SSO provider {provider_id} is disabled"
        )));
    }

    // Stub: generate a placeholder authorization URL.
    // In production, this would build the full OIDC authorize URL or SAML AuthnRequest.
    let redirect_url = match provider.protocol {
        SsoProtocol::Oidc => {
            format!(
                "{}?client_id={}&response_type=code&redirect_uri=/api/v1/sso/{}/callback&scope={}",
                provider.authorization_url,
                provider.client_id,
                provider.id,
                provider.scopes.as_deref().unwrap_or("openid email profile")
            )
        }
        SsoProtocol::Saml => {
            // Placeholder SAML redirect
            format!("{}?SAMLRequest=stub", provider.authorization_url)
        }
    };

    Ok(Json(serde_json::json!({
        "redirect_url": redirect_url,
        "state": "stub-state-value",
        "provider_id": provider.id,
        "protocol": format!("{:?}", provider.protocol).to_lowercase()
    })))
}

/// Handle the IdP callback after SSO authentication.
///
/// For OIDC: exchanges the authorization code for tokens.
/// For SAML: validates the SAML response and extracts attributes.
///
/// Returns a stub session token. In production, this would:
/// 1. Verify the IdP's signature
/// 2. Exchange the code for ID/access tokens
/// 3. Extract user attributes (email, name, groups)
/// 4. Create or link a local user account
/// 5. Issue a session cookie
#[instrument(skip_all)]
pub async fn sso_callback(
    State(_state): State<AppState>,
    Path(provider_id): Path<String>,
    Query(_query): Query<SsoCallbackQuery>,
) -> Result<Json<SsoCallbackResponse>, ApiError> {
    // Note: no auth required here — the IdP callback arrives from the browser
    // with a code/state pair, not an Oxploy session cookie.

    let store = SSO_STORE.read().await;
    let _provider = store
        .iter()
        .find(|p| p.id == provider_id)
        .ok_or_else(|| ApiError::NotFound(format!("SSO provider {provider_id} not found")))?;

    // Stub: in production, exchange `query.code` with the IdP's token endpoint
    // and extract user claims to create/link a local account.

    Ok(Json(SsoCallbackResponse {
        status: "ok".into(),
        message: "SSO authentication stub — token exchange not yet implemented".into(),
        session_token: "stub-session-token".into(),
    }))
}
