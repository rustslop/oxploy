//! License key management endpoints.
//!
//! Enterprise feature gated behind `#[cfg(feature = "cloud")]`.
//! Oxploy has no license server (decision O-2: no license keys), so there is
//! no activation path: activation answers `501`, and the status endpoints
//! report the honest unlicensed state.

#![cfg(feature = "cloud")]
#![allow(missing_docs, clippy::missing_errors_doc)]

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

/// All known feature flags and their default state per tier.
fn all_features(tier: &LicenseTier) -> Vec<FeatureEntry> {
    let is_enterprise = tier == &LicenseTier::Enterprise;
    let is_pro = tier == &LicenseTier::Pro || is_enterprise;

    vec![
        FeatureEntry {
            name: "sso".into(),
            enabled: is_enterprise,
            description: "Single Sign-On via OIDC/SAML providers".into(),
        },
        FeatureEntry {
            name: "whitelabel".into(),
            enabled: is_enterprise,
            description: "Custom logo, colors, and app name".into(),
        },
        FeatureEntry {
            name: "audit_log".into(),
            enabled: is_pro,
            description: "Persistent audit log with export".into(),
        },
        FeatureEntry {
            name: "custom_roles".into(),
            enabled: is_pro,
            description: "Fine-grained RBAC with custom role definitions".into(),
        },
        FeatureEntry {
            name: "volume_backup".into(),
            enabled: is_pro,
            description: "Scheduled volume backups with remote storage".into(),
        },
        FeatureEntry {
            name: "cluster".into(),
            enabled: is_enterprise,
            description: "Multi-server cluster management".into(),
        },
        FeatureEntry {
            name: "priority_support".into(),
            enabled: is_enterprise,
            description: "Priority email and chat support".into(),
        },
        FeatureEntry {
            name: "high_availability".into(),
            enabled: is_enterprise,
            description: "Active-active deployment with automatic failover".into(),
        },
    ]
}

/// Get the current license status.
///
/// With no activation path there is never a licensed key, so this always
/// reports the community edition truthfully.
#[instrument(skip_all)]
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
pub async fn get_license_features(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<LicenseFeaturesResponse>, ApiError> {
    auth.require_admin()?;

    let tier = LicenseTier::Free;
    let features = all_features(&tier);

    Ok(Json(LicenseFeaturesResponse { tier, features }))
}
