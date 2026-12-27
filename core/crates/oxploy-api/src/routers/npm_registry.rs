//! The private npm registry (P22.S03, DEV-005 and DEV-006).
//!
//! An npm-compatible registry served by the panel binary under the path
//! /npm, written from the public npm registry API: publish a package with
//! its tarball attachment, install it back, dist-tags, deprecate, unpublish,
//! scoped names, login and whoami. Real clients (npm, pnpm, yarn, bun)
//! speak exactly this shape. Access uses registry tokens the panel issues
//! under /api/v1/npm/tokens (hashed at rest, shown once), or a panel
//! session for the browser; a token without access to a package is a 401.
//!
//! Behind the registry sits an upstream proxy: packuments are revalidated
//! with If-None-Match, tarballs are fetched lazily and cached on disk under
//! the data directory, a cached package keeps installing while the
//! upstream is down, pinned name@version entries are never cleaned up, and
//! cleanup evicts the oldest cache entries past the configured size bound.
//! Written from the npm registry API docs: the Pier original is AGPL and
//! none of its code is here (see the plan licensing note).

#![allow(missing_docs)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use sha1::Digest as _;

use crate::extractors::{AuthUser, MaybeAuthUser};
use crate::state::AppState;
use crate::tenancy;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, Method, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::NaiveDateTime;
use oxploy_domain::devtools::{tarball_file_name, validate_dist_tag, validate_package_name};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    npm_package, npm_package_version, npm_token, npm_upstream_cache, npm_upstream_config, user,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;

/// The most a publish attachment may hold.
const MAX_TARBALL_BYTES: usize = 100 * 1024 * 1024;
/// The default upstream, proxied when enabled in the registry settings.
const DEFAULT_UPSTREAM: &str = "https://registry.npmjs.org";
/// The singleton row id of the upstream configuration.
const CONFIG_ID: &str = "default";

fn now() -> NaiveDateTime {
    chrono::Utc::now().naive_utc()
}

fn iso(time: NaiveDateTime) -> String {
    time.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// An npm-style error body: clients read the error field, so a registry
/// answer is never a problem document.
fn npm_error(status: axum::http::StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

fn npm_ok(body: serde_json::Value) -> Response {
    Json(body).into_response()
}

fn percent_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The public base of this registry, from the request host, for the
/// tarball URLs a packument carries.
fn registry_base(headers: &HeaderMap) -> String {
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("localhost:3000");
    let scheme =
        headers.get("x-forwarded-proto").and_then(|value| value.to_str().ok()).unwrap_or("http");
    format!("{scheme}://{host}/npm")
}

fn sha256_hex(text: &str) -> String {
    let digest = sha2::Sha256::digest(text.as_bytes());
    hex::encode(digest)
}

fn make_token_secret() -> String {
    let mut bytes = [0u8; 32];
    use rand::RngCore;
    rand::rng().fill_bytes(&mut bytes);
    format!("oxnpm-{}", hex::encode(bytes))
}

fn integrity_of(bytes: &[u8]) -> String {
    let digest = sha2::Sha512::digest(bytes);
    format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(digest))
}

fn shasum_of(bytes: &[u8]) -> String {
    let digest = sha1::Sha1::digest(bytes);
    hex::encode(digest)
}

/// Whether a token pattern covers one package: no pattern covers all, a
/// trailing slash covers a scope prefix, anything else is an exact name.
fn pattern_matches(pattern: Option<&str>, package: &str) -> bool {
    match pattern {
        None | Some("*") => true,
        Some(exact) if exact.ends_with('/') => package.starts_with(exact),
        Some(exact) => exact == package,
    }
}

/// Who a registry request acts as: a registry token, or a panel session.
#[derive(Debug, Clone)]
struct Caller {
    user_id: String,
    access: String,
}

impl Caller {
    fn may_write(&self, package: &str, pattern: Option<&str>) -> bool {
        self.access == "write" && pattern_matches(pattern, package)
    }
}

async fn caller_token(state: &AppState, headers: &HeaderMap) -> Option<(npm_token::Model, String)> {
    let header = headers.get(axum::http::header::AUTHORIZATION)?;
    let raw = header.to_str().ok()?.strip_prefix("Bearer ")?.trim();
    if raw.is_empty() {
        return None;
    }
    let hash = sha256_hex(raw);
    let row = npm_token::Entity::find()
        .filter(npm_token::Column::TokenHash.eq(hash))
        .one(&state.db)
        .await
        .ok()??;
    if row.revoked_at.is_some() {
        return None;
    }
    if let Some(expires) = row.expires_at
        && expires <= now()
    {
        return None;
    }
    let mut active = row.clone().into_active_model();
    active.last_used_at = Set(Some(now()));
    let _ = active.update(&state.db).await;
    let access = row.access.clone();
    Some((row, access))
}

async fn resolve_caller(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
) -> Option<Caller> {
    if let Some((row, access)) = caller_token(state, headers).await {
        return Some(Caller { user_id: row.user_id, access });
    }
    session.as_ref().map(|auth| Caller { user_id: auth.user_id(), access: "write".to_owned() })
}

async fn username_of(state: &AppState, user_id: &str) -> String {
    match user::Entity::find_by_id(user_id.to_owned()).one(&state.db).await {
        Ok(Some(row)) => {
            if row.email.contains('@') {
                row.email.split('@').next().unwrap_or(&row.email).to_owned()
            } else {
                row.email
            }
        }
        _ => user_id.to_owned(),
    }
}

fn npm_root(state: &AppState) -> PathBuf {
    Path::new(&state.config.data_dir).join("npm")
}

fn relative_tarball_path(kind: &str, package: &str, version: &str) -> String {
    let file = tarball_file_name(package, version);
    format!("{kind}/{package}/{file}")
}

fn absolute_tarball_path(state: &AppState, relative: &str) -> PathBuf {
    npm_root(state).join(relative)
}

async fn write_tarball(state: &AppState, relative: &str, bytes: &[u8]) -> Result<(), String> {
    let path = absolute_tarball_path(state, relative);
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| format!("the registry directory could not be made: {error}"))?;
    }
    tokio::fs::write(&path, bytes)
        .await
        .map_err(|error| format!("the tarball could not be stored: {error}"))
}

struct LocalVersion {
    version: String,
    manifest: serde_json::Value,
    shasum: String,
    integrity: String,
    deprecated: Option<String>,
    created_at: NaiveDateTime,
}

async fn load_local_versions(state: &AppState, package: &str) -> Result<Vec<LocalVersion>, String> {
    let rows = npm_package_version::Entity::find()
        .filter(npm_package_version::Column::PackageName.eq(package.to_owned()))
        .order_by_asc(npm_package_version::Column::Version)
        .all(&state.db)
        .await
        .map_err(|error| format!("the package could not be read: {error}"))?;
    let mut versions = Vec::new();
    for row in rows {
        let manifest: serde_json::Value = serde_json::from_str(&row.manifest)
            .unwrap_or_else(|_| serde_json::Value::Object(serde_json::Map::default()));
        versions.push(LocalVersion {
            version: row.version,
            manifest,
            shasum: row.shasum,
            integrity: row.integrity,
            deprecated: row.deprecated,
            created_at: row.created_at,
        });
    }
    Ok(versions)
}

async fn load_package(
    state: &AppState,
    package: &str,
) -> Result<Option<npm_package::Model>, String> {
    npm_package::Entity::find()
        .filter(npm_package::Column::Name.eq(package.to_owned()))
        .one(&state.db)
        .await
        .map_err(|error| format!("the package could not be read: {error}"))
}

fn manifest_with_dist(version: &LocalVersion, package: &str, base: &str) -> serde_json::Value {
    let mut manifest = version.manifest.clone();
    if let Some(object) = manifest.as_object_mut() {
        object.insert(
            "dist".to_owned(),
            serde_json::json!({
                "tarball": format!("{base}/{package}/-/{}", tarball_file_name(package, &version.version)),
                "shasum": version.shasum,
                "integrity": version.integrity,
            }),
        );
        if let Some(deprecated) = &version.deprecated {
            object.insert("deprecated".to_owned(), serde_json::Value::String(deprecated.clone()));
        }
    }
    manifest
}

fn build_packument(
    package: &str,
    versions: &[LocalVersion],
    dist_tags: &serde_json::Value,
    base: &str,
) -> serde_json::Value {
    let mut version_map = serde_json::Map::new();
    let mut time_map = serde_json::Map::new();
    let mut created: Option<NaiveDateTime> = None;
    let mut modified: Option<NaiveDateTime> = None;
    for version in versions {
        version_map.insert(version.version.clone(), manifest_with_dist(version, package, base));
        time_map
            .insert(version.version.clone(), serde_json::Value::String(iso(version.created_at)));
        created = Some(match created {
            None => version.created_at,
            Some(current) => current.min(version.created_at),
        });
        modified = Some(match modified {
            None => version.created_at,
            Some(current) => current.max(version.created_at),
        });
    }
    if let Some(first) = created {
        time_map.insert("created".to_owned(), serde_json::Value::String(iso(first)));
    }
    if let Some(last) = modified {
        time_map.insert("modified".to_owned(), serde_json::Value::String(iso(last)));
    }
    serde_json::json!({
        "_id": package,
        "name": package,
        "dist-tags": dist_tags,
        "versions": version_map,
        "time": time_map,
        "access": "restricted",
    })
}

// ------------------------------------------------------------------ Upstream

#[derive(Debug, Clone)]
struct UpstreamConfig {
    url: String,
    enabled: bool,
    max_cache_bytes: i64,
    pinned: Vec<String>,
}

async fn load_upstream_config(state: &AppState) -> Result<UpstreamConfig, String> {
    let row = npm_upstream_config::Entity::find_by_id(CONFIG_ID.to_owned())
        .one(&state.db)
        .await
        .map_err(|error| format!("the upstream settings could not be read: {error}"))?;
    let row = if let Some(row) = row {
        row
    } else {
        let fresh = npm_upstream_config::ActiveModel {
            id: Set(CONFIG_ID.to_owned()),
            upstream_url: Set(std::env::var("OXPLOY_NPM_UPSTREAM_URL")
                .ok()
                .filter(|url| !url.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_UPSTREAM.to_owned())),
            enabled: Set(true),
            max_cache_bytes: Set(500 * 1024 * 1024),
            pinned_versions: Set("[]".to_owned()),
            updated_at: Set(now()),
        };
        fresh
            .insert(&state.db)
            .await
            .map_err(|error| format!("the upstream settings could not be made: {error}"))?
    };
    let pinned: Vec<String> = serde_json::from_str(&row.pinned_versions).unwrap_or_default();
    Ok(UpstreamConfig {
        url: row.upstream_url,
        enabled: row.enabled,
        max_cache_bytes: row.max_cache_bytes,
        pinned,
    })
}

fn is_pinned(config: &UpstreamConfig, package: &str, version: &str) -> bool {
    config.pinned.iter().any(|entry| entry == &format!("{package}@{version}"))
}

async fn cache_row(
    state: &AppState,
    package: &str,
    version: &str,
) -> Result<Option<npm_upstream_cache::Model>, String> {
    npm_upstream_cache::Entity::find()
        .filter(npm_upstream_cache::Column::PackageName.eq(package.to_owned()))
        .filter(npm_upstream_cache::Column::Version.eq(version.to_owned()))
        .one(&state.db)
        .await
        .map_err(|error| format!("the upstream cache could not be read: {error}"))
}

fn upstream_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| format!("the upstream client could not be made: {error}"))
}

/// The upstream packument of one package, revalidated with If-None-Match
/// and served from the cache when the upstream answers 304 or is down.
async fn upstream_packument(
    state: &AppState,
    config: &UpstreamConfig,
    package: &str,
) -> Result<Option<serde_json::Value>, String> {
    let cached = cache_row(state, package, "").await?;
    let url = format!("{}/{package}", config.url.trim_end_matches('/'));
    let client = upstream_client()?;
    let mut request = client.get(&url).header("Accept", "application/json");
    if let Some(row) = &cached
        && let Some(etag) = &row.etag
    {
        request = request.header("If-None-Match", etag);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(_) => {
            return cached
                .and_then(|row| row.manifest)
                .and_then(|text| serde_json::from_str(&text).ok())
                .map_or(Ok(None), |value| Ok(Some(value)));
        }
    };
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        return cached
            .and_then(|row| row.manifest)
            .and_then(|text| serde_json::from_str(&text).ok())
            .map_or(Ok(None), |value| Ok(Some(value)));
    }
    if !response.status().is_success() {
        return cached
            .and_then(|row| row.manifest)
            .and_then(|text| serde_json::from_str(&text).ok())
            .map_or(Ok(None), |value| Ok(Some(value)));
    }
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let text = response
        .text()
        .await
        .map_err(|error| format!("the upstream packument could not be read: {error}"))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| format!("the upstream answered an unreadable packument: {error}"))?;
    let stamp = now();
    if let Some(row) = cached {
        let mut active = row.into_active_model();
        active.manifest = Set(Some(text));
        active.etag = Set(etag);
        active.last_validated_at = Set(Some(stamp));
        active.updated_at = Set(stamp);
        let _ = active.update(&state.db).await;
    } else {
        let fresh = npm_upstream_cache::ActiveModel {
            id: Set(ulid::Ulid::new().to_string()),
            package_name: Set(package.to_owned()),
            version: Set(String::new()),
            manifest: Set(Some(text)),
            tarball_path: Set(None),
            etag: Set(etag),
            integrity: Set(None),
            shasum: Set(None),
            pinned: Set(false),
            tarball_size: Set(0),
            last_validated_at: Set(Some(stamp)),
            created_at: Set(stamp),
            updated_at: Set(stamp),
        };
        let _ = fresh.insert(&state.db).await;
    }
    Ok(Some(value))
}

/// Point an upstream packument at this registry, so installs fetch the
/// tarball through the proxy and its cache.
fn rewrite_upstream_packument(
    packument: &serde_json::Value,
    package: &str,
    base: &str,
) -> serde_json::Value {
    let mut out = packument.clone();
    if let Some(versions) = out.get_mut("versions").and_then(serde_json::Value::as_object_mut) {
        for (version, manifest) in versions.iter_mut() {
            if let Some(dist) = manifest.get_mut("dist").and_then(serde_json::Value::as_object_mut)
            {
                dist.insert(
                    "tarball".to_owned(),
                    serde_json::Value::String(format!(
                        "{base}/{package}/-/{}",
                        tarball_file_name(package, version)
                    )),
                );
            }
        }
    }
    out
}

async fn upstream_tarball_bytes(
    state: &AppState,
    config: &UpstreamConfig,
    package: &str,
    version: &str,
) -> Result<Option<Vec<u8>>, String> {
    let relative = relative_tarball_path("cache", package, version);
    let path = absolute_tarball_path(state, &relative);
    if path.is_file()
        && let Ok(bytes) = tokio::fs::read(&path).await
    {
        return Ok(Some(bytes));
    }
    let Some(packument) = upstream_packument(state, config, package).await? else {
        return Ok(None);
    };
    let Some(dist) = packument
        .get("versions")
        .and_then(|versions| versions.get(version))
        .and_then(|manifest| manifest.get("dist"))
    else {
        return Ok(None);
    };
    let Some(tarball_url) = dist.get("tarball").and_then(serde_json::Value::as_str) else {
        return Ok(None);
    };
    // Only the host the operator configured may be fetched: a packument
    // that points elsewhere is not followed.
    let upstream_host =
        reqwest::Url::parse(&config.url).ok().and_then(|url| url.host_str().map(str::to_owned));
    let tarball_host =
        reqwest::Url::parse(tarball_url).ok().and_then(|url| url.host_str().map(str::to_owned));
    if upstream_host.is_none() || upstream_host != tarball_host {
        return Err("the upstream packument points its tarball at another host".to_owned());
    }
    let client = upstream_client()?;
    let response = client
        .get(tarball_url)
        .send()
        .await
        .map_err(|error| format!("the upstream tarball could not be fetched: {error}"))?;
    if !response.status().is_success() {
        return Ok(None);
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|error| format!("the upstream tarball could not be read: {error}"))?
        .to_vec();
    write_tarball(state, &relative, &bytes).await?;
    let stamp = now();
    let integrity = dist.get("integrity").and_then(serde_json::Value::as_str).map(str::to_owned);
    let shasum = dist.get("shasum").and_then(serde_json::Value::as_str).map(str::to_owned);
    match cache_row(state, package, version).await? {
        Some(row) => {
            let mut active = row.into_active_model();
            active.tarball_path = Set(Some(relative));
            active.integrity = Set(integrity);
            active.shasum = Set(shasum);
            active.tarball_size = Set(i64::try_from(bytes.len()).unwrap_or(i64::MAX));
            active.pinned = Set(is_pinned(config, package, version));
            active.last_validated_at = Set(Some(stamp));
            active.updated_at = Set(stamp);
            let _ = active.update(&state.db).await;
        }
        None => {
            let _ = npm_upstream_cache::ActiveModel {
                id: Set(ulid::Ulid::new().to_string()),
                package_name: Set(package.to_owned()),
                version: Set(version.to_owned()),
                manifest: Set(None),
                tarball_path: Set(Some(relative)),
                etag: Set(None),
                integrity: Set(integrity),
                shasum: Set(shasum),
                pinned: Set(is_pinned(config, package, version)),
                tarball_size: Set(i64::try_from(bytes.len()).unwrap_or(i64::MAX)),
                last_validated_at: Set(Some(stamp)),
                created_at: Set(stamp),
                updated_at: Set(stamp),
            }
            .insert(&state.db)
            .await;
        }
    }
    Ok(Some(bytes))
}

// ------------------------------------------------------------------ Registry

/// Split a registry path into its package and the rest after it. A scoped
/// name is two segments; the remainder decides the operation.
fn split_package(segments: &[String]) -> Option<(String, Vec<String>)> {
    let first = segments.first()?;
    if let Some(scope) = first.strip_prefix('@') {
        // Scoped names arrive as two segments (@scope, name) or as one
        // percent-encoded segment (@scope/name). Handle both so real npm
        // clients and URL-encoded callers reach the same package.
        if let Some(slash) = first[1..].find('/') {
            let name = &first[1 + slash + 1..];
            if scope.is_empty() || name.is_empty() {
                return None;
            }
            return Some((first.clone(), segments.iter().skip(1).cloned().collect()));
        }
        let name = segments.get(1)?;
        if scope.is_empty() || name.is_empty() {
            return None;
        }
        Some((format!("{first}/{name}"), segments.iter().skip(2).cloned().collect()))
    } else {
        Some((first.clone(), segments.iter().skip(1).cloned().collect()))
    }
}

async fn registry_any(
    State(state): State<AppState>,
    session: MaybeAuthUser,
    headers: HeaderMap,
    uri: Uri,
    method: Method,
    body: Bytes,
) -> Response {
    let path = uri.path();
    let inner = path.strip_prefix("/npm").unwrap_or(path);
    let segments: Vec<String> =
        inner.split('/').filter(|part| !part.is_empty()).map(percent_decode).collect();
    let base = registry_base(&headers);
    if segments == ["-", "ping"] {
        return npm_ok(serde_json::json!({}));
    }
    if segments == ["-", "whoami"] {
        return match resolve_caller(&state, &headers, &session.0).await {
            Some(caller) => {
                let username = username_of(&state, &caller.user_id).await;
                npm_ok(serde_json::json!({ "username": username }))
            }
            None => npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized"),
        };
    }
    if segments.first().map(String::as_str) == Some("-")
        && segments.get(1).map(String::as_str) == Some("user")
    {
        if method != Method::PUT {
            return npm_error(axum::http::StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
        }
        return login(&state, &body).await;
    }
    if segments.first().map(String::as_str) == Some("-")
        && segments.get(1).map(String::as_str) == Some("package")
    {
        // /-/package/<name>/dist-tags/<tag> and the tarball form
        // /-/package/<name>/-/<file>.tgz
        let rest = &segments[2..];
        if rest.len() >= 2 && rest[rest.len() - 1] == "dist-tags" {
            let package_segments = &rest[..rest.len() - 1];
            let Some((package, _)) = split_package(package_segments) else {
                return npm_error(axum::http::StatusCode::NOT_FOUND, "package not found");
            };
            return dist_tags_root(&state, &headers, &session.0, &package, &method).await;
        }
        if rest.len() >= 3 && rest[rest.len() - 2] == "dist-tags" {
            let tag = rest[rest.len() - 1].clone();
            let package_segments = &rest[..rest.len() - 2];
            let Some((package, _)) = split_package(package_segments) else {
                return npm_error(axum::http::StatusCode::NOT_FOUND, "package not found");
            };
            return dist_tag_op(&state, &headers, &session.0, &package, &tag, &method, &body).await;
        }
        if rest.len() >= 3 && rest[rest.len() - 2] == "-" {
            let file = &rest[rest.len() - 1];
            let package_segments = &rest[..rest.len() - 2];
            let Some((package, _)) = split_package(package_segments) else {
                return npm_error(axum::http::StatusCode::NOT_FOUND, "package not found");
            };
            return serve_tarball(&state, &headers, &session.0, &package, file).await;
        }
        return npm_error(axum::http::StatusCode::NOT_FOUND, "not found");
    }
    let Some((package, rest)) = split_package(&segments) else {
        return npm_error(axum::http::StatusCode::NOT_FOUND, "package not found");
    };
    match (method, rest.as_slice()) {
        (Method::GET, []) => get_packument(&state, &headers, &session.0, &package, &base).await,
        (Method::PUT, []) => publish(&state, &headers, &session.0, &package, &body).await,
        (Method::PUT, [rev_tag, _]) if rev_tag == "-rev" => {
            publish(&state, &headers, &session.0, &package, &body).await
        }
        (Method::POST, []) => deprecate(&state, &headers, &session.0, &package, &body).await,
        (Method::DELETE, []) => unpublish_package(&state, &headers, &session.0, &package).await,
        (Method::DELETE, [rev_tag, _]) if rev_tag == "-rev" => {
            unpublish_package(&state, &headers, &session.0, &package).await
        }
        (Method::DELETE, [version, rev_tag, _]) if rev_tag == "-rev" => {
            unpublish_version(&state, &headers, &session.0, &package, version).await
        }
        (Method::GET, [only]) if only == "-" => {
            npm_error(axum::http::StatusCode::NOT_FOUND, "package not found")
        }
        (Method::GET, [dash, file]) if dash == "-" => {
            serve_tarball(&state, &headers, &session.0, &package, file).await
        }
        (Method::GET, [version]) => {
            get_version(&state, &headers, &session.0, &package, version, &base).await
        }
        (Method::DELETE, [version]) => {
            unpublish_version(&state, &headers, &session.0, &package, version).await
        }
        _ => npm_error(axum::http::StatusCode::NOT_FOUND, "not found"),
    }
}

async fn write_caller(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
) -> Result<Caller, Response> {
    if let Some((row, access)) = caller_token(state, headers).await {
        let caller = Caller { user_id: row.user_id.clone(), access };
        if caller.may_write(package, row.package_pattern.as_deref()) {
            return Ok(caller);
        }
        return Err(npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized"));
    }
    match session {
        Some(auth) => Ok(Caller { user_id: auth.user_id(), access: "write".to_owned() }),
        None => Err(npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized")),
    }
}

async fn get_packument(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
    base: &str,
) -> Response {
    if let Err(response) = authorize_read(state, headers, session, package).await {
        return response;
    }
    match load_local_versions(state, package).await {
        Ok(versions) if !versions.is_empty() => {
            let dist_tags = match load_package(state, package).await {
                Ok(Some(row)) => {
                    serde_json::from_str(&row.dist_tags).unwrap_or_else(|_| serde_json::json!({}))
                }
                _ => serde_json::json!({}),
            };
            npm_ok(build_packument(package, &versions, &dist_tags, base))
        }
        Ok(_) => match load_upstream_config(state).await {
            Ok(config) if config.enabled => {
                match upstream_packument(state, &config, package).await {
                    Ok(Some(packument)) => {
                        npm_ok(rewrite_upstream_packument(&packument, package, base))
                    }
                    Ok(None) => npm_error(axum::http::StatusCode::NOT_FOUND, "package not found"),
                    Err(error) => npm_error(axum::http::StatusCode::BAD_GATEWAY, &error),
                }
            }
            Ok(_) => npm_error(axum::http::StatusCode::NOT_FOUND, "package not found"),
            Err(error) => npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error),
        },
        Err(error) => npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

async fn authorize_read(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
) -> Result<(), Response> {
    if let Some((row, _access)) = caller_token(state, headers).await {
        if !pattern_matches(row.package_pattern.as_deref(), package) {
            return Err(npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized"));
        }
        return Ok(());
    }
    if session.is_some() {
        return Ok(());
    }
    Err(npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized"))
}

async fn get_version(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
    version: &str,
    base: &str,
) -> Response {
    if let Err(response) = authorize_read(state, headers, session, package).await {
        return response;
    }
    if let Ok(versions) = load_local_versions(state, package).await
        && let Some(found) = versions.iter().find(|entry| entry.version == version)
    {
        return npm_ok(manifest_with_dist(found, package, base));
    }
    match load_upstream_config(state).await {
        Ok(config) if config.enabled => match upstream_packument(state, &config, package).await {
            Ok(Some(packument)) => {
                let rewritten = rewrite_upstream_packument(&packument, package, base);
                match rewritten.get("versions").and_then(|versions| versions.get(version)) {
                    Some(manifest) => npm_ok(manifest.clone()),
                    None => npm_error(axum::http::StatusCode::NOT_FOUND, "version not found"),
                }
            }
            Ok(None) => npm_error(axum::http::StatusCode::NOT_FOUND, "version not found"),
            Err(error) => npm_error(axum::http::StatusCode::BAD_GATEWAY, &error),
        },
        Ok(_) => npm_error(axum::http::StatusCode::NOT_FOUND, "version not found"),
        Err(error) => npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

async fn serve_tarball(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
    file: &str,
) -> Response {
    if let Err(response) = authorize_read(state, headers, session, package).await {
        return response;
    }
    if let Ok(versions) = load_local_versions(state, package).await
        && let Some(found) =
            versions.iter().find(|entry| tarball_file_name(package, &entry.version) == file)
    {
        let path = absolute_tarball_path(
            state,
            &relative_tarball_path("packages", package, &found.version),
        );
        if let Ok(bytes) = tokio::fs::read(&path).await {
            return (
                axum::http::StatusCode::OK,
                [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
                bytes,
            )
                .into_response();
        }
    }
    match load_upstream_config(state).await {
        Ok(config) if config.enabled => {
            // The file names its version: <base>-<version>.tgz
            let prefix = format!(
                "{}-",
                tarball_file_name(package, "").trim_end_matches(".tgz").trim_end_matches('-')
            );
            let version =
                file.strip_prefix(&prefix).and_then(|rest| rest.strip_suffix(".tgz")).unwrap_or("");
            if version.is_empty() {
                return npm_error(axum::http::StatusCode::NOT_FOUND, "tarball not found");
            }
            match upstream_tarball_bytes(state, &config, package, version).await {
                Ok(Some(bytes)) => (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
                    bytes,
                )
                    .into_response(),
                Ok(None) => npm_error(axum::http::StatusCode::NOT_FOUND, "tarball not found"),
                Err(error) => npm_error(axum::http::StatusCode::BAD_GATEWAY, &error),
            }
        }
        Ok(_) => npm_error(axum::http::StatusCode::NOT_FOUND, "tarball not found"),
        Err(error) => npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

fn attachments_of(body: &serde_json::Value) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let Some(attachments) = body.get("_attachments") else {
        return out;
    };
    let decode = |data: &str| -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(data.trim()))
            .unwrap_or_default()
    };
    if let Some(items) = attachments.as_array() {
        for item in items {
            let name = item.get("name").and_then(serde_json::Value::as_str).unwrap_or("");
            let data = item.get("data").and_then(serde_json::Value::as_str).unwrap_or("");
            if name.is_empty() || data.is_empty() {
                continue;
            }
            let decoded = decode(data);
            if !decoded.is_empty() && decoded.len() <= MAX_TARBALL_BYTES {
                out.insert(name.to_owned(), decoded);
            }
        }
    } else if let Some(map) = attachments.as_object() {
        for (name, item) in map {
            let data = item.get("data").and_then(serde_json::Value::as_str).unwrap_or("");
            if data.is_empty() {
                continue;
            }
            let decoded = decode(data);
            if !decoded.is_empty() && decoded.len() <= MAX_TARBALL_BYTES {
                out.insert(name.clone(), decoded);
            }
        }
    }
    out
}

async fn publish(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
    body: &Bytes,
) -> Response {
    if let Err(problem) = validate_package_name(package) {
        return npm_error(axum::http::StatusCode::BAD_REQUEST, &problem);
    }
    let caller = match write_caller(state, headers, session, package).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let value: serde_json::Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(error) => {
            return npm_error(
                axum::http::StatusCode::BAD_REQUEST,
                &format!("the publish body is not JSON: {error}"),
            );
        }
    };
    let Some(versions_in) = value.get("versions").and_then(serde_json::Value::as_object) else {
        return npm_error(
            axum::http::StatusCode::BAD_REQUEST,
            "the publish body holds no versions",
        );
    };
    let attachments = attachments_of(&value);
    let existing_package = match load_package(state, package).await {
        Ok(row) => row,
        Err(error) => return npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error),
    };
    let package_row = if let Some(row) = existing_package {
        row
    } else {
        let fresh = npm_package::ActiveModel {
            id: Set(ulid::Ulid::new().to_string()),
            name: Set(package.to_owned()),
            dist_tags: Set("{}".to_owned()),
            created_at: Set(now()),
            updated_at: Set(now()),
        };
        match fresh.insert(&state.db).await {
            Ok(row) => row,
            Err(error) => {
                return npm_error(
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("the package could not be made: {error}"),
                );
            }
        }
    };
    let mut dist_tags: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&package_row.dist_tags).unwrap_or_default();
    let mut touched_latest: Option<String> = None;
    let incoming_versions: std::collections::BTreeSet<String> =
        versions_in.keys().cloned().collect();
    for (version, manifest_in) in versions_in {
        if !oxploy_domain::devtools::is_valid_version(version) {
            return npm_error(
                axum::http::StatusCode::BAD_REQUEST,
                &format!("version {version} is not a semantic version"),
            );
        }
        let file_name = tarball_file_name(package, version);
        let attachment = attachments
            .get(&file_name)
            .or_else(|| if attachments.len() == 1 { attachments.values().next() } else { None })
            .cloned();
        let deprecated_in =
            manifest_in.get("deprecated").and_then(serde_json::Value::as_str).map(str::to_owned);
        let existing = npm_package_version::Entity::find()
            .filter(npm_package_version::Column::PackageName.eq(package.to_owned()))
            .filter(npm_package_version::Column::Version.eq(version.clone()))
            .one(&state.db)
            .await
            .ok()
            .flatten();
        let mut stored = manifest_in.clone();
        if let Some(object) = stored.as_object_mut() {
            object.remove("dist");
            object.remove("_attachments");
            object.remove("deprecated");
        }
        match (attachment, existing) {
            (Some(_bytes), Some(_)) => {
                return npm_error(
                    axum::http::StatusCode::FORBIDDEN,
                    &format!("cannot publish over existing version {package}@{version}"),
                );
            }
            (Some(bytes), None) => {
                let relative = relative_tarball_path("packages", package, version);
                if let Err(error) = write_tarball(state, &relative, &bytes).await {
                    return npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error);
                }
                let row = npm_package_version::ActiveModel {
                    id: Set(ulid::Ulid::new().to_string()),
                    package_name: Set(package.to_owned()),
                    version: Set(version.clone()),
                    manifest: Set(serde_json::to_string(&stored).unwrap_or_default()),
                    tarball_path: Set(relative),
                    shasum: Set(shasum_of(&bytes)),
                    integrity: Set(integrity_of(&bytes)),
                    tarball_size: Set(i64::try_from(bytes.len()).unwrap_or(i64::MAX)),
                    deprecated: Set(deprecated_in),
                    published_by: Set(Some(caller.user_id.clone())),
                    created_at: Set(now()),
                };
                if let Err(error) = row.insert(&state.db).await {
                    return npm_error(
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("the version could not be stored: {error}"),
                    );
                }
                touched_latest = Some(version.clone());
            }
            (None, Some(row)) => {
                let mut active = row.into_active_model();
                active.manifest = Set(serde_json::to_string(&stored).unwrap_or_default());
                if deprecated_in.is_some() {
                    active.deprecated = Set(deprecated_in);
                }
                if let Err(error) = active.update(&state.db).await {
                    return npm_error(
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("the version could not be updated: {error}"),
                    );
                }
            }
            (None, None) => {
                return npm_error(
                    axum::http::StatusCode::BAD_REQUEST,
                    &format!("version {version} has no tarball attachment"),
                );
            }
        }
    }
    // npm unpublish of a single version sends a PUT with that version removed
    // (the versions map has no attachments; it may be empty when the last
    // version is removed). A real publish carries the tarball attachment and
    // must not prune the other versions.
    if attachments.is_empty() && value.get("versions").is_some_and(serde_json::Value::is_object) {
        let existing = npm_package_version::Entity::find()
            .filter(npm_package_version::Column::PackageName.eq(package.to_owned()))
            .all(&state.db)
            .await
            .unwrap_or_default();
        for row in existing {
            if !incoming_versions.contains(&row.version) {
                let _ =
                    tokio::fs::remove_file(absolute_tarball_path(state, &row.tarball_path)).await;
                let _ = npm_package_version::Entity::delete_by_id(row.id).exec(&state.db).await;
                dist_tags.retain(|_, value| value.as_str() != Some(row.version.as_str()));
            }
        }
    }
    if let Some(tags) = value.get("dist-tags").and_then(serde_json::Value::as_object) {
        for (tag, version) in tags {
            if let Err(problem) = validate_dist_tag(tag) {
                return npm_error(axum::http::StatusCode::BAD_REQUEST, &problem);
            }
            if let Some(version) = version.as_str() {
                dist_tags.insert(tag.clone(), serde_json::Value::String(version.to_owned()));
            }
        }
    } else if let Some(version) = touched_latest {
        dist_tags.insert("latest".to_owned(), serde_json::Value::String(version));
    }
    let mut active = package_row.into_active_model();
    active.dist_tags = Set(serde_json::to_string(&dist_tags).unwrap_or_default());
    active.updated_at = Set(now());
    if let Err(error) = active.update(&state.db).await {
        return npm_error(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            &format!("the package could not be updated: {error}"),
        );
    }
    npm_ok(serde_json::json!({ "ok": true }))
}

async fn deprecate(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
    body: &Bytes,
) -> Response {
    if let Err(response) = write_caller(state, headers, session, package).await {
        return response;
    }
    let value: serde_json::Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(_) => return npm_error(axum::http::StatusCode::BAD_REQUEST, "the body is not JSON"),
    };
    let Some(versions) = value.get("versions").and_then(serde_json::Value::as_object) else {
        return npm_error(axum::http::StatusCode::BAD_REQUEST, "the body holds no versions");
    };
    for (version, message) in versions {
        let row = npm_package_version::Entity::find()
            .filter(npm_package_version::Column::PackageName.eq(package.to_owned()))
            .filter(npm_package_version::Column::Version.eq(version.clone()))
            .one(&state.db)
            .await
            .ok()
            .flatten();
        if let Some(row) = row {
            let mut active = row.into_active_model();
            active.deprecated = Set(message.as_str().map(str::to_owned));
            let _ = active.update(&state.db).await;
        }
    }
    npm_ok(serde_json::json!({ "ok": true }))
}

async fn unpublish_version(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
    version: &str,
) -> Response {
    if let Err(response) = write_caller(state, headers, session, package).await {
        return response;
    }
    let row = npm_package_version::Entity::find()
        .filter(npm_package_version::Column::PackageName.eq(package.to_owned()))
        .filter(npm_package_version::Column::Version.eq(version.to_owned()))
        .one(&state.db)
        .await
        .ok()
        .flatten();
    let Some(row) = row else {
        return npm_error(axum::http::StatusCode::NOT_FOUND, "version not found");
    };
    let _ = tokio::fs::remove_file(absolute_tarball_path(state, &row.tarball_path)).await;
    let _ = npm_package_version::Entity::delete_by_id(row.id).exec(&state.db).await;
    npm_ok(serde_json::json!({ "ok": true }))
}

async fn unpublish_package(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
) -> Response {
    if let Err(response) = write_caller(state, headers, session, package).await {
        return response;
    }
    let versions = match load_local_versions(state, package).await {
        Ok(versions) => versions,
        Err(error) => return npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error),
    };
    for version in &versions {
        let relative = relative_tarball_path("packages", package, &version.version);
        let _ = tokio::fs::remove_file(absolute_tarball_path(state, &relative)).await;
    }
    let _ = npm_package_version::Entity::delete_many()
        .filter(npm_package_version::Column::PackageName.eq(package.to_owned()))
        .exec(&state.db)
        .await;
    if let Ok(Some(row)) = load_package(state, package).await {
        let _ = npm_package::Entity::delete_by_id(row.id).exec(&state.db).await;
    }
    npm_ok(serde_json::json!({ "ok": true }))
}

async fn dist_tags_root(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
    method: &Method,
) -> Response {
    if method != Method::GET {
        return npm_error(axum::http::StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    if let Err(response) = authorize_read(state, headers, session, package).await {
        return response;
    }
    match load_package(state, package).await {
        Ok(Some(row)) => {
            let tags: serde_json::Value =
                serde_json::from_str(&row.dist_tags).unwrap_or_else(|_| serde_json::json!({}));
            npm_ok(tags)
        }
        Ok(None) => npm_error(axum::http::StatusCode::NOT_FOUND, "package not found"),
        Err(error) => npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error),
    }
}

async fn dist_tag_op(
    state: &AppState,
    headers: &HeaderMap,
    session: &Option<AuthUser>,
    package: &str,
    tag: &str,
    method: &Method,
    body: &Bytes,
) -> Response {
    if let Err(problem) = validate_dist_tag(tag) {
        return npm_error(axum::http::StatusCode::BAD_REQUEST, &problem);
    }
    let caller = match write_caller(state, headers, session, package).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let _ = caller;
    let Some(row) = (match load_package(state, package).await {
        Ok(row) => row,
        Err(error) => return npm_error(axum::http::StatusCode::INTERNAL_SERVER_ERROR, &error),
    }) else {
        return npm_error(axum::http::StatusCode::NOT_FOUND, "package not found");
    };
    let mut tags: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&row.dist_tags).unwrap_or_default();
    if *method == Method::DELETE {
        tags.remove(tag);
    } else {
        let value: serde_json::Value = match serde_json::from_slice(body) {
            Ok(value) => value,
            Err(_) => {
                return npm_error(axum::http::StatusCode::BAD_REQUEST, "the body is not JSON");
            }
        };
        let version = match &value {
            serde_json::Value::String(text) => text.as_str(),
            _ => value.get("version").and_then(serde_json::Value::as_str).unwrap_or_default(),
        };
        if version.is_empty() {
            return npm_error(axum::http::StatusCode::BAD_REQUEST, "the body holds no version");
        }
        tags.insert(tag.to_owned(), serde_json::Value::String(version.to_owned()));
    }
    let mut active = row.into_active_model();
    active.dist_tags = Set(serde_json::to_string(&tags).unwrap_or_default());
    active.updated_at = Set(now());
    if let Err(error) = active.update(&state.db).await {
        return npm_error(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            &format!("the dist-tag could not be stored: {error}"),
        );
    }
    npm_ok(serde_json::json!({ "ok": true }))
}

async fn login(state: &AppState, body: &Bytes) -> Response {
    let value: serde_json::Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(_) => return npm_error(axum::http::StatusCode::BAD_REQUEST, "the body is not JSON"),
    };
    let name = value.get("name").and_then(serde_json::Value::as_str).unwrap_or("");
    let password = value.get("password").and_then(serde_json::Value::as_str).unwrap_or("");
    if name.is_empty() || password.is_empty() {
        return npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let account_user = user::Entity::find()
        .filter(user::Column::Email.eq(name.to_owned()))
        .one(&state.db)
        .await
        .ok()
        .flatten();
    let Some(account_user) = account_user else {
        return npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized");
    };
    let credentials = oxploy_infra::db::services::auth::find_credentials_account_by_user(
        &state.db,
        &account_user.id,
    )
    .await
    .ok()
    .flatten();
    let Some(credentials) = credentials else {
        return npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized");
    };
    let Some(hash) = credentials.password else {
        return npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized");
    };
    let valid = oxploy_auth::verify_password(password, &hash).unwrap_or(false);
    if !valid {
        return npm_error(axum::http::StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let secret = make_token_secret();
    let row = npm_token::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        user_id: Set(account_user.id.clone()),
        name: Set("npm login".to_owned()),
        token_hash: Set(sha256_hex(&secret)),
        access: Set("write".to_owned()),
        package_pattern: Set(None),
        expires_at: Set(None),
        revoked_at: Set(None),
        last_used_at: Set(None),
        created_at: Set(now()),
    };
    if let Err(error) = row.insert(&state.db).await {
        return npm_error(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            &format!("the token could not be made: {error}"),
        );
    }
    npm_ok(serde_json::json!({
        "ok": true,
        "token": secret,
        "username": username_of(state, &account_user.id).await,
    }))
}

/// The registry router, mounted at /npm by the application builder.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .nest(
            "/npm",
            Router::new()
                .route("/{*rest}", axum::routing::any(registry_any))
                .layer(axum::extract::DefaultBodyLimit::max(MAX_TARBALL_BYTES + 16 * 1024 * 1024)),
        )
        .with_state(state)
}

// ------------------------------------------------------------- Management API

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PackageSummary {
    pub name: String,
    pub versions: Vec<String>,
    pub dist_tags: serde_json::Value,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TokenSummary {
    pub id: String,
    pub name: String,
    pub access: String,
    pub package_pattern: Option<String>,
    pub expires_at: Option<String>,
    pub last_used_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateTokenRequest {
    pub name: String,
    pub access: String,
    pub package_pattern: Option<String>,
    pub expires_days: Option<i64>,
}

/// GET /npm/packages: the locally published packages.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/npm/packages",
    operation_id = "npm_list_packages",
    tag = "imports",
    responses((status = OK, body = Vec<PackageSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_packages(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<PackageSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
    let packages = npm_package::Entity::find()
        .order_by_asc(npm_package::Column::Name)
        .all(&state.db)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let mut out = Vec::new();
    for package in packages {
        let versions =
            load_local_versions(&state, &package.name).await.map_err(ApiError::Internal)?;
        out.push(PackageSummary {
            name: package.name.clone(),
            versions: versions.into_iter().map(|entry| entry.version).collect(),
            dist_tags: serde_json::from_str(&package.dist_tags)
                .unwrap_or_else(|_| serde_json::json!({})),
        });
    }
    Ok(Json(out))
}

/// GET /npm/tokens: the caller's tokens (all of them for an admin).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/npm/tokens",
    operation_id = "npm_list_tokens",
    tag = "imports",
    responses((status = OK, body = Vec<TokenSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_tokens(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<TokenSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
    let mut query = npm_token::Entity::find();
    if !(auth.is_admin() && tenancy::is_operator(&auth, &state.db).await?) {
        query = query.filter(npm_token::Column::UserId.eq(auth.user_id()));
    }
    let rows = query
        .order_by_desc(npm_token::Column::CreatedAt)
        .all(&state.db)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(
        rows.into_iter()
            .map(|row| TokenSummary {
                id: row.id,
                name: row.name,
                access: row.access,
                package_pattern: row.package_pattern,
                expires_at: row.expires_at.map(iso),
                last_used_at: row.last_used_at.map(iso),
                created_at: iso(row.created_at),
            })
            .collect(),
    ))
}

/// POST /npm/tokens: make a token. The secret is answered once.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/npm/tokens",
    operation_id = "npm_create_token",
    tag = "imports",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateTokenRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Registry)?;
    if body.name.trim().is_empty() || body.name.chars().count() > 100 {
        return Err(ApiError::BadRequest("name is between 1 and 100 characters".to_owned()));
    }
    if !matches!(body.access.as_str(), "read" | "write") {
        return Err(ApiError::BadRequest("access is read or write".to_owned()));
    }
    if let Some(pattern) = &body.package_pattern
        && (pattern.is_empty() || pattern.chars().count() > 214)
    {
        return Err(ApiError::BadRequest(
            "package_pattern is a package name, a scope prefix ending in /, or empty for all"
                .to_owned(),
        ));
    }
    let expires_at = body
        .expires_days
        .filter(|days| *days > 0)
        .map(|days| now() + chrono::TimeDelta::days(days));
    let secret = make_token_secret();
    let row = npm_token::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        user_id: Set(auth.user_id()),
        name: Set(body.name.trim().to_owned()),
        token_hash: Set(sha256_hex(&secret)),
        access: Set(body.access.clone()),
        package_pattern: Set(body.package_pattern.clone().filter(|p| !p.trim().is_empty())),
        expires_at: Set(expires_at),
        revoked_at: Set(None),
        last_used_at: Set(None),
        created_at: Set(now()),
    };
    let inserted =
        row.insert(&state.db).await.map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(serde_json::json!({
        "id": inserted.id,
        "name": inserted.name,
        "access": inserted.access,
        "token": secret,
    })))
}

/// DELETE /npm/tokens/{id}: revoke a token.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/npm/tokens/{id}",
    params(("id" = String, Path)),
    operation_id = "npm_revoke_token",
    tag = "imports",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn revoke_token(
    auth: AuthUser,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Registry)?;
    let row = npm_token::Entity::find_by_id(id)
        .one(&state.db)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?
        .ok_or_else(|| ApiError::NotFound("npm token not found".to_owned()))?;
    if row.user_id != auth.user_id()
        && !(auth.is_admin() && tenancy::is_operator(&auth, &state.db).await?)
    {
        return Err(ApiError::Forbidden("the token belongs to another user".to_owned()));
    }
    let mut active = row.into_active_model();
    active.revoked_at = Set(Some(now()));
    active.update(&state.db).await.map_err(|error| ApiError::Internal(error.to_string()))?;
    Ok(Json(serde_json::json!({ "revoked": true })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUpstreamRequest {
    pub upstream_url: String,
    pub enabled: bool,
    pub max_cache_bytes: i64,
    pub pinned_versions: Vec<String>,
}

/// GET /npm/upstream: the proxy settings and cache size.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/npm/upstream",
    operation_id = "npm_get_upstream",
    tag = "imports",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_upstream(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
    let config = load_upstream_config(&state).await.map_err(ApiError::Internal)?;
    let cached_cells = npm_upstream_cache::Entity::find()
        .filter(npm_upstream_cache::Column::Version.ne(""))
        .all(&state.db)
        .await
        .unwrap_or_default();
    let cached: i64 = cached_cells.iter().map(|row| row.tarball_size).sum();
    Ok(Json(serde_json::json!({
        "upstream_url": config.url,
        "enabled": config.enabled,
        "max_cache_bytes": config.max_cache_bytes,
        "pinned_versions": config.pinned,
        "cached_bytes": cached,
    })))
}

/// PUT /npm/upstream: change the proxy settings.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/npm/upstream",
    operation_id = "npm_update_upstream",
    tag = "imports",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_upstream(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateUpstreamRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Admin, ResourceType::Settings)?;
    tenancy::require_operator(&auth, &state.db).await?;
    let url = reqwest::Url::parse(body.upstream_url.trim())
        .map_err(|_| ApiError::BadRequest("upstream_url is not an address".to_owned()))?;
    let private_http = (url.scheme() == "http" && matches!(url.host_str(), Some("localhost")))
        || (url.scheme() == "http"
            && url.host_str().and_then(|host| host.parse::<std::net::IpAddr>().ok()).is_some_and(
                |ip| match ip {
                    std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
                    std::net::IpAddr::V6(v6) => {
                        v6.is_loopback() || v6.segments()[0] & 0xfe00 == 0xfc00
                    }
                },
            ));
    if url.scheme() != "https" && !private_http {
        return Err(ApiError::BadRequest(
            "upstream_url must use https (plain http only to a private address)".to_owned(),
        ));
    }
    if body.max_cache_bytes < 0 {
        return Err(ApiError::BadRequest("max_cache_bytes is not negative".to_owned()));
    }
    for pinned in &body.pinned_versions {
        let Some(at) = pinned.rfind('@') else {
            return Err(ApiError::BadRequest(format!("pinned version {pinned:?} is name@version")));
        };
        if validate_package_name(&pinned[..at]).is_err()
            || !oxploy_domain::devtools::is_valid_version(&pinned[at + 1..])
        {
            return Err(ApiError::BadRequest(format!(
                "pinned version {pinned:?} is name@version with a valid version"
            )));
        }
    }
    let existing = npm_upstream_config::Entity::find_by_id(CONFIG_ID.to_owned())
        .one(&state.db)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let stamp = now();
    match existing {
        Some(row) => {
            let mut active = row.into_active_model();
            active.upstream_url = Set(body.upstream_url.trim().trim_end_matches('/').to_owned());
            active.enabled = Set(body.enabled);
            active.max_cache_bytes = Set(body.max_cache_bytes);
            active.pinned_versions =
                Set(serde_json::to_string(&body.pinned_versions).unwrap_or_default());
            active.updated_at = Set(stamp);
            active
                .update(&state.db)
                .await
                .map_err(|error| ApiError::Internal(error.to_string()))?;
        }
        None => {
            npm_upstream_config::ActiveModel {
                id: Set(CONFIG_ID.to_owned()),
                upstream_url: Set(body.upstream_url.trim().trim_end_matches('/').to_owned()),
                enabled: Set(body.enabled),
                max_cache_bytes: Set(body.max_cache_bytes),
                pinned_versions: Set(
                    serde_json::to_string(&body.pinned_versions).unwrap_or_default()
                ),
                updated_at: Set(stamp),
            }
            .insert(&state.db)
            .await
            .map_err(|error| ApiError::Internal(error.to_string()))?;
        }
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// POST /npm/upstream/cleanup: evict the oldest unpinned cache tarballs
/// until the cache is within its size bound.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/npm/upstream/cleanup",
    operation_id = "npm_cleanup_cache",
    tag = "imports",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn cleanup_cache(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Admin, ResourceType::Settings)?;
    tenancy::require_operator(&auth, &state.db).await?;
    let config = load_upstream_config(&state).await.map_err(ApiError::Internal)?;
    let rows = npm_upstream_cache::Entity::find()
        .filter(npm_upstream_cache::Column::Version.ne(""))
        .order_by_asc(npm_upstream_cache::Column::CreatedAt)
        .all(&state.db)
        .await
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    let mut total: i64 = rows.iter().map(|row| row.tarball_size).sum();
    let mut removed: i64 = 0;
    let mut freed: i64 = 0;
    for row in &rows {
        if total <= config.max_cache_bytes {
            break;
        }
        if row.pinned || is_pinned(&config, &row.package_name, &row.version) {
            continue;
        }
        if let Some(relative) = &row.tarball_path {
            let _ = tokio::fs::remove_file(absolute_tarball_path(&state, relative)).await;
        }
        freed += row.tarball_size;
        total -= row.tarball_size;
        removed += 1;
        let _ = npm_upstream_cache::Entity::delete_by_id(row.id.clone()).exec(&state.db).await;
    }
    Ok(Json(serde_json::json!({
        "removed": removed,
        "freed_bytes": freed,
        "remaining_bytes": total,
    })))
}

/// The management routes of the registry, under /api/v1.
pub fn management_routes() -> Router<AppState> {
    Router::new()
        .route("/npm/packages", get(list_packages))
        .route("/npm/tokens", get(list_tokens).post(create_token))
        .route("/npm/tokens/{id}", delete(revoke_token))
        .route("/npm/upstream", get(get_upstream).put(update_upstream))
        .route("/npm/upstream/cleanup", post(cleanup_cache))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_patterns_cover_scopes() {
        assert!(pattern_matches(None, "anything"));
        assert!(pattern_matches(Some("@oxploy/"), "@oxploy/widget"));
        assert!(!pattern_matches(Some("@oxploy/"), "other"));
        assert!(pattern_matches(Some("lodash"), "lodash"));
        assert!(!pattern_matches(Some("lodash"), "lodash-extra"));
    }

    #[test]
    fn packument_carries_dist_and_tags() {
        let versions = vec![LocalVersion {
            version: "1.0.0".to_owned(),
            manifest: serde_json::json!({"name":"@oxploy/widget","version":"1.0.0"}),
            shasum: "abc".to_owned(),
            integrity: "sha512-x".to_owned(),
            deprecated: None,
            created_at: now(),
        }];
        let packument = build_packument(
            "@oxploy/widget",
            &versions,
            &serde_json::json!({"latest":"1.0.0"}),
            "http://panel.test/npm",
        );
        assert_eq!(packument["dist-tags"]["latest"], "1.0.0");
        let dist = &packument["versions"]["1.0.0"]["dist"];
        assert_eq!(
            dist["tarball"],
            "http://panel.test/npm/@oxploy/widget/-/oxploy-widget-1.0.0.tgz"
        );
        assert_eq!(packument["access"], "restricted");
    }

    #[test]
    fn segments_split_scoped_names() {
        let (package, rest) = split_package(&[
            "@scope".to_owned(),
            "pkg".to_owned(),
            "-".to_owned(),
            "f.tgz".to_owned(),
        ])
        .unwrap();
        assert_eq!(package, "@scope/pkg");
        assert_eq!(rest, vec!["-".to_owned(), "f.tgz".to_owned()]);
        let (plain, rest) = split_package(&["lodash".to_owned(), "1.0.0".to_owned()]).unwrap();
        assert_eq!(plain, "lodash");
        assert_eq!(rest, vec!["1.0.0".to_owned()]);
    }
}
