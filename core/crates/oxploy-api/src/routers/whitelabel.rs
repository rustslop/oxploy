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
#[serde(deny_unknown_fields)]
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

// ---------------------------------------------------------------------------
// In-memory settings state (not persisted across restarts)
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
/// Intended contract: accept a multipart form with a `logo` field containing
/// an image file (PNG, SVG, or ICO), store the file in the data directory
/// and return its public URL. File storage is not built yet, so answering
/// with a URL that was never stored would be a fake success — this says
/// `501` instead.
#[instrument(skip_all)]
pub async fn upload_logo(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    Err(ApiError::NotImplemented(
        "Whitelabel logo upload is not implemented: no file storage behind it yet".into(),
    ))
}
