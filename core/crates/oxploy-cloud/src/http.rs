//! JSON over HTTPS for a provider's API, with the token as a bearer.
//!
//! The providers differ in how a list is paged and in how an error is
//! spelled, and not in much else: this knows both for each of them.

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::Value;

use crate::{CloudError, CloudProvider};

/// How long one request may take, as Coolify's clients allow.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// How many rows a page holds at Hetzner.
const PER_PAGE: u64 = 50;

/// How many rows a page holds at DigitalOcean, the most it takes.
const DO_PER_PAGE: u64 = 200;

/// How many rows a page holds at Vultr.
const VULTR_PER_PAGE: u64 = 100;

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
    kind: CloudProvider,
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
        Ok(Self {
            client,
            base: base.trim().trim_end_matches('/').to_owned(),
            provider: name,
            kind: provider,
        })
    }

    /// A client at a stand-in base URL, for tests.
    #[cfg(test)]
    pub(crate) fn at_base(provider: CloudProvider, base: &str) -> Result<Self, CloudError> {
        let client = reqwest::Client::builder()
            .use_rustls_tls()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|source| CloudError::Client { provider: provider.label(), source })?;
        Ok(Self {
            client,
            base: base.trim().trim_end_matches('/').to_owned(),
            provider: provider.label(),
            kind: provider,
        })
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

    /// Every row of a list, under `key` in each answer, a page at a time
    /// as the provider pages its lists.
    ///
    /// Hetzner and DigitalOcean number their pages, and say which is next.
    /// Vultr names the next page by a cursor. Hostinger's short lists are
    /// whole in one answer, as an array, and its paged ones hold their rows
    /// under `data` and take a page number alone.
    pub async fn list(&self, path: &str, key: &str, token: &str) -> Result<Vec<Value>, CloudError> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut rows = Vec::new();
        let mut page: u64 = 1;
        let mut cursor: Option<String> = None;
        loop {
            let asking = match self.kind {
                CloudProvider::Hetzner => {
                    format!("{path}{separator}page={page}&per_page={PER_PAGE}")
                }
                CloudProvider::DigitalOcean => {
                    format!("{path}{separator}page={page}&per_page={DO_PER_PAGE}")
                }
                CloudProvider::Vultr => cursor.as_ref().map_or_else(
                    || format!("{path}{separator}per_page={VULTR_PER_PAGE}"),
                    |cursor| format!("{path}{separator}per_page={VULTR_PER_PAGE}&cursor={cursor}"),
                ),
                CloudProvider::Hostinger if page == 1 => path.to_owned(),
                CloudProvider::Hostinger => format!("{path}{separator}page={page}"),
            };
            let answer = self.call(Method::GET, &asking, token, None).await?;
            let paged = if self.kind == CloudProvider::Hostinger {
                hostinger_rows(&answer, key, &mut rows)
            } else {
                if let Some(found) = answer.get(key).and_then(Value::as_array) {
                    rows.extend(found.iter().cloned());
                }
                false
            };
            let next = match self.kind {
                CloudProvider::Hetzner => answer
                    .pointer("/meta/pagination/next_page")
                    .and_then(Value::as_u64)
                    .is_some_and(|next| next > page),
                CloudProvider::DigitalOcean => answer
                    .pointer("/links/pages/next")
                    .and_then(Value::as_str)
                    .is_some_and(|next| !next.is_empty()),
                CloudProvider::Vultr => {
                    cursor = answer
                        .pointer("/meta/links/next")
                        .and_then(Value::as_str)
                        .and_then(cursor_in);
                    cursor.is_some()
                }
                CloudProvider::Hostinger => paged,
            };
            if !next || page >= MAX_PAGES {
                return Ok(rows);
            }
            page += 1;
        }
    }
}

/// The rows of an answer of Hostinger, added to `rows`: the answer itself
/// where it is an array, or what it holds under `data` or `key`. Says
/// whether the list is paged and this page was not the last.
fn hostinger_rows(answer: &Value, key: &str, rows: &mut Vec<Value>) -> bool {
    if let Some(whole) = answer.as_array() {
        rows.extend(whole.iter().cloned());
        return false;
    }
    let held = answer.get("data").or_else(|| answer.get(key));
    let Some(held) = held.and_then(Value::as_array) else {
        return false;
    };
    let more = !held.is_empty();
    rows.extend(held.iter().cloned());
    more
}

/// The cursor a link to the next page names, as `?cursor=...` in it.
fn cursor_in(next: &str) -> Option<String> {
    let after = next.split_once("cursor=")?.1;
    let value = after.split('&').next().unwrap_or_default().trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Where the API of `provider` is.
fn api_base(provider: CloudProvider) -> &'static str {
    match provider {
        CloudProvider::Hetzner => crate::hetzner::API_BASE,
        CloudProvider::Vultr => crate::vultr::API_BASE,
        CloudProvider::DigitalOcean => crate::digitalocean::API_BASE,
        CloudProvider::Hostinger => crate::hostinger::API_BASE,
    }
}

/// The environment variable that names another place for the API of
/// `provider`.
fn api_base_env(provider: CloudProvider) -> &'static str {
    match provider {
        CloudProvider::Hetzner => crate::hetzner::API_BASE_ENV,
        CloudProvider::Vultr => crate::vultr::API_BASE_ENV,
        CloudProvider::DigitalOcean => crate::digitalocean::API_BASE_ENV,
        CloudProvider::Hostinger => crate::hostinger::API_BASE_ENV,
    }
}

/// How long the provider asks to wait after a `429`: its `Retry-After`
/// when it sends one, and never more than [`RATE_WAIT_MAX`]. DigitalOcean
/// sends the moment its window resets instead, as `RateLimit-Reset`.
fn retry_after(response: &reqwest::Response) -> Duration {
    if let Some(seconds) = header(response, reqwest::header::RETRY_AFTER) {
        return Duration::from_secs(seconds).min(RATE_WAIT_MAX);
    }
    let reset = header(response, reqwest::header::HeaderName::from_static("ratelimit-reset"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|since| since.as_secs());
    match reset {
        Some(reset) if reset > now => Duration::from_secs(reset - now).min(RATE_WAIT_MAX),
        _ => RATE_WAIT,
    }
}

/// A header that holds a whole number of seconds.
fn header(response: &reqwest::Response, name: reqwest::header::HeaderName) -> Option<u64> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
}

/// The error the provider's answer names: a `429` is never read here, as
/// the call is made again instead.
///
/// Each provider spells it its own way. Hetzner says `{"error": {"code",
/// "message"}}` with the fields it refused under `details`; Vultr says
/// `{"error": "..."}`; DigitalOcean `{"id", "message"}`; Hostinger
/// `{"message"}`, with what it refused under `errors`.
fn refusal(provider: &'static str, status: StatusCode, body: &str) -> CloudError {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let object = parsed.as_ref().and_then(Value::as_object);
    let hetzner = object.and_then(|answer| answer.get("error")).filter(|error| error.is_object());
    let said = |key: &str| {
        hetzner
            .and_then(|error| error.get(key))
            .or_else(|| object.and_then(|answer| answer.get(key)))
    };
    let code = said("code")
        .or_else(|| object.and_then(|answer| answer.get("id")))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let fields: Vec<String> = hetzner
        .and_then(|error| error.pointer("/details/fields"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|field| field.get("name"))
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .chain(
            object
                .and_then(|answer| answer.get("errors"))
                .and_then(Value::as_object)
                .map_or_default(|errors| errors.keys().cloned().collect::<Vec<_>>()),
        )
        .collect();
    let mut message = said("message")
        .or_else(|| object.and_then(|answer| answer.get("error")))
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
