//! The GitHub App manifest flow and what an App may do (P10.S02, GIT-010 and
//! GIT-016).
//!
//! These calls go to the API of GitHub, GitHub's own or another one that the
//! `github_url` of an account names, with plain `reqwest` requests of Oxploy's
//! own, as the installation client of [`crate::GitHubClient`] does since
//! P10.S07: octocrab attaches an Authorization header only to a request it
//! sees as going to GitHub.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::header::{ACCEPT, USER_AGENT};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ProviderError;

/// The API of GitHub itself.
pub const GITHUB_API_BASE: &str = "https://api.github.com";

/// The pages of GitHub itself.
const GITHUB_HTML_BASE: &str = "https://github.com";

/// The permissions Oxploy needs of a GitHub App, each at the least level
/// that is enough for it.
///
/// `contents` at `read` lets the App clone a private repository and read its
/// files, `metadata` at `read` list repositories and branches, and
/// `pull_requests` at `read` be told of the pull requests that preview
/// deployments are built from.
pub const REQUIRED_PERMISSIONS: [(&str, &str); 3] =
    [("contents", "read"), ("metadata", "read"), ("pull_requests", "read")];

/// What GitHub answers of a GitHub App itself (`GET /app`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPermissions {
    /// Each permission to the level the App has it at: `read`, `write`,
    /// `admin` or `none`.
    pub permissions: BTreeMap<String, String>,
    /// The events the App is told of.
    pub events: Vec<String>,
}

impl AppPermissions {
    /// The permissions in [`REQUIRED_PERMISSIONS`] that the App lacks or has
    /// at a lower level than Oxploy needs, in the order they are named there
    /// and each written as GitHub names it, as `contents: read`.
    #[must_use]
    pub fn missing(&self) -> Vec<String> {
        REQUIRED_PERMISSIONS
            .iter()
            .filter(|(name, level)| {
                rank(self.permissions.get(*name).map_or("none", String::as_str)) < rank(level)
            })
            .map(|(name, level)| format!("{name}: {level}"))
            .collect()
    }
}

/// How much a level of a permission lets the App do. A `write` covers what a
/// `read` does, and an `admin` what a `write` does.
fn rank(level: &str) -> u8 {
    match level {
        "read" => 1,
        "write" => 2,
        "admin" => 3,
        _ => 0,
    }
}

/// A GitHub App made from a manifest, as GitHub answers the conversion of
/// its code (`POST /app-manifests/{code}/conversions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestApp {
    /// The App's id.
    pub id: i64,
    /// The App's slug, which names it in the pages of GitHub.
    pub slug: String,
    /// The App's name.
    pub name: String,
    /// The App's client id.
    pub client_id: String,
    /// The App's client secret.
    pub client_secret: String,
    /// The App's private key, PEM.
    pub pem: String,
    /// The secret GitHub signs the App's webhooks with. GitHub makes one
    /// when the manifest named a webhook URL, and sends none otherwise.
    pub webhook_secret: Option<String>,
}

/// An installation of a GitHub App, as far as Oxploy reads it
/// (`GET /app/installations/{id}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallationOfApp {
    /// The App that was installed.
    pub app_id: i64,
    /// The account the App was installed on: a user or an organization.
    pub account_login: String,
}

/// The API of the GitHub an account is on: what its `github_url` says, and
/// GitHub's own when it says nothing or names the pages of GitHub itself.
#[must_use]
pub fn api_base_of(github_url: &str) -> &str {
    let url = github_url.trim().trim_end_matches('/');
    if url.is_empty() || url == GITHUB_HTML_BASE { GITHUB_API_BASE } else { url }
}

#[must_use]
fn is_github_itself(api_base: &str) -> bool {
    api_base.trim_end_matches('/') == GITHUB_API_BASE
}

/// The pages of the GitHub whose API is `api_base`: GitHub's own, or the
/// host that keeps its API under `/api/v3` or `/api`, as GitHub Enterprise
/// Server does.
#[must_use]
pub fn html_base_of(api_base: &str) -> &str {
    if is_github_itself(api_base) {
        return GITHUB_HTML_BASE;
    }
    let base = api_base.trim_end_matches('/');
    base.strip_suffix("/api/v3").or_else(|| base.strip_suffix("/api")).unwrap_or(base)
}

/// Where a manifest is posted: the page of GitHub that makes an App of it.
/// GitHub Enterprise Server keeps it where GitHub itself does.
#[must_use]
pub fn manifest_post_url(api_base: &str, state: &str) -> String {
    format!("{}/settings/apps/new?state={}", html_base_of(api_base), encode(state))
}

/// Where an App is installed: the page of GitHub that asks on which account.
/// GitHub itself serves it under `/apps`, GitHub Enterprise Server under `/github-apps`.
#[must_use]
pub fn install_url(api_base: &str, slug: &str, state: &str) -> String {
    let section = if is_github_itself(api_base) { "apps" } else { "github-apps" };
    format!("{}/{section}/{slug}/installations/new?state={}", html_base_of(api_base), encode(state))
}

/// The digits a percent-encoded byte is written with.
const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// Percent-encode a query value: the state is signed, so any byte of it that
/// a URL gives a meaning to has to be written as it is.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}

/// Exchange the code GitHub sent back with the manifest callback for the App
/// it made of that manifest.
///
/// The code stands for the App once and for a short while, and the answer is
/// the only time GitHub sends the private key, so nothing is asked for twice.
#[instrument(skip_all, fields(api_base))]
pub async fn convert_manifest_code(
    api_base: &str,
    code: &str,
) -> Result<ManifestApp, ProviderError> {
    let url = format!("{}/app-manifests/{code}/conversions", api_base.trim_end_matches('/'));
    let response = reqwest::Client::new()
        .post(&url)
        .header(ACCEPT, "application/vnd.github+json")
        .header(USER_AGENT, "oxploy")
        .send()
        .await
        .map_err(|error| crate::error::reqwest_to_provider_error("github", error))?;
    read_json(response, "the App").await.and_then(|value| read_as(value, "the App"))
}

/// Read what a GitHub App may do, asking as the App itself (`GET /app`).
#[instrument(skip_all, fields(api_base, app_id))]
pub async fn app_permissions(
    api_base: &str,
    app_id: i64,
    private_key_pem: &str,
) -> Result<AppPermissions, ProviderError> {
    let jwt = app_jwt(app_id, private_key_pem)?;
    let url = format!("{}/app", api_base.trim_end_matches('/'));
    let response = reqwest::Client::new()
        .get(&url)
        .header(ACCEPT, "application/vnd.github+json")
        .header(USER_AGENT, "oxploy")
        .bearer_auth(jwt)
        .send()
        .await
        .map_err(|error| crate::error::reqwest_to_provider_error("github", error))?;
    read_json(response, "the App's permissions")
        .await
        .and_then(|value| read_as(value, "the App's permissions"))
}

/// Read an installation of a GitHub App, asking as the App itself
/// (`GET /app/installations/{id}`). The App GitHub names in the answer is
/// what tells whether the installation is of this App.
#[instrument(skip_all, fields(api_base, app_id, installation_id))]
pub async fn installation_of_app(
    api_base: &str,
    app_id: i64,
    private_key_pem: &str,
    installation_id: u64,
) -> Result<InstallationOfApp, ProviderError> {
    let jwt = app_jwt(app_id, private_key_pem)?;
    let base = api_base.trim_end_matches('/');
    let url = format!("{base}/app/installations/{installation_id}");
    let response = reqwest::Client::new()
        .get(&url)
        .header(ACCEPT, "application/vnd.github+json")
        .header(USER_AGENT, "oxploy")
        .bearer_auth(jwt)
        .send()
        .await
        .map_err(|error| crate::error::reqwest_to_provider_error("github", error))?;
    read_json(response, "the installation")
        .await
        .and_then(|value| read_as(value, "the installation"))
}

/// A JSON Web Token that speaks for the GitHub App itself, for ten minutes.
pub(crate) fn app_jwt(app_id: i64, private_key_pem: &str) -> Result<String, ProviderError> {
    #[derive(Serialize)]
    struct Claims {
        iat: u64,
        exp: u64,
        iss: String,
    }

    let auth = |reason: String| ProviderError::Auth { provider: "github".to_owned(), reason };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(private_key_pem.as_bytes())
        .map_err(|error| auth(format!("invalid GitHub App private key: {error}")))?;
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
        &Claims { iat: now, exp: now.saturating_add(600), iss: app_id.to_string() },
        &key,
    )
    .map_err(|error| auth(error.to_string()))
}

/// Read GitHub's answer: its refusal in its own words when it refused, and
/// its body as JSON when it answered.
async fn read_json(
    response: reqwest::Response,
    what: &str,
) -> Result<serde_json::Value, ProviderError> {
    let status = response.status().as_u16();
    let body = response
        .text()
        .await
        .map_err(|error| crate::error::reqwest_to_provider_error("github", error))?;
    if !(200..300).contains(&status) {
        return Err(ProviderError::Api {
            provider: "github".to_owned(),
            status,
            message: body.chars().take(500).collect(),
        });
    }
    serde_json::from_str(&body).map_err(|error| ProviderError::Parse {
        provider: "github".to_owned(),
        reason: format!("GitHub did not answer {what} as JSON: {error}"),
    })
}

/// Read a GitHub answer as what it should hold.
fn read_as<T: serde::de::DeserializeOwned>(
    value: serde_json::Value,
    what: &str,
) -> Result<T, ProviderError> {
    serde_json::from_value(value).map_err(|error| ProviderError::Parse {
        provider: "github".to_owned(),
        reason: format!("GitHub's answer held no {what}: {error}"),
    })
}
