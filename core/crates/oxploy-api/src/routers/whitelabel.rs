//! Whitelabeling settings endpoints.
//!
//! Enterprise feature gated behind `#[cfg(feature = "cloud")]`.
//! Allows administrators to customize the admin UI appearance: logo, colors, app name.
//!
//! Maps to: dokploy (enterprise whitelabel — planned Rust equivalent)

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

/// Current whitelabel settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhitelabelSettings {
    /// Custom application name shown in the admin UI.
    pub app_name: String,
    /// Primary brand color (hex, e.g. "#6366f1").
    pub primary_color: String,
    /// Secondary brand color (hex).
    pub secondary_color: String,
    /// Accent color (hex).
    pub accent_color: String,
    /// URL to the custom logo, or `None` for the default.
    pub logo_url: Option<String>,
    /// URL to the custom favicon, or `None` for the default.
    pub favicon_url: Option<String>,
    /// Custom CSS injected into the admin SPA.
    pub custom_css: Option<String>,
    /// Custom HTML injected into the admin SPA `<head>`.
    pub custom_head_html: Option<String>,
    /// Whether whitelabel settings have been explicitly configured.
    pub configured: bool,
}

impl Default for WhitelabelSettings {
    fn default() -> Self {
        Self {
            app_name: "Oxploy".into(),
            primary_color: "#6366f1".into(),
            secondary_color: "#0f172a".into(),
            accent_color: "#06b6d4".into(),
            logo_url: None,
            favicon_url: None,
            custom_css: None,
            custom_head_html: None,
            configured: false,
        }
    }
}

/// Request body for updating whitelabel settings.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateWhitelabelRequest {
    #[garde(length(min = 1, max = 64))]
    pub app_name: Option<String>,
    /// Hex color string (e.g. "#6366f1").
    #[garde(length(min = 7, max = 7))]
    pub primary_color: Option<String>,
    #[garde(length(min = 7, max = 7))]
    pub secondary_color: Option<String>,
    #[garde(length(min = 7, max = 7))]
    pub accent_color: Option<String>,
    #[garde(skip)]
    pub custom_css: Option<String>,
    #[garde(skip)]
    pub custom_head_html: Option<String>,
}

/// Response after uploading a logo.
#[derive(Debug, Serialize)]
pub struct LogoUploadResponse {
    pub logo_url: String,
    pub message: String,
}

// ---------------------------------------------------------------------------
// In-memory stub state
// ---------------------------------------------------------------------------

use std::sync::LazyLock;
use tokio::sync::RwLock;
use tracing::instrument;

static WHITELABEL_STORE: LazyLock<RwLock<WhitelabelSettings>> =
    LazyLock::new(|| RwLock::new(WhitelabelSettings::default()));

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// Get current whitelabel settings.
#[instrument(skip_all)]
pub async fn get_whitelabel(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    auth.require_admin()?;

    let store = WHITELABEL_STORE.read().await;
    Ok(Json(store.clone()))
}

/// Update whitelabel settings.
///
/// Only the fields present in the request body are updated; omitted fields
/// retain their current values.
#[instrument(skip_all)]
pub async fn update_whitelabel(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<UpdateWhitelabelRequest>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    auth.require_admin()?;

    body.validate()?;

    let mut store = WHITELABEL_STORE.write().await;

    if let Some(app_name) = body.app_name {
        store.app_name = app_name;
    }
    if let Some(primary_color) = body.primary_color {
        store.primary_color = primary_color;
    }
    if let Some(secondary_color) = body.secondary_color {
        store.secondary_color = secondary_color;
    }
    if let Some(accent_color) = body.accent_color {
        store.accent_color = accent_color;
    }
    if let Some(custom_css) = body.custom_css {
        store.custom_css = Some(custom_css);
    }
    if let Some(custom_head_html) = body.custom_head_html {
        store.custom_head_html = Some(custom_head_html);
    }

    store.configured = true;

    Ok(Json(store.clone()))
}

/// Upload a custom logo.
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

    let logo_url = "/assets/whitelabel/logo.svg".to_string();

    let mut store = WHITELABEL_STORE.write().await;
    store.logo_url = Some(logo_url.clone());
    store.configured = true;

    Ok(Json(LogoUploadResponse {
        logo_url,
        message: "Logo uploaded (stub -- file storage not yet implemented)".into(),
    }))
}

/// Reset whitelabel settings to defaults.
///
/// POST /api/v1/whitelabel/reset
#[instrument(skip_all)]
pub async fn reset_whitelabel(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    auth.require_admin()?;

    let mut store = WHITELABEL_STORE.write().await;
    *store = WhitelabelSettings::default();

    Ok(Json(store.clone()))
}

/// Get public whitelabel settings (no auth required).
///
/// GET /api/v1/whitelabel/public
///
/// Returns only the fields safe for public display: app name, primary color.
#[instrument(skip_all)]
pub async fn get_public_whitelabel(
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let store = WHITELABEL_STORE.read().await;
    Ok(Json(serde_json::json!({
        "app_name": store.app_name,
        "primary_color": store.primary_color,
        "secondary_color": store.secondary_color,
        "accent_color": store.accent_color,
    })))
}
