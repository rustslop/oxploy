//! License key management endpoints.
//!
//! Oxploy has no license server (decision O-2: no license keys), so there is
//! no activation path: activation answers `501`, and the status endpoints
//! report the honest unlicensed state. Since IAM-025 (P14.S02) removed the
//! cloud gate, these routes ship in every build — and because nothing is
//! feature-gated any more (decision D-02), the features list reports every
//! capability as enabled.

#![allow(missing_docs)]

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use tracing::instrument;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// License tier.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LicenseTier {
    /// Free / community edition.
    Free,
    /// Pro — single team, limited servers.
    Pro,
    /// Enterprise — unlimited teams, SSO, whitelabeling, priority support.
    Enterprise,
}

/// Current license status response.
#[derive(Debug, Serialize)]
pub struct LicenseStatusResponse {
    pub licensed: bool,
    pub tier: LicenseTier,
    pub license_key: Option<String>,
    /// ISO 8601 expiration date, if applicable.
    pub expires_at: Option<String>,
    /// The email address the license is issued to.
    pub issued_to: Option<String>,
    /// Human-readable status message.
    pub message: String,
}

/// A single feature entry returned by the features endpoint.
#[derive(Debug, Serialize)]
pub struct FeatureEntry {
    pub name: String,
    pub enabled: bool,
    pub description: String,
}

/// Response listing features enabled by the current license.
#[derive(Debug, Serialize)]
pub struct LicenseFeaturesResponse {
    pub tier: LicenseTier,
    pub features: Vec<FeatureEntry>,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// All known feature flags. Nothing is gated by tier any more (decision
/// D-02: every feature is available to everyone), so every entry is enabled
/// regardless of the reported tier — the list stays only for wire
/// compatibility with clients that read it.
fn all_features(_tier: &LicenseTier) -> Vec<FeatureEntry> {
    [
        ("sso", "Single Sign-On via OIDC/SAML providers"),
        ("whitelabel", "Custom logo, colors, and app name"),
        ("audit_log", "Persistent audit log with export"),
        ("custom_roles", "Fine-grained RBAC with custom role definitions"),
        ("volume_backup", "Scheduled volume backups with remote storage"),
        ("cluster", "Multi-server cluster management"),
        ("priority_support", "Priority email and chat support"),
        ("high_availability", "Active-active deployment with automatic failover"),
    ]
    .into_iter()
    .map(|(name, description)| FeatureEntry {
        name: name.into(),
        enabled: true,
        description: description.into(),
    })
    .collect()
}

/// Get the current license status.
///
/// With no activation path there is never a licensed key, so this always
/// reports the community edition truthfully.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/license",
    operation_id = "license_get_license",
    tag = "license",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_license(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<LicenseStatusResponse>, ApiError> {
    auth.require_admin()?;

    Ok(Json(LicenseStatusResponse {
        licensed: false,
        tier: LicenseTier::Free,
        license_key: None,
        expires_at: None,
        issued_to: None,
        message: "No license activated — running in community edition".into(),
    }))
}

/// Activate a license key.
///
/// There is no license server to validate against (decision O-2), so this
/// cannot honestly succeed and answers `501` instead of pretending the key
/// was accepted.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/license/activate",
    operation_id = "license_activate_license",
    tag = "license",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn activate_license(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    Err(ApiError::NotImplemented(
        "License activation is not implemented: Oxploy has no license server (decision O-2)".into(),
    ))
}

/// Deactivate the current license, reverting to community edition.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/license",
    operation_id = "license_deactivate_license",
    tag = "license",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deactivate_license(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    // No activation path exists, so there is never an active license.
    Err(ApiError::NotFound("No active license to deactivate".into()))
}

/// List all features and whether they are enabled under the current license.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/license/features",
    operation_id = "license_get_license_features",
    tag = "license",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_license_features(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<LicenseFeaturesResponse>, ApiError> {
    auth.require_admin()?;

    let tier = LicenseTier::Free;
    let features = all_features(&tier);

    Ok(Json(LicenseFeaturesResponse { tier, features }))
}
