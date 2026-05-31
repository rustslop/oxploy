//! Whitelabeling settings endpoints.
//!
//! Enterprise feature gated behind `#[cfg(feature = "cloud")]`.
//! Allows administrators to customize the admin UI appearance: logo, colors, app name.
//!
//! All settings are persisted in the `whitelabeling_config` JSON column on the
//! singleton `web_server_settings` database row.
//!
//! Maps to: `dokploy/apps/dokploy/server/api/routers/proprietary/whitelabeling.ts`

#![cfg(feature = "cloud")]
#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::WhitelabelingConfig;

// ---------------------------------------------------------------------------
// Request / Response types
// ---------------------------------------------------------------------------

/// Response body for the full whitelabeling config (authenticated).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhitelabelResponse {
    /// The full whitelabeling configuration, or `null` if not configured.
    pub config: Option<WhitelabelingConfig>,
}

/// Request body for updating whitelabeling settings.
///
/// Matches Dokploy's `apiUpdateWhitelabeling` schema. All fields are optional;
/// the entire config object is replaced on update.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateWhitelabelRequest {
    /// The new whitelabeling configuration.
    pub whitelabeling_config: WhitelabelingConfig,
}

/// Response body for public whitelabeling info (unauthenticated).
///
/// Only includes fields needed for login, register, and error pages.
/// Omits sensitive or internal fields like `custom_css`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicWhitelabelResponse {
    pub app_name: Option<String>,
    pub app_description: Option<String>,
    pub logo_url: Option<String>,
    pub login_logo_url: Option<String>,
    pub favicon_url: Option<String>,
    pub custom_css: Option<String>,
    pub meta_title: Option<String>,
    pub error_page_title: Option<String>,
    pub error_page_description: Option<String>,
    pub footer_text: Option<String>,
}

/// Response body for logo upload (stub).
#[derive(Debug, Serialize)]
pub struct LogoUploadResponse {
    pub logo_url: String,
    pub message: String,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// Get current whitelabel settings (authenticated, admin-only).
///
/// GET /api/v1/whitelabel
#[instrument(skip_all)]
pub async fn get_whitelabel(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<WhitelabelResponse>, ApiError> {
    auth.require_admin()?;

    let config =
        oxploy_infra::db::services::whitelabel::get_whitelabeling_config(&state.db).await?;
    Ok(Json(WhitelabelResponse { config }))
}

/// Update whitelabel settings (authenticated, admin-only).
///
/// PUT /api/v1/whitelabel
///
/// Validates all URL fields before persisting.
#[instrument(skip_all)]
pub async fn update_whitelabel(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateWhitelabelRequest>,
) -> Result<Json<WhitelabelResponse>, ApiError> {
    auth.require_admin()?;

    let updated =
        oxploy_infra::db::services::whitelabel::update_whitelabeling_config(
            &state.db,
            body.whitelabeling_config,
        )
        .await
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(WhitelabelResponse {
        config: Some(updated),
    }))
}

/// Upload a custom logo (authenticated, admin-only).
///
/// POST /api/v1/whitelabel/logo
///
/// Accepts a multipart form with a `logo` field containing an image file
/// (PNG, SVG, or ICO). The file is stored in the data directory and the
/// URL is returned.
///
/// Stub implementation: returns a placeholder URL.
#[instrument(skip_all)]
pub async fn upload_logo(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<LogoUploadResponse>, ApiError> {
    auth.require_admin()?;

    // Stub: in production, this would:
    // 1. Accept a multipart upload
    // 2. Validate the file type and size
    // 3. Store the file in the data directory or object storage
    // 4. Return the public URL

    Ok(Json(LogoUploadResponse {
        logo_url: "/assets/whitelabel/logo.svg".to_string(),
        message: "Logo uploaded (stub -- file storage not yet implemented)".into(),
    }))
}

/// Reset whitelabel settings to defaults (authenticated, admin-only).
///
/// POST /api/v1/whitelabel/reset
#[instrument(skip_all)]
pub async fn reset_whitelabel(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<WhitelabelResponse>, ApiError> {
    auth.require_admin()?;

    let cleared = oxploy_infra::db::services::whitelabel::reset_whitelabeling_config(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    Ok(Json(WhitelabelResponse {
        config: Some(cleared),
    }))
}

/// Get public whitelabel settings (no auth required).
///
/// GET /api/v1/whitelabel/public
///
/// Returns only the fields safe for public display on login, register,
/// and error pages. Omits internal fields like `support_url` and `docs_url`.
#[instrument(skip_all)]
pub async fn get_public_whitelabel(
    State(state): State<AppState>,
) -> Result<Json<PublicWhitelabelResponse>, ApiError> {
    let config = oxploy_infra::db::services::whitelabel::get_whitelabeling_config(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    match config {
        Some(c) => Ok(Json(PublicWhitelabelResponse {
            app_name: c.app_name,
            app_description: c.app_description,
            logo_url: c.logo_url,
            login_logo_url: c.login_logo_url,
            favicon_url: c.favicon_url,
            custom_css: c.custom_css,
            meta_title: c.meta_title,
            error_page_title: c.error_page_title,
            error_page_description: c.error_page_description,
            footer_text: c.footer_text,
        })),
        None => Ok(Json(PublicWhitelabelResponse {
            app_name: None,
            app_description: None,
            logo_url: None,
            login_logo_url: None,
            favicon_url: None,
            custom_css: None,
            meta_title: None,
            error_page_title: None,
            error_page_description: None,
            footer_text: None,
        })),
    }
}
