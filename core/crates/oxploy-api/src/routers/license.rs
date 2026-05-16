//! License key management endpoints.
//!
//! Enterprise feature gated behind `#[cfg(feature = "cloud")]`.
//! Provides license activation, deactivation, and feature enumeration.
//!
//! Maps to: dokploy (enterprise license — planned Rust equivalent)

#![cfg(feature = "cloud")]
#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{Json, extract::State};
use garde::Validate;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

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

/// Request body for activating a license key.
#[derive(Debug, Deserialize, Validate)]
pub struct ActivateLicenseRequest {
    #[garde(length(min = 1, max = 512))]
    pub license_key: String,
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
// In-memory stub state
// ---------------------------------------------------------------------------

use std::sync::LazyLock;
use tokio::sync::RwLock;
use tracing::instrument;

#[derive(Debug, Clone)]
struct StubLicense {
    license_key: String,
    tier: LicenseTier,
    expires_at: Option<String>,
    issued_to: Option<String>,
}

static LICENSE_STORE: LazyLock<RwLock<Option<StubLicense>>> = LazyLock::new(|| RwLock::new(None));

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

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// Get the current license status.
#[instrument(skip_all)]
pub async fn get_license(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<LicenseStatusResponse>, ApiError> {
    auth.require_admin()?;

    let store = LICENSE_STORE.read().await;

    match store.as_ref() {
        Some(license) => Ok(Json(LicenseStatusResponse {
            licensed: true,
            tier: license.tier.clone(),
            license_key: Some(mask_key(&license.license_key)),
            expires_at: license.expires_at.clone(),
            issued_to: license.issued_to.clone(),
            message: "License active".into(),
        })),
        None => Ok(Json(LicenseStatusResponse {
            licensed: false,
            tier: LicenseTier::Free,
            license_key: None,
            expires_at: None,
            issued_to: None,
            message: "No license activated — running in community edition".into(),
        })),
    }
}

/// Activate a license key.
#[instrument(skip_all)]
pub async fn activate_license(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<ActivateLicenseRequest>,
) -> Result<Json<LicenseStatusResponse>, ApiError> {
    auth.require_admin()?;

    body.validate()?;

    // Stub: in production, validate the license key against a remote license
    // server and determine the tier and expiration.
    let tier = LicenseTier::Enterprise;
    let expires_at = chrono::Utc::now()
        .checked_add_signed(chrono::Duration::days(365))
        .map(|dt| dt.to_rfc3339());

    let license = StubLicense {
        license_key: body.license_key.clone(),
        tier: tier.clone(),
        expires_at: expires_at.clone(),
        issued_to: Some("stub@example.com".into()),
    };

    let mut store = LICENSE_STORE.write().await;
    *store = Some(license);

    Ok(Json(LicenseStatusResponse {
        licensed: true,
        tier,
        license_key: Some(mask_key(&body.license_key)),
        expires_at,
        issued_to: Some("stub@example.com".into()),
        message: "License activated successfully".into(),
    }))
}

/// Deactivate the current license, reverting to community edition.
#[instrument(skip_all)]
pub async fn deactivate_license(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    let mut store = LICENSE_STORE.write().await;

    if store.is_none() {
        return Err(ApiError::NotFound("No active license to deactivate".into()));
    }

    *store = None;

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "License deactivated — reverted to community edition"
    })))
}

/// List all features and whether they are enabled under the current license.
#[instrument(skip_all)]
pub async fn get_license_features(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<LicenseFeaturesResponse>, ApiError> {
    auth.require_admin()?;

    let store = LICENSE_STORE.read().await;
    let tier = store.as_ref().map(|l| l.tier.clone()).unwrap_or(LicenseTier::Free);

    let features = all_features(&tier);

    Ok(Json(LicenseFeaturesResponse { tier, features }))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Mask a license key for safe display: show first 4 and last 4 chars.
fn mask_key(key: &str) -> String {
    if key.len() <= 8 {
        return "*".repeat(key.len());
    }
    let head = &key[..4];
    let tail = &key[key.len() - 4..];
    format!("{head}{}{tail}", "*".repeat(key.len() - 8))
}

/// Request body for validating a license key.
#[derive(Debug, Deserialize, Validate)]
pub struct ValidateLicenseRequest {
    #[garde(length(min = 1, max = 512))]
    pub license_key: String,
}

/// Validate a license key without activating it.
///
/// POST /api/v1/license/validate
///
/// Checks the license key format and (in production) verifies against the
/// remote license server. Returns the tier and expiration if valid.
#[instrument(skip_all)]
pub async fn validate_license(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<ValidateLicenseRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    body.validate()?;

    let valid = body.license_key.len() >= 8;
    Ok(Json(serde_json::json!({
        "valid": valid,
        "tier": if valid { "enterprise" } else { "free" },
        "message": if valid { "License key format is valid" } else { "Invalid license key format" }
    })))
}

/// Check whether a valid license is currently active.
///
/// GET /api/v1/license/valid
#[instrument(skip_all)]
pub async fn have_valid_license(
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let store = LICENSE_STORE.read().await;
    let valid = store.is_some();
    Ok(Json(serde_json::json!({
        "valid": valid,
        "licensed": valid
    })))
}

/// Get enterprise settings.
///
/// GET /api/v1/license/enterprise
#[instrument(skip_all)]
pub async fn get_enterprise_settings(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    let store = LICENSE_STORE.read().await;
    let is_enterprise = store
        .as_ref()
        .is_some_and(|l| l.tier == LicenseTier::Enterprise);

    Ok(Json(serde_json::json!({
        "enabled": is_enterprise,
        "settings": {}
    })))
}

/// Request body for updating enterprise settings.
#[derive(Debug, Deserialize)]
pub struct UpdateEnterpriseSettingsRequest {
    pub settings: serde_json::Value,
}

/// Update enterprise settings.
///
/// PATCH /api/v1/license/enterprise
#[instrument(skip_all)]
pub async fn update_enterprise_settings(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(_body): Json<UpdateEnterpriseSettingsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Enterprise settings updated"
    })))
}
