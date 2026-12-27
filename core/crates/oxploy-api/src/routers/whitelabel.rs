//! Whitelabeling settings endpoints (IAM-028, P14.S09).
//!
//! Lets administrators customize the panel appearance: application name,
//! colors, logo and favicon. Ships in every build — the cloud gate is gone
//! (IAM-025 / P14.S02).
//!
//! Storage (the in-memory store this module used to carry is gone — it lost
//! every setting on restart):
//! - the scalar settings live as JSON in the `web_server_settings.
//!   whitelabeling_config` column of the singleton `default` row;
//! - the uploaded logo/favicon bytes live as files under
//!   `{data_dir}/whitelabel/`, referenced from that JSON by generated name.
//!
//! The login page reads branding without a session: `GET /whitelabel/public`
//! returns the settings, `GET /whitelabel/logo` and `GET /whitelabel/favicon`
//! serve the stored bytes. Uploads are validated by magic bytes (never by
//! filename or client content-type) and size, and an SVG carrying active
//! content (script elements, event handlers, `javascript:`/`data:` URIs,
//! `foreignObject`, entity declarations) is rejected.
//!
//! Maps to: dokploy enterprise whitelabel — clean-room build from public
//! behaviour only (decision D-12).

#![allow(missing_docs)]

use axum::Json;
use axum::extract::{Multipart, State};
use axum::http::{StatusCode, header};
use axum::response::Response;
use garde::Validate;
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_infra::db::entities::web_server_settings;

/// Directory under the data dir where branding files are stored.
const BRANDING_DIR: &str = "whitelabel";

/// Upper bound for an uploaded logo (2 MiB).
const MAX_LOGO_BYTES: usize = 2 * 1024 * 1024;

/// Upper bound for an uploaded favicon (512 KiB).
const MAX_FAVICON_BYTES: usize = 512 * 1024;

/// Public URL of the logo endpoint (the login page fetches it directly).
pub const LOGO_URL_PATH: &str = "/api/v1/whitelabel/logo";

/// Public URL of the favicon endpoint.
pub const FAVICON_URL_PATH: &str = "/api/v1/whitelabel/favicon";

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// Current whitelabel settings — the public shape served to both the admin
/// UI and (without a session) the login page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, utoipa::ToSchema)]
pub struct WhitelabelSettings {
    /// Custom application name shown in the UI.
    pub app_name: String,
    /// Primary brand color (hex, e.g. "#6366f1").
    pub primary_color: String,
    /// Secondary brand color (hex).
    pub secondary_color: String,
    /// Accent color (hex).
    pub accent_color: String,
    /// URL of the custom logo, or `None` for the default.
    pub logo_url: Option<String>,
    /// URL of the custom favicon, or `None` for the default.
    pub favicon_url: Option<String>,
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
            configured: false,
        }
    }
}

/// A stored branding image: generated file name under `{data_dir}/whitelabel`
/// plus the MIME type detected at upload time.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredImage {
    file: String,
    mime: String,
}

/// The persisted settings (serialized into `whitelabeling_config`).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredWhitelabel {
    app_name: String,
    primary_color: String,
    secondary_color: String,
    accent_color: String,
    logo: Option<StoredImage>,
    favicon: Option<StoredImage>,
    configured: bool,
}

impl Default for StoredWhitelabel {
    fn default() -> Self {
        let d = WhitelabelSettings::default();
        Self {
            app_name: d.app_name,
            primary_color: d.primary_color,
            secondary_color: d.secondary_color,
            accent_color: d.accent_color,
            logo: None,
            favicon: None,
            configured: false,
        }
    }
}

impl From<StoredWhitelabel> for WhitelabelSettings {
    fn from(s: StoredWhitelabel) -> Self {
        Self {
            app_name: s.app_name,
            primary_color: s.primary_color,
            secondary_color: s.secondary_color,
            accent_color: s.accent_color,
            logo_url: s.logo.map(|_| LOGO_URL_PATH.to_owned()),
            favicon_url: s.favicon.map(|_| FAVICON_URL_PATH.to_owned()),
            configured: s.configured,
        }
    }
}

/// Request body for updating whitelabel settings.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateWhitelabelRequest {
    #[garde(length(min = 1, max = 64))]
    pub app_name: Option<String>,
    /// Hex color string (e.g. "#6366f1"); checked as `#` + 6 hex digits.
    #[garde(skip)]
    pub primary_color: Option<String>,
    #[garde(skip)]
    pub secondary_color: Option<String>,
    #[garde(skip)]
    pub accent_color: Option<String>,
}

// ---------------------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------------------

/// Load the persisted settings, or the defaults when nothing was stored yet.
///
/// A `whitelabeling_config` value that fails to deserialize falls back to the
/// defaults (with a warning) instead of breaking the login page's branding
/// read.
async fn load_stored(db: &DatabaseConnection) -> Result<StoredWhitelabel, ApiError> {
    let row = oxploy_infra::db::services::core::find_web_server_settings(db, "default")
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load whitelabel settings: {e}")))?;
    let Some(config) = row.and_then(|r| r.whitelabeling_config) else {
        return Ok(StoredWhitelabel::default());
    };
    match serde_json::from_value(config) {
        Ok(stored) => Ok(stored),
        Err(e) => {
            tracing::warn!(error = %e, "corrupt whitelabeling_config, using defaults");
            Ok(StoredWhitelabel::default())
        }
    }
}

/// Persist the settings to the singleton `default` row, creating it when it
/// does not exist yet (same create-on-write convention as the other settings
/// handlers).
async fn save_stored(db: &DatabaseConnection, stored: &StoredWhitelabel) -> Result<(), ApiError> {
    let value = serde_json::to_value(stored)
        .map_err(|e| ApiError::Internal(format!("failed to serialize whitelabel settings: {e}")))?;
    let now = chrono::Utc::now().naive_utc();

    let existing = oxploy_infra::db::services::core::find_web_server_settings(db, "default")
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load whitelabel settings: {e}")))?;

    if let Some(row) = existing {
        let mut active: web_server_settings::ActiveModel = row.into();
        active.whitelabeling_config = Set(Some(value));
        active.updated_at = Set(now);
        active.update(db).await.map_err(|e| {
            ApiError::Internal(format!("failed to persist whitelabel settings: {e}"))
        })?;
    } else {
        let active = web_server_settings::ActiveModel {
            id: Set("default".to_owned()),
            certificate_type: Set(oxploy_infra::db::entities::enums::CertificateType::None),
            https: Set(false),
            enable_docker_cleanup: Set(false),
            whitelabeling_config: Set(Some(value)),
            updated_at: Set(now),
            ..Default::default()
        };
        active.insert(db).await.map_err(|e| {
            ApiError::Internal(format!("failed to persist whitelabel settings: {e}"))
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Upload validation
// ---------------------------------------------------------------------------

/// Image kinds accepted for branding uploads.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ImageKind {
    Png,
    Svg,
    Ico,
}

impl ImageKind {
    fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Ico => "ico",
        }
    }

    fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Svg => "image/svg+xml",
            Self::Ico => "image/x-icon",
        }
    }
}

/// `true` when `s` is `#` followed by exactly six hex digits.
fn is_hex_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

/// Detect the image kind from magic bytes alone — filenames and client
/// content-types are never trusted.
fn detect_image_type(bytes: &[u8]) -> Option<ImageKind> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(ImageKind::Png);
    }
    // ICONDIR: reserved must be 0, type must be 1 (icon).
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some(ImageKind::Ico);
    }
    if std::str::from_utf8(bytes).is_ok_and(|text| text.to_ascii_lowercase().contains("<svg")) {
        return Some(ImageKind::Svg);
    }
    None
}

/// If the (already lowercase) SVG text carries active content, return why.
///
/// Rejection — not sanitization — is the policy: without an XML parser,
/// stripping elements by string surgery is exactly how sanitizers miss
/// encodings. Everything on this list is either a script vector or a way to
/// smuggle one:
/// - `<script` — inline scripts;
/// - event handler attributes (`onload=`, `onerror=` …) — an attribute must
///   be preceded by whitespace, which is what the scanner keys on;
/// - `javascript:` and `data:` URIs — `data:` can embed a whole second SVG
///   with its own script, base64-hidden;
/// - `<foreignobject` — arbitrary HTML (and its script) inside the SVG;
/// - `<!entity` — XXE/billion-laughs style payloads;
/// - `<handler` — SVG Tiny's script element.
///
/// The scan runs over three views of the text, not just the raw bytes: the
/// browser's XML parser decodes numeric character references (`&#106;`,
/// `&#x6a;`) in attribute values before a URI is ever resolved, so a
/// `javascript:` spelled `&#106;avascript:` must be caught in decoded form.
/// The third view also drops the control characters URL parsers strip
/// (`java&#9;script:` decodes to `java\tscript:`, which resolves as
/// `javascript:`).
fn svg_active_content_reason(lower: &str) -> Option<&'static str> {
    let decoded = decode_xml_char_refs(lower);
    let stripped = strip_url_controls(&decoded);
    for view in [lower, decoded.as_str(), stripped.as_str()] {
        if let Some(reason) = scan_svg_active_content(view) {
            return Some(reason);
        }
    }
    None
}

fn scan_svg_active_content(view: &str) -> Option<&'static str> {
    if view.contains("<script") {
        return Some("script element");
    }
    if view.contains("<foreignobject") {
        return Some("foreignObject element");
    }
    if view.contains("<handler") {
        return Some("handler element");
    }
    if view.contains("<!entity") {
        return Some("entity declaration");
    }
    if view.contains("javascript:") {
        return Some("javascript: URI");
    }
    if view.contains("data:") {
        return Some("data: URI");
    }
    if contains_event_handler(view) {
        return Some("event handler attribute");
    }
    None
}

/// Longest `&#...;` span the decoder will examine: a character needs at
/// most 11 significant digits, the rest of the budget tolerates zero
/// padding, and the cap keeps the decode linear on crafted input.
const MAX_CHAR_REF_BYTES: usize = 64;

/// Decode XML numeric character references (`&#106;`, `&#x6a;`/`&#x6A;`)
/// to the characters a browser's XML parser produces. Anything that is not
/// a well-formed reference (no `;`, bad digits, overflow, a code point that
/// is not a character) is copied through verbatim, and text without any
/// reference is returned as-is.
fn decode_xml_char_refs(text: &str) -> String {
    if !text.contains("&#") {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    // Byte index just past the last decoded reference; characters inside
    // that span are skipped because the reference already emitted them.
    let mut consumed = 0;
    for (idx, ch) in text.char_indices() {
        if idx < consumed {
            continue;
        }
        if let Some((c, next)) = parse_char_ref(&bytes[idx..]) {
            out.push(c);
            consumed = idx + next;
        } else {
            out.push(ch);
        }
    }
    out
}

/// Parse one `&#nnn;` / `&#xhh;` reference at the start of `bytes` into its
/// character and the byte length of the reference. Overflow (a value too
/// large for `u32`, so never a character) fails the parse. The scan is
/// capped at [`MAX_CHAR_REF_BYTES`] so a crafted digit run costs O(1) per
/// `&`, not a walk to the next `;`.
fn parse_char_ref(bytes: &[u8]) -> Option<(char, usize)> {
    if bytes.len() < 3 || bytes[0] != b'&' || bytes[1] != b'#' {
        return None;
    }
    let (radix, mut j) = match bytes[2] {
        b'x' | b'X' => (16u32, 3),
        _ => (10u32, 2),
    };
    let end = bytes.len().min(MAX_CHAR_REF_BYTES);
    let mut value: u32 = 0;
    let mut seen = 0;
    while j < end {
        match (bytes[j] as char).to_digit(radix) {
            Some(d) => value = value.checked_mul(radix)?.checked_add(d)?,
            None => break,
        }
        j += 1;
        seen += 1;
    }
    if seen == 0 || bytes.get(j) != Some(&b';') {
        return None;
    }
    char::from_u32(value).map(|c| (c, j + 1))
}

/// Drop the C0 controls and DEL: URL parsing removes these (tabs and
/// newlines anywhere, the rest as leading/trailing noise), so a decoded
/// `java\tscript:` is a live scheme in the browser even though the decoded
/// text never literally contains it.
fn strip_url_controls(decoded: &str) -> String {
    decoded.chars().filter(|c| !matches!(c, '\0'..='\u{1f}' | '\u{7f}')).collect()
}

/// Scan for `on…=` attributes: the token `on` preceded by a delimiter an
/// attribute must follow (whitespace, quote, tag open or slash), then ASCII
/// letters, then optional spaces and `=`.
fn contains_event_handler(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    for i in 0..bytes.len().saturating_sub(3) {
        if bytes[i] != b'o' || bytes[i + 1] != b'n' {
            continue;
        }
        let preceded = i == 0
            || bytes[i - 1].is_ascii_whitespace()
            || matches!(bytes[i - 1], b'"' | b'\'' | b'<' | b'/');
        if !preceded {
            continue;
        }
        let mut j = i + 2;
        while j < bytes.len() && bytes[j].is_ascii_lowercase() {
            j += 1;
        }
        // At least one letter between "on" and "=" (`on=` alone is not a
        // handler; `onx=` needs a letter anyway).
        if j == i + 2 {
            continue;
        }
        let mut k = j;
        while k < bytes.len() && bytes[k].is_ascii_whitespace() {
            k += 1;
        }
        if k < bytes.len() && bytes[k] == b'=' {
            return true;
        }
    }
    false
}

/// Which branding slot an upload targets.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot {
    Logo,
    Favicon,
}

impl Slot {
    fn max_bytes(self) -> usize {
        match self {
            Self::Logo => MAX_LOGO_BYTES,
            Self::Favicon => MAX_FAVICON_BYTES,
        }
    }

    fn field_name(self) -> &'static str {
        match self {
            Self::Logo => "logo",
            Self::Favicon => "favicon",
        }
    }
}

/// Validate uploaded branding bytes by size and magic-byte type, returning
/// the kind on success.
fn validate_upload(slot: Slot, bytes: &[u8]) -> Result<ImageKind, ApiError> {
    if bytes.len() > slot.max_bytes() {
        return Err(ApiError::BadRequest(format!(
            "{} is {} bytes, larger than the {}-byte limit",
            slot.field_name(),
            bytes.len(),
            slot.max_bytes()
        )));
    }
    let kind = detect_image_type(bytes).ok_or_else(|| {
        ApiError::BadRequest(format!(
            "unsupported {} type: must be a PNG, SVG or ICO image (detected from content)",
            slot.field_name()
        ))
    })?;
    if kind == ImageKind::Svg {
        let lower = String::from_utf8_lossy(bytes).to_ascii_lowercase();
        if let Some(reason) = svg_active_content_reason(&lower) {
            return Err(ApiError::BadRequest(format!(
                "SVG rejected: active content ({reason}); remove it and retry"
            )));
        }
    }
    Ok(kind)
}

/// Read the first file part of a multipart form, refusing bodies larger than
/// the slot's limit while streaming (the router's 10 MiB body limit still
/// applies above this).
async fn read_upload_field(multipart: &mut Multipart, slot: Slot) -> Result<Vec<u8>, ApiError> {
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::BadRequest(format!("invalid multipart body: {e}")))?
    {
        if field.file_name().is_none() {
            continue; // skip plain form fields
        }
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| ApiError::BadRequest(format!("invalid multipart body: {e}")))?
        {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > slot.max_bytes() {
                return Err(ApiError::BadRequest(format!(
                    "{} is larger than the {}-byte limit",
                    slot.field_name(),
                    slot.max_bytes()
                )));
            }
        }
        return Ok(bytes);
    }
    Err(ApiError::BadRequest(format!(
        "no file part in the multipart body (expected a {} file field)",
        slot.field_name()
    )))
}

/// Directory that holds the branding files, created on demand.
fn branding_dir(state: &AppState) -> std::path::PathBuf {
    std::path::Path::new(&state.config.data_dir).join(BRANDING_DIR)
}

/// Store validated branding bytes on disk and point the stored settings at
/// them, replacing (and removing) any previous file for the slot.
async fn store_image(
    state: &AppState,
    slot: Slot,
    kind: ImageKind,
    bytes: &[u8],
) -> Result<(), ApiError> {
    let dir = branding_dir(state);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to create branding dir: {e}")))?;

    let file_name = format!("{}.{}", ulid::Ulid::new(), kind.extension());
    let path = dir.join(&file_name);
    // Defense in depth for the stored-name → path hop: the name is generated
    // here, but the JSON column it is read back from is writable only by
    // admins; still refuse anything that would escape the branding dir.
    if !path.starts_with(&dir) {
        return Err(ApiError::Internal("branding path escapes the branding dir".into()));
    }
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to write branding file: {e}")))?;

    // Everything below the write can fail. Until the settings row is saved,
    // nothing references the just-written file, so any error from here on
    // must remove it again before propagating — otherwise repeated failed
    // saves accumulate unreferenced files with no cleanup path.
    let persisted = async {
        let mut stored = load_stored(&state.db).await?;
        let stored_image = StoredImage { file: file_name.clone(), mime: kind.mime().to_owned() };
        let previous = match slot {
            Slot::Logo => stored.logo.replace(stored_image),
            Slot::Favicon => stored.favicon.replace(stored_image),
        };
        stored.configured = true;
        save_stored(&state.db, &stored).await?;
        Ok::<_, ApiError>(previous)
    }
    .await;

    let previous = match persisted {
        Ok(previous) => previous,
        Err(err) => {
            if let Err(e) = tokio::fs::remove_file(&path).await {
                tracing::warn!(
                    error = %e,
                    file = %file_name,
                    "unreferenced branding file could not be removed"
                );
            }
            return Err(err);
        }
    };

    if let Some(previous) = previous
        && previous.file != file_name
    {
        let old = dir.join(&previous.file);
        if old.starts_with(&dir)
            && let Err(e) = tokio::fs::remove_file(&old).await
        {
            tracing::warn!(error = %e, file = %previous.file, "old branding file left behind");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Handlers (admin)
// ---------------------------------------------------------------------------

/// Get current whitelabel settings.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/whitelabel",
    operation_id = "whitelabel_get_whitelabel",
    tag = "whitelabel",
    responses((status = OK, body = WhitelabelSettings)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_whitelabel(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let stored = load_stored(&state.db).await?;
    Ok(Json(stored.into()))
}

/// Update whitelabel settings.
///
/// Only the fields present in the request body are updated; omitted fields
/// retain their current values.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/whitelabel",
    operation_id = "whitelabel_update_whitelabel",
    tag = "whitelabel",
    request_body = UpdateWhitelabelRequest,
    responses((status = OK, body = WhitelabelSettings)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_whitelabel(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateWhitelabelRequest>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;

    body.validate()?;
    for (field, value) in [
        ("primary_color", &body.primary_color),
        ("secondary_color", &body.secondary_color),
        ("accent_color", &body.accent_color),
    ] {
        if let Some(color) = value
            && !is_hex_color(color)
        {
            return Err(ApiError::Validation {
                fields: [(
                    field.to_owned(),
                    vec![format!("'{color}' is not a hex color: expected '#rrggbb'")],
                )]
                .into(),
            });
        }
    }

    let mut stored = load_stored(&state.db).await?;
    if let Some(app_name) = body.app_name {
        stored.app_name = app_name;
    }
    if let Some(color) = body.primary_color {
        stored.primary_color = color;
    }
    if let Some(color) = body.secondary_color {
        stored.secondary_color = color;
    }
    if let Some(color) = body.accent_color {
        stored.accent_color = color;
    }
    stored.configured = true;
    save_stored(&state.db, &stored).await?;

    Ok(Json(stored.into()))
}

/// Upload a custom logo (multipart, one file part; PNG, SVG or ICO).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/whitelabel/logo",
    operation_id = "whitelabel_upload_logo",
    tag = "whitelabel",
    request_body(content_type = "multipart/form-data"),
    responses((status = OK, body = WhitelabelSettings)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn upload_logo(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let bytes = read_upload_field(&mut multipart, Slot::Logo).await?;
    let kind = validate_upload(Slot::Logo, &bytes)?;
    store_image(&state, Slot::Logo, kind, &bytes).await?;
    let stored = load_stored(&state.db).await?;
    Ok(Json(stored.into()))
}

/// Upload a custom favicon (multipart, one file part; PNG, SVG or ICO).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/whitelabel/favicon",
    operation_id = "whitelabel_upload_favicon",
    tag = "whitelabel",
    request_body(content_type = "multipart/form-data"),
    responses((status = OK, body = WhitelabelSettings)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn upload_favicon(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let bytes = read_upload_field(&mut multipart, Slot::Favicon).await?;
    let kind = validate_upload(Slot::Favicon, &bytes)?;
    store_image(&state, Slot::Favicon, kind, &bytes).await?;
    let stored = load_stored(&state.db).await?;
    Ok(Json(stored.into()))
}

/// Remove the stored file of one slot, when it is inside the branding dir.
async fn remove_stored_file(state: &AppState, image: &StoredImage) {
    let dir = branding_dir(state);
    let path = dir.join(&image.file);
    if !path.starts_with(&dir) {
        return;
    }
    if let Err(e) = tokio::fs::remove_file(&path).await
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, file = %image.file, "branding file could not be removed");
    }
}

/// Remove the custom logo (P17.S26): the file goes, and the reference to it.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/whitelabel/logo",
    operation_id = "whitelabel_delete_logo",
    tag = "whitelabel",
    responses((status = OK, body = WhitelabelSettings)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_logo(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let mut stored = load_stored(&state.db).await?;
    let removed = stored.logo.take();
    save_stored(&state.db, &stored).await?;
    if let Some(image) = removed {
        remove_stored_file(&state, &image).await;
    }
    Ok(Json(stored.into()))
}

/// Remove the custom favicon (P17.S26).
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/whitelabel/favicon",
    operation_id = "whitelabel_delete_favicon",
    tag = "whitelabel",
    responses((status = OK, body = WhitelabelSettings)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_favicon(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let mut stored = load_stored(&state.db).await?;
    let removed = stored.favicon.take();
    save_stored(&state.db, &stored).await?;
    if let Some(image) = removed {
        remove_stored_file(&state, &image).await;
    }
    Ok(Json(stored.into()))
}

/// Reset the branding to the panel's own look (P17.S26): the defaults, with
/// `configured` false, and both stored images removed.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/whitelabel",
    operation_id = "whitelabel_reset_whitelabel",
    tag = "whitelabel",
    responses((status = OK, body = WhitelabelSettings)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn reset_whitelabel(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let previous = load_stored(&state.db).await?;
    let stored = StoredWhitelabel::default();
    save_stored(&state.db, &stored).await?;
    if let Some(image) = &previous.logo {
        remove_stored_file(&state, image).await;
    }
    if let Some(image) = &previous.favicon {
        remove_stored_file(&state, image).await;
    }
    Ok(Json(stored.into()))
}

// ---------------------------------------------------------------------------
// Handlers (public — the login page)
// ---------------------------------------------------------------------------

/// Public branding read for the login page: no session required, same shape
/// as the admin read.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/whitelabel/public",
    operation_id = "whitelabel_public_whitelabel",
    tag = "whitelabel",
    responses((status = OK, body = WhitelabelSettings)),
)]
pub async fn public_whitelabel(
    State(state): State<AppState>,
) -> Result<Json<WhitelabelSettings>, ApiError> {
    let stored = load_stored(&state.db).await?;
    Ok(Json(stored.into()))
}

/// Serve the stored logo bytes (public: the login page loads it by URL).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/whitelabel/logo",
    operation_id = "whitelabel_serve_logo",
    tag = "whitelabel",
    responses((status = OK)),
)]
pub async fn serve_logo(State(state): State<AppState>) -> Result<Response, ApiError> {
    serve_image(&state, Slot::Logo).await
}

/// Serve the stored favicon bytes (public).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/whitelabel/favicon",
    operation_id = "whitelabel_serve_favicon",
    tag = "whitelabel",
    responses((status = OK)),
)]
pub async fn serve_favicon(State(state): State<AppState>) -> Result<Response, ApiError> {
    serve_image(&state, Slot::Favicon).await
}

/// Serve the stored image for a slot, or `404` when none is stored / the
/// file is missing on disk.
async fn serve_image(state: &AppState, slot: Slot) -> Result<Response, ApiError> {
    let stored = load_stored(&state.db).await?;
    let image = match slot {
        Slot::Logo => stored.logo,
        Slot::Favicon => stored.favicon,
    };
    let Some(image) = image else {
        return Err(ApiError::NotFound(format!("no {} uploaded", slot.field_name())));
    };

    let dir = branding_dir(state);
    let path = dir.join(&image.file);
    if !path.starts_with(&dir) {
        return Err(ApiError::NotFound(format!("no {} uploaded", slot.field_name())));
    }
    let bytes = tokio::fs::read(&path).await.map_err(|e| {
        tracing::warn!(error = %e, file = %image.file, "branding file unreadable");
        ApiError::NotFound(format!("no {} available", slot.field_name()))
    })?;

    let response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, image.mime)
        .header(header::CACHE_CONTROL, "max-age=60")
        // Defense in depth alongside the upload validation: browsers must
        // not reinterpret the stored bytes as another content type.
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(axum::body::Body::from(bytes))
        .map_err(|e| ApiError::Internal(format!("failed to build response: {e}")))?;
    Ok(response)
}

// ---------------------------------------------------------------------------
// Tests (pure validation helpers — run with the `cloud` feature)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelabel_hex_color_validator() {
        assert!(is_hex_color("#6366f1"));
        assert!(is_hex_color("#ABCDEF"));
        assert!(!is_hex_color("6366f1"), "missing #");
        assert!(!is_hex_color("#6366f"), "5 digits");
        assert!(!is_hex_color("#6366f11"), "7 digits");
        assert!(!is_hex_color("#zzzzzz"), "not hex");
        assert!(!is_hex_color("orange"));
    }

    #[test]
    fn whitelabel_detects_image_types_by_magic() {
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0];
        assert_eq!(detect_image_type(&png), Some(ImageKind::Png));
        let ico = [0x00, 0x00, 0x01, 0x00, 0x01, 0x00];
        assert_eq!(detect_image_type(&ico), Some(ImageKind::Ico));
        let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
        assert_eq!(detect_image_type(svg), Some(ImageKind::Svg));
        assert_eq!(detect_image_type(b"not an image at all"), None);
        // A text file named .png is still refused: the name is not read.
        assert_eq!(detect_image_type(b"definitely not a png"), None);
    }

    #[test]
    fn whitelabel_rejects_svg_active_content() {
        let clean = r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="1" height="1"/></svg>"#;
        assert!(svg_active_content_reason(&clean.to_lowercase()).is_none());

        let cases = [
            (r#"<svg><SCRIPT>alert(1)</SCRIPT></svg>"#, "script element"),
            (r#"<svg onload="alert(1)"></svg>"#, "event handler"),
            (r#"<svg><a xlink:href="javascript:alert(1)">x</a></svg>"#, "javascript:"),
            (
                r#"<svg><use xlink:href="data:image/svg+xml;base64,PHN2Zz48L3N2Zz4="/></svg>"#,
                "data:",
            ),
            (r#"<svg><foreignObject width="1" height="1"/></svg>"#, "foreignObject"),
            (r#"<!DOCTYPE svg [<!ENTITY xxe "x">]><svg/>"#, "entity"),
            (r#"<svg><handler xmlns="u">x</handler></svg>"#, "handler"),
        ];
        for (svg, why) in cases {
            let lower = svg.to_lowercase();
            assert!(svg_active_content_reason(&lower).is_some(), "{why}: must be rejected");
        }

        // Character-reference spellings: the browser decodes them in the
        // attribute value, so the scanner must see the decoded text.
        let encoded = [
            r#"<svg><a xlink:href="&#106;avascript:alert(1)">x</a></svg>"#,
            r#"<svg><a xlink:href="&#x6A;avascript:alert(1)">x</a></svg>"#,
            r#"<svg><use xlink:href="&#100;ata:image/svg+xml;base64,PHN2Zz4="/></svg>"#,
            r#"<svg><a xlink:href="java&#9;script:alert(1)">x</a></svg>"#,
            r#"<svg><a xlink:href="&#0000000106;avascript:alert(1)">x</a></svg>"#,
        ];
        for svg in encoded {
            let lower = svg.to_lowercase();
            assert!(svg_active_content_reason(&lower).is_some(), "encoded: must be rejected");
        }
    }

    #[test]
    fn whitelabel_decodes_xml_char_refs() {
        assert_eq!(decode_xml_char_refs("&#106;avascript:"), "javascript:");
        assert_eq!(decode_xml_char_refs("&#x6a;"), "j");
        assert_eq!(decode_xml_char_refs("&#X6A;"), "j");
        // Zero padding and a reference at the very end still decode.
        assert_eq!(decode_xml_char_refs("&#0000000106;"), "j");
        assert_eq!(decode_xml_char_refs("x&#106;"), "xj");
        // Mixed content keeps everything else verbatim, UTF-8 included.
        assert_eq!(decode_xml_char_refs("w=&#233;->é"), "w=é->é");
        // Malformed references are copied through, not decoded.
        assert_eq!(
            decode_xml_char_refs("&#; &#x; &#zz; &#106 &#99999999999;"),
            "&#; &#x; &#zz; &#106 &#99999999999;"
        );
        // Text with no references comes back unchanged.
        assert_eq!(decode_xml_char_refs("<svg/>"), "<svg/>");
    }

    #[test]
    fn whitelabel_event_handler_scan_edge_cases() {
        // Uppercase and spaced attribute forms are caught after lowercasing.
        assert!(contains_event_handler(r#"<svg onerror ="x">"#));
        assert!(contains_event_handler(r#"<rect ONMOUSEOVER="x">"#.to_lowercase().as_str()));
        // Words that merely contain "on" are fine.
        assert!(!contains_event_handler(r#"<rect data-icon="one">"#));
        assert!(!contains_event_handler("<one two=\"three\">"));
        assert!(!contains_event_handler(r#"<rect conX="1">"#));
    }
}
