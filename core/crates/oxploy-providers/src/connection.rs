//! Connection checks: what a Git host answered when it was asked for its
//! repositories with the credentials stored for it (P10.S01).

use serde::Serialize;

/// The most of a provider's answer that is read back.
const DETAIL_MAX_CHARS: usize = 300;

/// How a provider refused the stored credentials, or why it never answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// 401: the token is invalid, expired or revoked.
    ExpiredToken,
    /// 403: the token is good, but it lacks a scope the request needs.
    MissingScope,
    /// 404: what was asked for is not there.
    NotFound,
    /// 429: too many requests.
    RateLimited,
    /// Any other answer that is not a success.
    Rejected,
    /// The provider could not be reached: its name does not resolve, the
    /// connection fails, the certificate is not trusted or it times out.
    Unreachable,
    /// A success whose body could not be read as what it should hold.
    BadAnswer,
}

/// Why a connection check failed, in the provider's own words where it gave them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectionFailure {
    /// The kind of refusal.
    pub kind: Refusal,
    /// What the provider said, or what went wrong on the way to it. It never
    /// holds a credential.
    pub detail: String,
    /// The scope the provider asked for, when it named one.
    pub scope: Option<String>,
}

impl ConnectionFailure {
    /// A failure that is not a provider's answer, such as an unreadable body
    /// or a host that could not be reached.
    pub(crate) fn other(kind: Refusal, detail: impl Into<String>) -> Self {
        Self { kind, detail: cut(detail.into()), scope: None }
    }
}

/// Read a provider's refusal out of the status and the body of its answer.
///
/// 401 is a token that is invalid, expired or revoked, 403 is a token that
/// lacks a scope, and the provider's own message is kept as the detail when
/// its body holds one. A body that is not one of the usual error shapes is
/// left out: it is a page of HTML, and it could hold anything.
#[must_use]
pub fn refusal(status: u16, body: &str) -> ConnectionFailure {
    let fallback = reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason().map(str::to_owned))
        .unwrap_or_else(|| format!("HTTP {status}"));
    let detail = || cut(message_of(body).unwrap_or(fallback));
    match status {
        401 => ConnectionFailure { kind: Refusal::ExpiredToken, detail: detail(), scope: None },
        403 => ConnectionFailure {
            kind: Refusal::MissingScope,
            detail: detail(),
            scope: scope_of(body),
        },
        404 => ConnectionFailure { kind: Refusal::NotFound, detail: detail(), scope: None },
        429 => ConnectionFailure { kind: Refusal::RateLimited, detail: detail(), scope: None },
        _ => ConnectionFailure { kind: Refusal::Rejected, detail: detail(), scope: None },
    }
}

/// Send the request of a connection check.
///
/// A success comes back to be read; anything else is the provider's refusal,
/// and a request that never got there is `Unreachable`. `secret` is scrubbed
/// from whatever is read back.
pub(crate) async fn send(
    request: reqwest::RequestBuilder,
    secret: &str,
) -> Result<reqwest::Response, ConnectionFailure> {
    match request.send().await {
        Ok(response) if response.status().is_success() => Ok(response),
        Ok(response) => {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            let mut failure = refusal(status, &body);
            scrub(&mut failure, secret);
            Err(failure)
        }
        Err(error) => Err(unreachable(&error)),
    }
}

/// Count the repositories in the answer of a connection check: the array
/// itself, or the array a paginating provider keeps at `list_at`.
pub(crate) async fn count(
    response: reqwest::Response,
    list_at: Option<&str>,
) -> Result<usize, ConnectionFailure> {
    let read = |body: String| {
        let value: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let list = match list_at {
            Some(key) => value.get(key).ok_or_else(|| format!("no {key} in the answer"))?,
            None => &value,
        };
        list.as_array().map_or_else(|| Err("not a list".to_owned()), |items| Ok(items.len()))
    };
    let body = response
        .text()
        .await
        .map_err(|e| ConnectionFailure::other(Refusal::Unreachable, transport_words(&e)))?;
    read(body).map_err(|what| ConnectionFailure::other(Refusal::BadAnswer, what))
}

fn unreachable(error: &reqwest::Error) -> ConnectionFailure {
    ConnectionFailure::other(Refusal::Unreachable, transport_words(error))
}

/// Where a request stopped on its way to a provider.
///
/// Only the kind of failure and the host are kept: the error's own text can
/// hold the whole request, and the request carries the credential.
pub(crate) fn transport_words(error: &reqwest::Error) -> String {
    let what = if error.is_timeout() {
        "timed out"
    } else if error.is_connect() {
        "could not connect"
    } else if error.is_request() {
        "could not send the request"
    } else {
        "was not answered"
    };
    error.url().and_then(|url| url.host_str().map(str::to_owned)).map_or_else(
        || format!("The provider {what}"),
        |host| format!("The provider {what}: {host}"),
    )
}

/// The message in the error body of any of the four hosts.
///
/// It is a `message`, an `error_description`, an `error` object with its own
/// `message` (Bitbucket), or a list of messages (Gitea and GitHub
/// validations).
fn message_of(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let text = |v: &serde_json::Value| v.as_str().map(str::to_owned);
    let list = |items: &[serde_json::Value]| {
        let joined: Vec<String> = items.iter().filter_map(|i| text(i)).collect();
        (!joined.is_empty()).then(|| joined.join("; "))
    };
    match &value {
        serde_json::Value::Object(map) => {
            if let Some(message) = map.get("message") {
                return text(message).or_else(|| message.as_array().and_then(|items| list(items)));
            }
            if let Some(description) = map.get("error_description") {
                return text(description);
            }
            match map.get("error") {
                Some(serde_json::Value::String(error)) => Some(error.clone()),
                Some(serde_json::Value::Object(error)) => {
                    error.get("message").and_then(|message| text(message))
                }
                _ => None,
            }
        }
        serde_json::Value::Array(items) => list(items),
        _ => None,
    }
}

/// The scope a provider named when it refused a token.
///
/// It is the `scope` of a GitLab answer, or the list a Gitea answer gives
/// after the word `scope`.
fn scope_of(body: &str) -> Option<String> {
    if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(body)
        && let Some(scope) = map.get("scope").and_then(serde_json::Value::as_str)
    {
        return Some(scope.to_owned());
    }
    let lower = body.to_ascii_lowercase();
    let start = lower.find("scope")? + "scope".len();
    let rest = body.get(start..)?;
    let opener = rest.find(['[', '"']).filter(|at| *at <= 12)?;
    let (closer, from) =
        if rest[opener..].starts_with('[') { (']', opener + 1) } else { ('"', opener + 1) };
    let end = rest[from..].find(closer)? + from;
    let scope = rest[from..end].trim_matches(['[', ']', '"', ' ']);
    (!scope.is_empty()).then(|| scope.to_owned())
}

fn scrub(failure: &mut ConnectionFailure, secret: &str) {
    if !secret.is_empty() && failure.detail.contains(secret) {
        failure.detail = failure.detail.replace(secret, "[redacted]");
    }
}

fn cut(detail: String) -> String {
    if detail.chars().count() <= DETAIL_MAX_CHARS {
        return detail;
    }
    let kept: String = detail.chars().take(DETAIL_MAX_CHARS).collect();
    format!("{kept}…")
}
