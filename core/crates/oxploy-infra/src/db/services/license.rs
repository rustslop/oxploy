//! License validation, activation, deactivation, and feature gating.
//!
//! Maps to:
//! - `dokploy/packages/server/src/services/proprietary/license-key.ts`
//! - `dokploy/apps/dokploy/server/utils/enterprise.ts`
//! - `dokploy/packages/server/src/utils/crons/enterprise.ts`
//!
//! # License server communication
//!
//! The remote license server URL defaults to `https://licenses-api.dokploy.com`
//! and can be overridden via the `OXPLOY_LICENSE_URL` environment variable.
//! All HTTP calls include the server's public IP for fingerprinting.
//!
//! # Feature gating
//!
//! Enterprise features are gated by a valid license key. The domain layer
//! (`oxploy_domain::permissions::ENTERPRISE_ONLY_RESOURCES`) defines which
//! resource types require a license. This service provides the runtime check
//! (`has_valid_license`) that the API layer calls before allowing access.

use chrono::Utc;
use reqwest::Client;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::db::entities::user;

// ---------------------------------------------------------------------------
// Error types
// ---------------------------------------------------------------------------

/// Errors produced by license operations.
#[derive(Debug, thiserror::Error)]
pub enum LicenseError {
    /// The remote license server could not be reached.
    #[error("Could not reach the license server. Check your connection or try again later.")]
    ServerUnreachable,

    /// The license server returned an error response.
    #[error("License server error: {0}")]
    ServerError(String),

    /// The license key is invalid.
    #[error("Invalid license key")]
    InvalidLicense,

    /// No license key is configured for the user.
    #[error("No license key found")]
    NoLicenseKey,

    /// Enterprise features are not enabled.
    #[error("Enterprise features are not enabled. Please activate enterprise features first.")]
    EnterpriseNotEnabled,

    /// The user was not found.
    #[error("User not found: {0}")]
    UserNotFound(String),

    /// A database error occurred.
    #[error("Database error: {0}")]
    Database(#[from] DbErr),

    /// An HTTP client error occurred.
    #[error("HTTP request error: {0}")]
    Http(#[from] reqwest::Error),
}

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Default remote license server URL.
const DEFAULT_LICENSE_URL: &str = "https://licenses-api.dokploy.com";

/// Return the configured license server URL.
///
/// Reads `OXPLOY_LICENSE_URL` from the environment; falls back to the
/// default Dokploy license API endpoint.
fn license_server_url() -> String {
    std::env::var("OXPLOY_LICENSE_URL").unwrap_or_else(|_| DEFAULT_LICENSE_URL.to_owned())
}

// ---------------------------------------------------------------------------
// Remote license server request / response types
// ---------------------------------------------------------------------------

/// Request body sent to the license server for validate/activate/deactivate.
#[derive(Debug, Serialize)]
struct LicenseRequestBody {
    license_key: String,
    ip: String,
}

/// Response from the license server's validate endpoint.
#[derive(Debug, Deserialize)]
struct ValidateResponse {
    valid: bool,
}

/// Response from the license server's activate endpoint.
#[derive(Debug, Deserialize)]
struct ActivateResponse {
    // The activate endpoint may return metadata; we only need to know it
    // succeeded (HTTP 200).
}

/// Response from the license server's deactivate endpoint.
#[derive(Debug, Deserialize)]
struct DeactivateResponse {
    // Same as activate — success is implicit.
}

/// Response from the public IP discovery service.
#[derive(Debug, Deserialize)]
struct IpResponse {
    ip: String,
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Result of a license validation check.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum LicenseTier {
    /// Free / community edition.
    Free,
    /// Pro — single team, limited servers.
    Pro,
    /// Enterprise — unlimited teams, SSO, whitelabeling, priority support.
    Enterprise,
}

impl std::fmt::Display for LicenseTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Free => write!(f, "free"),
            Self::Pro => write!(f, "pro"),
            Self::Enterprise => write!(f, "enterprise"),
        }
    }
}

/// Summary of the current license status.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LicenseStatus {
    /// Whether the instance has a valid license.
    pub licensed: bool,
    /// The license tier.
    pub tier: LicenseTier,
    /// The license key (masked for display).
    pub license_key: Option<String>,
    /// ISO 8601 expiration date, if applicable.
    pub expires_at: Option<String>,
    /// Email the license is issued to.
    pub issued_to: Option<String>,
}

/// Enterprise settings stored on the user record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnterpriseSettings {
    /// Whether enterprise features are enabled.
    pub enable_enterprise_features: bool,
    /// The stored license key (may be empty).
    pub license_key: Option<String>,
}

/// Feature entry for gating display.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureEntry {
    /// Feature name (unique key).
    pub name: String,
    /// Whether the feature is enabled under the current license.
    pub enabled: bool,
    /// Human-readable description.
    pub description: String,
}

/// All known feature flags and their default state per tier.
pub fn all_features(tier: &LicenseTier) -> Vec<FeatureEntry> {
    let is_enterprise = *tier == LicenseTier::Enterprise;
    let is_pro = *tier == LicenseTier::Pro || is_enterprise;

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
// IP discovery
// ---------------------------------------------------------------------------

/// Fetch the server's public IP address with a fallback.
///
/// Tries `https://api.ipify.org?format=json` first, then falls back to
/// `https://ipinfo.io/json` on failure. Returns `"0.0.0.0"` if both fail
/// (never blocks the license flow for an IP lookup failure).
#[instrument(skip_all)]
async fn get_public_ip(client: &Client) -> String {
    // Primary: ipify
    if let Ok(resp) = client
        .get("https://api.ipify.org?format=json")
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    {
        if let Ok(body) = resp.json::<IpResponse>().await {
            return body.ip;
        }
    }

    // Fallback: ipinfo
    if let Ok(resp) = client
        .get("https://ipinfo.io/json")
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    {
        if let Ok(body) = resp.json::<IpResponse>().await {
            return body.ip;
        }
    }

    "0.0.0.0".to_owned()
}

// ---------------------------------------------------------------------------
// Remote license server operations
// ---------------------------------------------------------------------------

/// Validate a license key against the remote license server.
///
/// Sends `{ licenseKey, ip }` to `{LICENSE_URL}/licenses/validate`.
///
/// # Errors
///
/// Returns [`LicenseError::ServerUnreachable`] if the license server cannot
/// be contacted (DNS failure, connection refused, timeout).
/// Returns [`LicenseError::ServerError`] if the server responds with a
/// non-2xx status.
///
/// # Cancellation safety
///
/// The inner `reqwest` call is cancellation-safe. Dropping the future
/// cancels the HTTP request without leaking resources.
#[instrument(skip_all, fields(license_key_len = license_key.len()))]
pub async fn validate_license_key(license_key: &str) -> Result<bool, LicenseError> {
    let client = Client::new();
    let ip = get_public_ip(&client).await;
    let base_url = license_server_url();
    let url = format!("{base_url}/licenses/validate");

    let resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .json(&LicenseRequestBody {
            license_key: license_key.to_owned(),
            ip,
        })
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| {
            if e.is_connect() || e.is_timeout() {
                tracing::error!(error = %e, "license server unreachable");
                LicenseError::ServerUnreachable
            } else {
                tracing::error!(error = %e, "license validation HTTP error");
                LicenseError::Http(e)
            }
        })?;

    if !resp.status().is_success() {
        let error_data: serde_json::Value =
            resp.json().await.unwrap_or_else(|_| serde_json::json!({}));
        let message = error_data
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Failed to validate license key");
        return Err(LicenseError::ServerError(message.to_owned()));
    }

    let data: ValidateResponse = resp.json().await?;
    Ok(data.valid)
}

/// Activate a license key with the remote license server.
///
/// Sends `{ licenseKey, ip }` to `{LICENSE_URL}/licenses/activate`.
///
/// # Errors
///
/// Same error conditions as [`validate_license_key`].
///
/// # Cancellation safety
///
/// Cancellation-safe (see [`validate_license_key`]).
#[instrument(skip_all, fields(license_key_len = license_key.len()))]
pub async fn activate_license_key(license_key: &str) -> Result<(), LicenseError> {
    let client = Client::new();
    let ip = get_public_ip(&client).await;
    let base_url = license_server_url();
    let url = format!("{base_url}/licenses/activate");

    let resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .json(&LicenseRequestBody {
            license_key: license_key.to_owned(),
            ip,
        })
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| {
            if e.is_connect() || e.is_timeout() {
                tracing::error!(error = %e, "license server unreachable during activation");
                LicenseError::ServerUnreachable
            } else {
                tracing::error!(error = %e, "license activation HTTP error");
                LicenseError::Http(e)
            }
        })?;

    if !resp.status().is_success() {
        let error_data: serde_json::Value =
            resp.json().await.unwrap_or_else(|_| serde_json::json!({}));
        let message = error_data
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Failed to activate license key");
        return Err(LicenseError::ServerError(message.to_owned()));
    }

    // Response body is acknowledged but not needed.
    let _: ActivateResponse = resp.json().await?;
    Ok(())
}

/// Deactivate a license key with the remote license server.
///
/// Sends `{ licenseKey, ip }` to `{LICENSE_URL}/licenses/deactivate`.
/// Errors are logged but do not prevent local cleanup — the caller should
/// still clear the local license state even if this fails.
///
/// # Errors
///
/// Same error conditions as [`validate_license_key`].
///
/// # Cancellation safety
///
/// Cancellation-safe (see [`validate_license_key`]).
#[instrument(skip_all, fields(license_key_len = license_key.len()))]
pub async fn deactivate_license_key(license_key: &str) -> Result<(), LicenseError> {
    let client = Client::new();
    let ip = get_public_ip(&client).await;
    let base_url = license_server_url();
    let url = format!("{base_url}/licenses/deactivate");

    let resp = client
        .post(&url)
        .header("Content-Type", "application/json")
        .json(&LicenseRequestBody {
            license_key: license_key.to_owned(),
            ip,
        })
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| {
            if e.is_connect() || e.is_timeout() {
                tracing::error!(error = %e, "license server unreachable during deactivation");
                LicenseError::ServerUnreachable
            } else {
                tracing::error!(error = %e, "license deactivation HTTP error");
                LicenseError::Http(e)
            }
        })?;

    if !resp.status().is_success() {
        let error_data: serde_json::Value =
            resp.json().await.unwrap_or_else(|_| serde_json::json!({}));
        let message = error_data
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Failed to deactivate license key");
        return Err(LicenseError::ServerError(message.to_owned()));
    }

    let _: DeactivateResponse = resp.json().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// DB-backed license state management
// ---------------------------------------------------------------------------

/// Check whether a user has a valid enterprise license.
///
/// This is the primary runtime check used throughout the API layer for
/// enterprise feature gating. Returns `true` only when both
/// `enable_enterprise_features` and `is_valid_enterprise_license` are `true`
/// on the user record.
///
/// Maps to: `dokploy/apps/dokploy/server/utils/enterprise.ts::hasValidLicense`
///
/// # Errors
///
/// Returns [`LicenseError::Database`] if the query fails.
#[instrument(skip_all, fields(user_id = %user_id))]
pub async fn has_valid_license(db: &DatabaseConnection, user_id: &str) -> Result<bool, LicenseError> {
    let found = user::Entity::find_by_id(user_id).one(db).await?;

    let Some(model) = found else {
        return Ok(false);
    };

    Ok(model.enable_enterprise_features && model.is_valid_enterprise_license)
}

/// Activate a license key for a user.
///
/// Validates that the user exists, is the owner, has enterprise features
/// enabled, then calls the remote license server to activate. On success,
/// persists the license key and marks the license as valid.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/proprietary/license-key.ts::activate`
///
/// # Errors
///
/// - [`LicenseError::UserNotFound`] if the user does not exist.
/// - [`LicenseError::EnterpriseNotEnabled`] if enterprise features are off.
/// - [`LicenseError::ServerUnreachable`] / [`LicenseError::ServerError`] on
///   remote failures.
#[instrument(skip_all, fields(user_id = %user_id))]
pub async fn activate_license_for_user(
    db: &DatabaseConnection,
    user_id: &str,
    license_key: &str,
) -> Result<(), LicenseError> {
    let found = user::Entity::find_by_id(user_id).one(db).await?;

    let model = found.ok_or_else(|| LicenseError::UserNotFound(user_id.to_owned()))?;

    if !model.enable_enterprise_features {
        return Err(LicenseError::EnterpriseNotEnabled);
    }

    // Activate with the remote license server.
    activate_license_key(license_key).await?;

    // Persist the license key and mark as valid.
    let now = Utc::now().naive_utc();
    let mut active: user::ActiveModel = model.into();
    active.license_key = Set(Some(license_key.to_owned()));
    active.is_valid_enterprise_license = Set(true);
    active.updated_at = Set(now);
    active.update(db).await?;

    Ok(())
}

/// Validate the current license for a user against the remote server.
///
/// If the remote validation succeeds, updates `is_valid_enterprise_license`
/// to `true`. If it fails (or throws), the caller should set the flag to
/// `false`.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/proprietary/license-key.ts::validate`
///
/// # Errors
///
/// - [`LicenseError::UserNotFound`] if the user does not exist.
/// - [`LicenseError::NoLicenseKey`] if no license key is stored.
/// - [`LicenseError::EnterpriseNotEnabled`] if enterprise features are off.
/// - Remote errors from [`validate_license_key`].
#[instrument(skip_all, fields(user_id = %user_id))]
pub async fn validate_license_for_user(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<bool, LicenseError> {
    let found = user::Entity::find_by_id(user_id).one(db).await?;

    let model = found.ok_or_else(|| LicenseError::UserNotFound(user_id.to_owned()))?;

    let stored_key = model.license_key.as_deref().ok_or(LicenseError::NoLicenseKey)?;

    if !model.enable_enterprise_features {
        return Err(LicenseError::EnterpriseNotEnabled);
    }

    let valid = validate_license_key(stored_key).await?;

    if valid {
        let now = Utc::now().naive_utc();
        let mut active: user::ActiveModel = model.into();
        active.is_valid_enterprise_license = Set(true);
        active.updated_at = Set(now);
        active.update(db).await?;
    }

    Ok(valid)
}

/// Deactivate the license for a user.
///
/// Attempts to deactivate on the remote server (best-effort — errors are
/// logged but not propagated). Then clears the local license key and marks
/// the license as invalid.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/proprietary/license-key.ts::deactivate`
///
/// # Errors
///
/// - [`LicenseError::UserNotFound`] if the user does not exist.
/// - [`LicenseError::NoLicenseKey`] if no license key is stored.
#[instrument(skip_all, fields(user_id = %user_id))]
pub async fn deactivate_license_for_user(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<(), LicenseError> {
    let found = user::Entity::find_by_id(user_id).one(db).await?;

    let model = found.ok_or_else(|| LicenseError::UserNotFound(user_id.to_owned()))?;

    let stored_key = model.license_key.as_deref().ok_or(LicenseError::NoLicenseKey)?;

    // Best-effort remote deactivation — swallow errors.
    if let Err(err) = deactivate_license_key(stored_key).await {
        tracing::warn!(error = %err, "failed to deactivate license key remotely, proceeding with local cleanup");
    }

    // Clear local license state.
    let now = Utc::now().naive_utc();
    let mut active: user::ActiveModel = model.into();
    active.license_key = Set(None);
    active.is_valid_enterprise_license = Set(false);
    active.updated_at = Set(now);
    active.update(db).await?;

    Ok(())
}

/// Retrieve enterprise settings for a user.
///
/// Returns the `enable_enterprise_features` flag and the stored license key.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/proprietary/license-key.ts::getEnterpriseSettings`
///
/// # Errors
///
/// - [`LicenseError::UserNotFound`] if the user does not exist.
#[instrument(skip_all, fields(user_id = %user_id))]
pub async fn get_enterprise_settings(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<EnterpriseSettings, LicenseError> {
    let found = user::Entity::find_by_id(user_id).one(db).await?;

    let model = found.ok_or_else(|| LicenseError::UserNotFound(user_id.to_owned()))?;

    Ok(EnterpriseSettings {
        enable_enterprise_features: model.enable_enterprise_features,
        license_key: model.license_key,
    })
}

/// Update enterprise settings for a user.
///
/// Currently supports toggling `enable_enterprise_features`.
///
/// Maps to: `dokploy/apps/dokploy/server/api/routers/proprietary/license-key.ts::updateEnterpriseSettings`
///
/// # Errors
///
/// - [`LicenseError::UserNotFound`] if the user does not exist.
#[instrument(skip_all, fields(user_id = %user_id))]
pub async fn update_enterprise_features(
    db: &DatabaseConnection,
    user_id: &str,
    enable_enterprise_features: bool,
) -> Result<(), LicenseError> {
    let found = user::Entity::find_by_id(user_id).one(db).await?;

    let model = found.ok_or_else(|| LicenseError::UserNotFound(user_id.to_owned()))?;

    let now = Utc::now().naive_utc();
    let mut active: user::ActiveModel = model.into();
    active.enable_enterprise_features = Set(enable_enterprise_features);
    active.updated_at = Set(now);
    active.update(db).await?;

    Ok(())
}

/// Run the periodic enterprise license validation cron job.
///
/// Finds all users with a non-null license key and enterprise features
/// enabled, validates each license key against the remote server, and
/// marks invalid licenses as `is_valid_enterprise_license = false`.
///
/// Maps to: `dokploy/packages/server/src/utils/crons/enterprise.ts::initEnterpriseBackupCronJobs`
///
/// # Errors
///
/// Returns the first database error encountered. Remote validation errors
/// for individual users are handled gracefully (license marked invalid).
///
/// # Cancellation safety
///
/// Each user validation is independent. Cancellation between user checks
/// is safe — already-processed users retain their updated state.
#[instrument(skip_all)]
pub async fn run_enterprise_license_cron(db: &DatabaseConnection) -> Result<(), LicenseError> {
    let users = user::Entity::find()
        .filter(user::Column::LicenseKey.is_not_null())
        .filter(user::Column::EnableEnterpriseFeatures.eq(true))
        .filter(user::Column::IsValidEnterpriseLicense.eq(true))
        .all(db)
        .await?;

    for model in users {
        let license_key = match model.license_key.as_deref() {
            Some(k) if !k.is_empty() => k,
            _ => continue,
        };

        tracing::info!(user_id = %model.id, "validating enterprise license key");

        match validate_license_key(license_key).await {
            Ok(true) => {
                tracing::info!(user_id = %model.id, "license key is valid");
            }
            Ok(false) => {
                tracing::warn!(user_id = %model.id, "license key is invalid, marking as invalid");
                let now = Utc::now().naive_utc();
                let mut active: user::ActiveModel = model.into();
                active.is_valid_enterprise_license = Set(false);
                active.updated_at = Set(now);
                active.update(db).await?;
            }
            Err(err) => {
                tracing::warn!(user_id = %model.id, error = %err, "license validation failed, marking as invalid");
                let now = Utc::now().naive_utc();
                let mut active: user::ActiveModel = model.into();
                active.is_valid_enterprise_license = Set(false);
                active.updated_at = Set(now);
                active.update(db).await?;
            }
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Mask a license key for safe display: show first 4 and last 4 chars.
///
/// ```text
/// mask_key("ABCDEFGHIJKLMNOP") -> "ABCD********IJKL"
/// ```
pub fn mask_key(key: &str) -> String {
    if key.len() <= 8 {
        return "*".repeat(key.len());
    }
    let head = &key[..4];
    let tail = &key[key.len() - 4..];
    format!("{head}{}{tail}", "*".repeat(key.len() - 8))
}

/// Determine the license tier from a key prefix.
///
/// This is a convention-based mapping used for local feature gating
/// before the remote server responds with authoritative tier data.
/// Key prefixes:
/// - `ent_` -> Enterprise
/// - `pro_` -> Pro
/// - anything else -> Free (will be corrected by remote validation)
pub fn tier_from_key_prefix(key: &str) -> LicenseTier {
    if key.starts_with("ent_") {
        LicenseTier::Enterprise
    } else if key.starts_with("pro_") {
        LicenseTier::Pro
    } else {
        LicenseTier::Free
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ── mask_key tests ─────────────────────────────────────────────────

    #[test]
    fn mask_key_short_key() {
        assert_eq!(mask_key("AB"), "**");
        assert_eq!(mask_key("ABCDEFGH"), "********");
    }

    #[test]
    fn mask_key_long_key() {
        assert_eq!(mask_key("ABCDEFGHIJKLMNOP"), "ABCD********IJKL");
    }

    #[test]
    fn mask_key_exactly_9_chars() {
        assert_eq!(mask_key("ABCDEFGHI"), "ABCD*FGHI");
    }

    // ── tier_from_key_prefix tests ─────────────────────────────────────

    #[test]
    fn tier_enterprise_prefix() {
        assert_eq!(tier_from_key_prefix("ent_some-key"), LicenseTier::Enterprise);
    }

    #[test]
    fn tier_pro_prefix() {
        assert_eq!(tier_from_key_prefix("pro_some-key"), LicenseTier::Pro);
    }

    #[test]
    fn tier_unknown_prefix_is_free() {
        assert_eq!(tier_from_key_prefix("abc_some-key"), LicenseTier::Free);
        assert_eq!(tier_from_key_prefix("random-key"), LicenseTier::Free);
    }

    // ── LicenseTier display tests ──────────────────────────────────────

    #[test]
    fn tier_display() {
        assert_eq!(LicenseTier::Free.to_string(), "free");
        assert_eq!(LicenseTier::Pro.to_string(), "pro");
        assert_eq!(LicenseTier::Enterprise.to_string(), "enterprise");
    }

    // ── Feature gating tests ───────────────────────────────────────────

    #[test]
    fn all_features_free_tier() {
        let features = all_features(&LicenseTier::Free);
        assert!(features.iter().all(|f| !f.enabled));
        assert_eq!(features.len(), 8);
    }

    #[test]
    fn all_features_pro_tier() {
        let features = all_features(&LicenseTier::Pro);
        let enabled: Vec<&str> = features.iter().filter(|f| f.enabled).map(|f| f.name.as_str()).collect();
        assert!(enabled.contains(&"audit_log"));
        assert!(enabled.contains(&"custom_roles"));
        assert!(enabled.contains(&"volume_backup"));
        assert!(!enabled.contains(&"sso"));
        assert!(!enabled.contains(&"whitelabel"));
        assert!(!enabled.contains(&"cluster"));
    }

    #[test]
    fn all_features_enterprise_tier() {
        let features = all_features(&LicenseTier::Enterprise);
        assert!(features.iter().all(|f| f.enabled));
    }

    // ── Error display tests ────────────────────────────────────────────

    #[test]
    fn license_error_display() {
        let err = LicenseError::ServerUnreachable;
        assert!(err.to_string().contains("Could not reach"));

        let err = LicenseError::ServerError("bad key".into());
        assert!(err.to_string().contains("bad key"));

        let err = LicenseError::InvalidLicense;
        assert!(err.to_string().contains("Invalid license key"));

        let err = LicenseError::NoLicenseKey;
        assert!(err.to_string().contains("No license key"));

        let err = LicenseError::EnterpriseNotEnabled;
        assert!(err.to_string().contains("Enterprise features are not enabled"));

        let err = LicenseError::UserNotFound("user_123".into());
        assert!(err.to_string().contains("user_123"));
    }

    // ── EnterpriseSettings serde roundtrip ──────────────────────────────

    #[test]
    fn enterprise_settings_serde_roundtrip() {
        let settings = EnterpriseSettings {
            enable_enterprise_features: true,
            license_key: Some("ent_test-key-123".into()),
        };
        let json = serde_json::to_string(&settings).expect("serialize");
        let back: EnterpriseSettings = serde_json::from_str(&json).expect("deserialize");
        assert!(back.enable_enterprise_features);
        assert_eq!(back.license_key.as_deref(), Some("ent_test-key-123"));
    }

    // ── LicenseStatus serde roundtrip ──────────────────────────────────

    #[test]
    fn license_status_serde_roundtrip() {
        let status = LicenseStatus {
            licensed: true,
            tier: LicenseTier::Enterprise,
            license_key: Some("ABCD********IJKL".into()),
            expires_at: Some("2026-12-31T23:59:59Z".into()),
            issued_to: Some("admin@example.com".into()),
        };
        let json = serde_json::to_string(&status).expect("serialize");
        let back: LicenseStatus = serde_json::from_str(&json).expect("deserialize");
        assert!(back.licensed);
        assert_eq!(back.tier, LicenseTier::Enterprise);
        assert_eq!(back.license_key.as_deref(), Some("ABCD********IJKL"));
    }

    // ── FeatureEntry serde roundtrip ───────────────────────────────────

    #[test]
    fn feature_entry_serde_roundtrip() {
        let entry = FeatureEntry {
            name: "sso".into(),
            enabled: true,
            description: "Single Sign-On".into(),
        };
        let json = serde_json::to_string(&entry).expect("serialize");
        let back: FeatureEntry = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.name, "sso");
        assert!(back.enabled);
    }

    // ── license_server_url test ────────────────────────────────────────

    #[test]
    fn license_server_url_default() {
        // Clear env to ensure we get the default
        #[allow(unsafe_code)]
        unsafe { std::env::remove_var("OXPLOY_LICENSE_URL"); }
        let url = license_server_url();
        assert_eq!(url, "https://licenses-api.dokploy.com");
    }

    // ── LicenseError from DbErr ────────────────────────────────────────

    #[test]
    fn license_error_from_db_err() {
        let db_err = DbErr::RecordNotFound("test".into());
        let license_err: LicenseError = db_err.into();
        assert!(matches!(license_err, LicenseError::Database(_)));
    }
}
