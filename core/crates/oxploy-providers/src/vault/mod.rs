//! Clients of the secret managers a vault provider record can name (P15.S04).
//!
//! Every client answers three questions: whether the stored credentials are
//! accepted, which secrets they reach, and what the value of each of some of
//! them is. Nothing here writes, so a credential that may read is enough for
//! all three. The fields each manager takes are listed in
//! `docs/configuration.md`.
//!
//! A listed name is a reference that `fetch` accepts, so its shape is the
//! manager's own: where one secret holds many values, as a KV v2 secret or a
//! JSON secret does, a name is `path:field`.

mod aws;
mod azure;
mod doppler;
mod hashicorp;
mod infisical;
mod phase;
mod scaleway;

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use serde_json::Value;
use tracing::instrument;

use self::aws::Aws;
use self::azure::Azure;
use self::doppler::Doppler;
use self::hashicorp::Hashicorp;
use self::infisical::Infisical;
use self::phase::Phase;
use self::scaleway::Scaleway;
use crate::connection::transport_words;

/// How long one request to a secret manager may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// The most of a manager's answer that an error repeats.
const DETAIL_MAX_CHARS: usize = 300;

/// The most pages of a listing that is followed, whatever a manager keeps answering.
const MAX_PAGES: usize = 25;

/// The seven secret managers a vault provider record can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretManager {
    /// HashiCorp Vault, KV version 2.
    Hashicorp,
    /// Infisical.
    Infisical,
    /// AWS Secrets Manager.
    Aws,
    /// Doppler.
    Doppler,
    /// Azure Key Vault.
    Azure,
    /// Scaleway Secret Manager.
    Scaleway,
    /// Phase.
    Phase,
}

/// Why a secret manager could not answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VaultError {
    /// A field the manager needs is not in the config, or is empty.
    #[error("{provider}: {field} is missing from the config")]
    MissingConfig {
        /// The manager that needs the field.
        provider: &'static str,
        /// The field.
        field: &'static str,
    },

    /// A reference is not shaped as the manager reads one.
    #[error("invalid {provider} reference \"{reference}\": expected {expected}")]
    InvalidReference {
        /// The manager the reference is for.
        provider: &'static str,
        /// The reference as it was written.
        reference: String,
        /// What the manager reads.
        expected: &'static str,
    },

    /// The manager refused the credentials.
    #[error("{provider}: authentication failed (status {status}: {detail})")]
    Auth {
        /// The manager that refused them.
        provider: &'static str,
        /// The status of its answer.
        status: u16,
        /// What it said, which never holds a credential.
        detail: String,
    },

    /// What was asked for is not there.
    #[error("{provider}: {resource} not found")]
    NotFound {
        /// The manager asked.
        provider: &'static str,
        /// What is missing: a secret, or a field of one.
        resource: String,
    },

    /// The manager answered with an error.
    #[error("{provider}: request failed (status {status}: {detail})")]
    Api {
        /// The manager that answered.
        provider: &'static str,
        /// The status of its answer.
        status: u16,
        /// What it said, which never holds a credential.
        detail: String,
    },

    /// The manager answered, but not as what was asked needs.
    #[error("{provider}: {detail}")]
    Refused {
        /// The manager that answered.
        provider: &'static str,
        /// What it said, or what is wrong with what it has.
        detail: String,
    },

    /// The manager could not be reached.
    #[error("{provider}: {detail}")]
    Unreachable {
        /// The manager that was asked.
        provider: &'static str,
        /// Where the request stopped.
        detail: String,
    },

    /// A success whose body could not be read as what it should hold.
    #[error("{provider}: could not read its answer: {detail}")]
    BadAnswer {
        /// The manager whose answer could not be read.
        provider: &'static str,
        /// What could not be read.
        detail: String,
    },
}

/// A credential, which no `Debug` of a client writes anywhere.
#[derive(Clone, PartialEq, Eq)]
struct Secret(String);

impl Secret {
    fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// A client of one secret manager, built from the decrypted `config` of a
/// vault provider record.
#[derive(Debug, Clone)]
pub struct SecretManagerClient {
    /// Which manager it talks to.
    manager: SecretManager,
    /// The client of that manager.
    client: Client,
}

#[derive(Debug, Clone)]
enum Client {
    Hashicorp(Hashicorp),
    Infisical(Infisical),
    Aws(Aws),
    Doppler(Doppler),
    Azure(Azure),
    Scaleway(Scaleway),
    Phase(Phase),
}

impl SecretManagerClient {
    /// The client of `manager`, built from the decrypted `config` of a vault
    /// provider record.
    ///
    /// # Errors
    ///
    /// [`VaultError::MissingConfig`] when a field the manager needs is not in
    /// `config`, or is empty.
    pub fn new(manager: SecretManager, config: &Value) -> Result<Self, VaultError> {
        let client = match manager {
            SecretManager::Hashicorp => Client::Hashicorp(Hashicorp::new(config)?),
            SecretManager::Infisical => Client::Infisical(Infisical::new(config)?),
            SecretManager::Aws => Client::Aws(Aws::new(config)?),
            SecretManager::Doppler => Client::Doppler(Doppler::new(config)?),
            SecretManager::Azure => Client::Azure(Azure::new(config)?),
            SecretManager::Scaleway => Client::Scaleway(Scaleway::new(config)?),
            SecretManager::Phase => Client::Phase(Phase::new(config)?),
        };
        Ok(Self { manager, client })
    }

    /// Asks the manager whether it accepts the stored credentials.
    ///
    /// # Errors
    ///
    /// [`VaultError::Auth`] when it does not, and any other [`VaultError`]
    /// when it could not be asked.
    #[instrument(skip_all, fields(manager = ?self.manager))]
    pub async fn test_connection(&self) -> Result<(), VaultError> {
        match &self.client {
            Client::Hashicorp(client) => client.test_connection().await,
            Client::Infisical(client) => client.test_connection().await,
            Client::Aws(client) => client.test_connection().await,
            Client::Doppler(client) => client.test_connection().await,
            Client::Azure(client) => client.test_connection().await,
            Client::Scaleway(client) => client.test_connection().await,
            Client::Phase(client) => client.test_connection().await,
        }
    }

    /// The names of the secrets the credentials reach, sorted and without a
    /// double. Each is a reference that [`Self::fetch`] reads.
    ///
    /// # Errors
    ///
    /// Any [`VaultError`] the manager gives.
    #[instrument(skip_all, fields(manager = ?self.manager))]
    pub async fn list_secret_names(&self) -> Result<Vec<String>, VaultError> {
        let mut names = match &self.client {
            Client::Hashicorp(client) => client.list_secret_names().await?,
            Client::Infisical(client) => client.list_secret_names().await?,
            Client::Aws(client) => client.list_secret_names().await?,
            Client::Doppler(client) => client.list_secret_names().await?,
            Client::Azure(client) => client.list_secret_names().await?,
            Client::Scaleway(client) => client.list_secret_names().await?,
            Client::Phase(client) => client.list_secret_names().await?,
        };
        names.sort();
        names.dedup();
        Ok(names)
    }

    /// The value of each reference, by reference. Nothing is stored: the
    /// values live as long as the caller keeps them.
    ///
    /// # Errors
    ///
    /// [`VaultError::NotFound`] when a reference names no secret, and any
    /// other [`VaultError`] when the manager could not be asked.
    #[instrument(skip_all, fields(manager = ?self.manager, references = references.len()))]
    pub async fn fetch(
        &self,
        references: &[String],
    ) -> Result<BTreeMap<String, String>, VaultError> {
        match &self.client {
            Client::Hashicorp(client) => client.fetch(references).await,
            Client::Infisical(client) => client.fetch(references).await,
            Client::Aws(client) => client.fetch(references).await,
            Client::Doppler(client) => client.fetch(references).await,
            Client::Azure(client) => client.fetch(references).await,
            Client::Scaleway(client) => client.fetch(references).await,
            Client::Phase(client) => client.fetch(references).await,
        }
    }
}

/// The decrypted `config` of a vault provider record, as one manager reads it.
#[derive(Debug, Clone, Copy)]
struct Config<'a> {
    provider: &'static str,
    fields: &'a Value,
}

impl<'a> Config<'a> {
    fn new(provider: &'static str, fields: &'a Value) -> Self {
        Self { provider, fields }
    }

    /// The value of a field the manager cannot work without.
    fn required(self, field: &'static str) -> Result<&'a str, VaultError> {
        self.optional(field).ok_or(VaultError::MissingConfig { provider: self.provider, field })
    }

    /// The value of a field, or `fallback` when it is left out or empty.
    fn or_default(self, field: &str, fallback: &'static str) -> &'a str {
        self.optional(field).unwrap_or(fallback)
    }

    /// The value of a field that may be left out.
    fn optional(self, field: &str) -> Option<&'a str> {
        self.fields.get(field).and_then(Value::as_str).filter(|value| !value.trim().is_empty())
    }

    /// An address out of the field, without a trailing slash: the field itself
    /// when the manager has no usual address, and otherwise the field or `fallback`.
    fn base_url(
        self,
        field: &'static str,
        fallback: Option<&'static str>,
    ) -> Result<String, VaultError> {
        let url = match fallback {
            Some(fallback) => self.or_default(field, fallback),
            None => self.required(field)?,
        };
        Ok(url.trim_end_matches('/').to_owned())
    }
}

/// Sends the requests of one client, and turns a refusal into a [`VaultError`].
#[derive(Debug, Clone)]
struct Http {
    client: reqwest::Client,
    provider: &'static str,
    /// The credentials of the client, which never appear in an error.
    credentials: Vec<Secret>,
}

impl Http {
    fn new(provider: &'static str, credentials: Vec<Secret>) -> Result<Self, VaultError> {
        // No redirect is followed: a client sends its credential in a header of
        // its own, and a redirect could take that header to another host.
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| VaultError::Unreachable {
                provider,
                detail: format!("no HTTP client could be made for it: {error}"),
            })?;
        Ok(Self { client, provider, credentials })
    }

    fn get(&self, url: impl reqwest::IntoUrl) -> reqwest::RequestBuilder {
        self.client.get(url)
    }

    fn post(&self, url: impl reqwest::IntoUrl) -> reqwest::RequestBuilder {
        self.client.post(url)
    }

    /// Sends the request, as [`Self::send_opt`] does, and reads a 404 as
    /// [`VaultError::NotFound`].
    async fn send(
        &self,
        request: reqwest::RequestBuilder,
        credentials_refused: fn(u16, &str) -> bool,
    ) -> Result<reqwest::Response, VaultError> {
        self.send_opt(request, credentials_refused).await?.ok_or_else(|| VaultError::NotFound {
            provider: self.provider,
            resource: "what was asked for".to_owned(),
        })
    }

    /// Sends the request. A success comes back to be read, and a 404 is `None`:
    /// what was asked for is not there. Anything else is the manager's refusal.
    async fn send_opt(
        &self,
        request: reqwest::RequestBuilder,
        credentials_refused: fn(u16, &str) -> bool,
    ) -> Result<Option<reqwest::Response>, VaultError> {
        let response = request.send().await.map_err(|error| VaultError::Unreachable {
            provider: self.provider,
            detail: transport_words(&error),
        })?;
        let status = response.status().as_u16();
        if response.status().is_success() {
            return Ok(Some(response));
        }
        let body = response.text().await.unwrap_or_default();
        if status == 404 {
            return Ok(None);
        }
        Err(self.refusal(status, &body, credentials_refused))
    }

    /// The JSON of a successful answer.
    async fn read_json(&self, response: reqwest::Response) -> Result<Value, VaultError> {
        response.json().await.map_err(|error| VaultError::BadAnswer {
            provider: self.provider,
            detail: cut(error.to_string()),
        })
    }

    fn refusal(
        &self,
        status: u16,
        body: &str,
        credentials_refused: fn(u16, &str) -> bool,
    ) -> VaultError {
        // AWS Secrets Manager answers a missing secret with 400 and an
        // exception whose name ends in `NotFoundException`.
        if status == 400
            && exception_of(body).is_some_and(|kind| kind.ends_with("NotFoundException"))
        {
            return VaultError::NotFound {
                provider: self.provider,
                resource: "the secret".to_owned(),
            };
        }
        let mut detail = detail_of(body).unwrap_or_else(|| format!("HTTP {status}"));
        for credential in &self.credentials {
            if detail.contains(credential.expose()) {
                detail = detail.replace(credential.expose(), "[redacted]");
            }
        }
        let detail = cut(detail);
        if credentials_refused(status, body) {
            VaultError::Auth { provider: self.provider, status, detail }
        } else {
            VaultError::Api { provider: self.provider, status, detail }
        }
    }
}

/// 401 and 403: the usual answers to a bad credential.
fn standard_refusal(status: u16, _body: &str) -> bool {
    matches!(status, 401 | 403)
}

/// The answers of a login that leave no doubt about the credentials being
/// wrong: the request itself is one the manager knows.
fn login_refused(status: u16, _body: &str) -> bool {
    matches!(status, 400 | 401 | 403 | 422)
}

/// Splits a reference at its last `:`, as `path:field`.
fn split_reference<'a>(
    provider: &'static str,
    reference: &'a str,
    expected: &'static str,
) -> Result<(&'a str, &'a str), VaultError> {
    reference
        .rsplit_once(':')
        .filter(|(path, field)| !path.is_empty() && !field.is_empty())
        .ok_or_else(|| VaultError::InvalidReference {
            provider,
            reference: reference.to_owned(),
            expected,
        })
}

/// A value as a variable takes it: a string as written, and anything else as JSON.
fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// A field of a JSON secret, as [`text_of`] reads it.
fn field_of(json: &Value, field: &str) -> Option<String> {
    json.get(field).and_then(text_of)
}

/// `path` with every `/`-separated segment percent-encoded, so that a
/// character of a name cannot be read as a separator or as a query.
fn encode_path(path: &str) -> String {
    path.split('/').map(encode_segment).collect::<Vec<_>>().join("/")
}

fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The message in the error body of any of the managers: Vault's `errors`,
/// Doppler's `messages`, a `message`, Azure's `error_description`, or the
/// `message` of an `error` object. Anything else is left out: it could be a
/// page of anything.
fn detail_of(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let object = value.as_object()?;
    for key in ["message", "Message", "error_description", "error", "errors", "messages"] {
        match object.get(key) {
            Some(Value::String(text)) if !text.is_empty() => return Some(text.clone()),
            Some(Value::Array(items)) => {
                let joined = items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; ");
                if !joined.is_empty() {
                    return Some(joined);
                }
            }
            Some(Value::Object(error)) => {
                if let Some(Value::String(message)) = error.get("message") {
                    return Some(message.clone());
                }
            }
            _ => {}
        }
    }
    exception_of(body)
}

/// The `__type` of an AWS answer.
fn exception_of(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body)
        .ok()?
        .get("__type")
        .and_then(Value::as_str)
        .filter(|kind| !kind.is_empty())
        .map(str::to_owned)
}

fn cut(detail: String) -> String {
    if detail.chars().count() <= DETAIL_MAX_CHARS {
        return detail;
    }
    let kept: String = detail.chars().take(DETAIL_MAX_CHARS).collect();
    format!("{kept}…")
}
