//! Docker registry client.

#![allow(clippy::cast_possible_truncation)]

use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::{ProviderError, reqwest_to_provider_error};

const PROVIDER: &str = "registry";

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

/// A Docker image manifest (v2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// Schema version.
    pub schema_version: u32,
    /// Media type of the manifest.
    pub media_type: Option<String>,
    /// Manifest configuration.
    pub config: Option<ManifestConfig>,
    /// Layers in the image.
    pub layers: Vec<ManifestLayer>,
    /// Tags (present in manifest lists).
    pub tags: Option<Vec<String>>,
}

/// Configuration reference inside a manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestConfig {
    /// Media type of the config blob.
    pub media_type: String,
    /// Digest of the config blob.
    pub digest: String,
    /// Size in bytes.
    pub size: u64,
}

/// A layer reference inside a manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestLayer {
    /// Media type of the layer.
    pub media_type: String,
    /// Digest of the layer blob.
    pub digest: String,
    /// Size in bytes.
    pub size: u64,
}

/// Registry credentials.
#[derive(Debug, Clone)]
pub struct RegistryCredentials {
    /// Username.
    pub username: String,
    /// Password.
    pub password: String,
}

/// How long one request to a registry may take.
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

fn registry_request_error(error: reqwest::Error) -> ProviderError {
    reqwest_to_provider_error(PROVIDER, error)
}

/// What a `WWW-Authenticate: Bearer ...` challenge says about the token
/// server.
#[derive(Debug, Clone)]
struct BearerChallenge {
    /// The token server's URL (`realm`).
    realm: String,
    /// The service the token is for.
    service: Option<String>,
    /// What the token lets its holder do (`repository:library/nginx:pull`).
    scope: Option<String>,
}

/// The `realm`, `service` and `scope` of a `Bearer` challenge.
fn parse_bearer_challenge(header: &str) -> Option<BearerChallenge> {
    let rest = header.trim().strip_prefix("Bearer")?.trim_start();
    let mut realm = None;
    let mut service = None;
    let mut scope = None;
    for part in rest.split(',') {
        let (key, value) = part.trim().split_once('=')?;
        let value = value.trim().trim_matches('"');
        match key {
            "realm" => realm = Some(value.to_owned()),
            "service" => service = Some(value.to_owned()),
            "scope" => scope = Some(value.to_owned()),
            _ => {}
        }
    }
    Some(BearerChallenge { realm: realm?, service, scope })
}

/// What a token server answers.
#[derive(Debug, Deserialize)]
struct RegistryToken {
    /// The token to send as `Authorization: Bearer <token>`.
    token: String,
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

/// Docker registry (v2) API client.
#[derive(Debug, Clone)]
pub struct RegistryClient {
    /// Base URL of the registry (e.g. `https://registry.example.com`).
    pub url: String,
    /// Optional credentials.
    pub credentials: Option<RegistryCredentials>,
    /// HTTP client.
    client: reqwest::Client,
}

impl RegistryClient {
    /// Create a new registry client without authentication.
    pub fn new(url: &str) -> Self {
        let client = reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new());
        Self { url: url.trim_end_matches('/').to_owned(), credentials: None, client }
    }

    /// Create a new registry client with authentication.
    pub fn new_with_credentials(url: &str, username: &str, password: &str) -> Self {
        let client = reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new());
        Self {
            url: url.trim_end_matches('/').to_owned(),
            credentials: Some(RegistryCredentials {
                username: username.to_owned(),
                password: password.to_owned(),
            }),
            client,
        }
    }

    fn auth_header(&self) -> Option<String> {
        self.credentials.as_ref().map(|c| {
            let raw = format!("{}:{}", c.username, c.password);
            let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, raw);
            format!("Basic {encoded}")
        })
    }

    /// List tags for an image.
    ///
    /// `image` is the repository name (e.g. `library/nginx`).
    #[instrument(skip_all)]
    pub async fn list_tags(&self, image: &str) -> Result<Vec<String>, ProviderError> {
        let url = format!("{}/v2/{image}/tags/list", self.url);

        let mut req = self.client.get(&url);
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }

        let resp = req.send().await.map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, image));
        }

        let v: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let tags = v.get("tags").and_then(|t| t.as_array()).map_or_default(|arr| {
            arr.iter().filter_map(|item| item.as_str().map(|s| s.to_owned())).collect()
        });

        Ok(tags)
    }

    /// Get the manifest for a specific image tag.
    #[instrument(skip_all)]
    pub async fn get_manifest(&self, image: &str, tag: &str) -> Result<Manifest, ProviderError> {
        let url = format!("{}/v2/{image}/manifests/{tag}", self.url);

        let mut req = self.client.get(&url);
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }
        // Request the manifest in the preferred format.
        req = req.header(
            "Accept",
            "application/vnd.docker.distribution.manifest.v2+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json",
        );

        let resp = req.send().await.map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, &format!("{image}:{tag}")));
        }

        let media_type =
            resp.headers().get("content-type").and_then(|v| v.to_str().ok()).map(|s| s.to_owned());

        let v: serde_json::Value = resp.json().await.map_err(|e| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: e.to_string(),
        })?;

        let schema_version = v.get("schemaVersion").and_then(|s| s.as_u64()).unwrap_or(2) as u32;

        // Parse config and layers for v2 single manifests.
        let config = v.get("config").map(|c| ManifestConfig {
            media_type: c.get("mediaType").and_then(|m| m.as_str()).unwrap_or_default().to_owned(),
            digest: c.get("digest").and_then(|d| d.as_str()).unwrap_or_default().to_owned(),
            size: c.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
        });

        let layers = v.get("layers").and_then(|l| l.as_array()).map_or_default(|arr| {
            arr.iter()
                .map(|item| ManifestLayer {
                    media_type: item
                        .get("mediaType")
                        .and_then(|m| m.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    digest: item
                        .get("digest")
                        .and_then(|d| d.as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    size: item.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
                })
                .collect()
        });

        // Parse tags for manifest lists.
        let tags = v
            .get("tags")
            .and_then(|t| t.as_array())
            .map(|arr| arr.iter().filter_map(|item| item.as_str().map(|s| s.to_owned())).collect());

        Ok(Manifest { schema_version, media_type, config, layers, tags })
    }

    /// The digest the tag of `image` points at now (APP-020).
    ///
    /// A `HEAD` on the manifest, which is what the Docker client does to
    /// resolve a tag and what no registry counts as a pull. The answer is the
    /// `Docker-Content-Digest` header. A registry that answers `401` with a
    /// `Bearer` challenge, as Docker Hub does for everyone, is asked for a
    /// token first, with these credentials when there are any.
    ///
    /// `image` is the repository as the registry names it (`library/nginx`).
    #[instrument(skip_all, fields(image, tag))]
    pub async fn tag_digest(&self, image: &str, tag: &str) -> Result<String, ProviderError> {
        let url = format!("{}/v2/{image}/manifests/{tag}", self.url);
        let head = |authorization: Option<String>| {
            let mut req = self.client.head(&url);
            req = req.header(
                "Accept",
                "application/vnd.docker.distribution.manifest.v2+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json",
            );
            if let Some(authorization) = authorization {
                req = req.header("Authorization", authorization);
            }
            req.timeout(REQUEST_TIMEOUT)
        };

        let mut response = head(self.auth_header()).send().await.map_err(registry_request_error)?;
        if response.status().as_u16() == 401
            && let Some(challenge) = response
                .headers()
                .get("www-authenticate")
                .and_then(|value| value.to_str().ok())
                .and_then(parse_bearer_challenge)
        {
            let token = self.bearer_token(&challenge, image).await?;
            response = head(Some(format!("Bearer {}", token.token)))
                .send()
                .await
                .map_err(registry_request_error)?;
        }

        let status = response.status().as_u16();
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, &format!("{image}:{tag}")));
        }
        response
            .headers()
            .get("docker-content-digest")
            .and_then(|value| value.to_str().ok())
            .filter(|digest| digest.contains(':'))
            .map(str::to_owned)
            .ok_or_else(|| ProviderError::Parse {
                provider: PROVIDER.to_owned(),
                reason: format!("{image}:{tag} came with no Docker-Content-Digest header"),
            })
    }

    /// A pull token from the token server a `Bearer` challenge names.
    async fn bearer_token(
        &self,
        challenge: &BearerChallenge,
        image: &str,
    ) -> Result<RegistryToken, ProviderError> {
        let scope = challenge.scope.clone().unwrap_or_else(|| format!("repository:{image}:pull"));
        let mut req = self
            .client
            .get(&challenge.realm)
            .query(&[("service", challenge.service.as_deref()), ("scope", Some(scope.as_str()))])
            .timeout(REQUEST_TIMEOUT);
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }
        let response = req.send().await.map_err(registry_request_error)?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(classify_status(PROVIDER, status, &body, &challenge.realm));
        }
        response.json().await.map_err(|err| ProviderError::Parse {
            provider: PROVIDER.to_owned(),
            reason: format!("token server {}: {err}", challenge.realm),
        })
    }

    /// Check if the registry is reachable (hits the v2 endpoint).
    #[instrument(skip_all)]
    pub async fn ping(&self) -> Result<bool, ProviderError> {
        let url = format!("{}/v2/", self.url);

        let mut req = self.client.get(&url);
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", auth);
        }

        let resp = req.send().await.map_err(|e| reqwest_to_provider_error(PROVIDER, e))?;

        Ok(resp.status().as_u16() == 200 || resp.status().as_u16() == 401)
    }
}

fn classify_status(provider: &str, status: u16, body: &str, resource: &str) -> ProviderError {
    match status {
        401 | 403 => ProviderError::Auth { provider: provider.to_owned(), reason: body.to_owned() },
        404 => {
            ProviderError::NotFound { provider: provider.to_owned(), resource: resource.to_owned() }
        }
        429 => ProviderError::RateLimit { provider: provider.to_owned(), details: body.to_owned() },
        _ => ProviderError::Api { provider: provider.to_owned(), status, message: body.to_owned() },
    }
}
