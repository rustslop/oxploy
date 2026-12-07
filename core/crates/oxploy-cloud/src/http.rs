//! JSON over HTTPS for a provider's API, with the token as a bearer.

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::Value;

use crate::{CloudError, CloudProvider};

/// How long one request may take, as Coolify's clients allow.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// How many rows a page holds.
const PER_PAGE: u64 = 50;

/// A list is not followed past this many pages.
const MAX_PAGES: u64 = 200;

/// How often a call is made again when the provider rate limits it.
const RATE_RETRIES: u32 = 3;

/// The wait when the provider does not say how long.
const RATE_WAIT: Duration = Duration::from_secs(5);

/// The longest wait for a rate limit, whatever the provider says.
const RATE_WAIT_MAX: Duration = Duration::from_secs(30);

/// How much of an answer that is not JSON is kept.
const MESSAGE_MAX: usize = 300;

/// The client of one provider's API.
#[derive(Clone)]
pub struct Http {
    client: reqwest::Client,
    base: String,
    provider: &'static str,
}

impl std::fmt::Debug for Http {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http").field("base", &self.base).finish_non_exhaustive()
    }
}

impl Http {
    /// The client for `provider`, at its API or where `api_base_env` says.
    pub fn new(provider: CloudProvider) -> Result<Self, CloudError> {
        let name = provider.label();
        let client = reqwest::Client::builder()
            .use_rustls_tls()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|source| CloudError::Client { provider: name, source })?;
        let base = std::env::var(api_base_env(provider))
            .ok()
            .filter(|base| !base.trim().is_empty())
            .unwrap_or_else(|| api_base(provider).to_owned());
        Ok(Self { client, base: base.trim().trim_end_matches('/').to_owned(), provider: name })
    }

    /// One call. `path` starts with `/` and may hold a query.
    pub async fn call(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<&Value>,
    ) -> Result<Value, CloudError> {
        let url = format!("{}{path}", self.base);
        let mut attempt = 0;
        loop {
            let mut request = self.client.request(method.clone(), &url).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = match request.send().await {
                Ok(response) => response,
                Err(source) if source.is_timeout() => {
                    return Err(CloudError::Timeout { provider: self.provider });
                }
                Err(source) => {
                    return Err(CloudError::Transport { provider: self.provider, source });
                }
            };
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                let wait = retry_after(&response);
                attempt += 1;
                if attempt > RATE_RETRIES {
                    return Err(CloudError::RateLimited {
                        provider: self.provider,
                        retry_after_secs: Some(wait.as_secs()),
                    });
                }
                tracing::debug!(
                    provider = self.provider,
                    wait_secs = wait.as_secs(),
                    attempt,
                    "rate limited by a cloud API; asking again"
                );
                tokio::time::sleep(wait).await;
                continue;
            }
            if status == StatusCode::NO_CONTENT {
                return Ok(Value::Null);
            }
            if status.is_success() {
                return response.json().await.map_err(|source| CloudError::Protocol {
                    provider: self.provider,
                    message: source.to_string(),
                });
            }
            let text = response.text().await.unwrap_or_default();
            return Err(refusal(self.provider, status, &text));
        }
    }

    /// Every row of a list, a page at a time, under `key` in each answer.
    pub async fn list(&self, path: &str, key: &str, token: &str) -> Result<Vec<Value>, CloudError> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut rows = Vec::new();
        let mut page = 1;
        loop {
            let answer = self
                .call(
                    Method::GET,
                    &format!("{path}{separator}page={page}&per_page={PER_PAGE}"),
                    token,
                    None,
                )
                .await?;
            if let Some(found) = answer.get(key).and_then(Value::as_array) {
                rows.extend(found.iter().cloned());
            }
            let next = answer.pointer("/meta/pagination/next_page").and_then(Value::as_u64);
            match next {
                Some(next) if next > page && page < MAX_PAGES => page = next,
                _ => return Ok(rows),
            }
        }
    }
}

/// Where the API of `provider` is.
fn api_base(provider: CloudProvider) -> &'static str {
    match provider {
        CloudProvider::Hetzner => crate::hetzner::API_BASE,
    }
}

/// The environment variable that names another place for the API of
/// `provider`.
fn api_base_env(provider: CloudProvider) -> &'static str {
    match provider {
        CloudProvider::Hetzner => crate::hetzner::API_BASE_ENV,
    }
}

/// How long the provider asks to wait after a `429`: its `Retry-After` when
/// it sends one, and never more than [`RATE_WAIT_MAX`].
fn retry_after(response: &reqwest::Response) -> Duration {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or(RATE_WAIT, |seconds| Duration::from_secs(seconds).min(RATE_WAIT_MAX))
}

/// The error the provider's answer names: a `429` is never read here, as
/// the call is made again instead.
fn refusal(provider: &'static str, status: StatusCode, body: &str) -> CloudError {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let code = parsed
        .as_ref()
        .and_then(|error| error.pointer("/error/code"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let fields: Vec<String> = parsed
        .as_ref()
        .and_then(|error| error.pointer("/error/details/fields"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|field| field.get("name"))
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut message = parsed
        .as_ref()
        .and_then(|error| error.pointer("/error/message"))
        .and_then(Value::as_str)
        .map_or_else(|| plain(body, status), str::to_owned);
    if !fields.is_empty() {
        message.push_str(" (");
        message.push_str(&fields.join(", "));
        message.push(')');
    }
    if status == StatusCode::NOT_FOUND || code == "not_found" {
        return CloudError::NotFound { provider };
    }
    let unauthorized = matches!(status.as_u16(), 401 | 403)
        || matches!(code.as_str(), "unauthorized" | "forbidden");
    if unauthorized {
        return CloudError::Unauthorized { provider, message };
    }
    if status.is_client_error() {
        return CloudError::Refused { provider, status: status.as_u16(), code, message };
    }
    CloudError::Failed { provider, status: status.as_u16(), code, message }
}

/// What an answer that is not JSON says, kept short.
fn plain(body: &str, status: StatusCode) -> String {
    let text: String = body.trim().chars().take(MESSAGE_MAX).collect();
    if text.is_empty() { format!("HTTP {}", status.as_u16()) } else { text }
}
