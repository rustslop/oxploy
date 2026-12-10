//! OAuth token refresh (P10.S03, GIT-011 and GIT-013).
//!
//! GitLab and Gitea give an access token that expires and a refresh token
//! that is good for one use: the next one comes with the new access token.
//! Two uses that refresh at once each spend the same refresh token, and one
//! of them burns the token the other has just replaced. So a token is read
//! through [`usable_token`], which refreshes it first when it is expired or
//! close to be, and lets one refresh at a time through for an account.
//!
//! The account is a [`TokenAccount`]: where its tokens are stored and how
//! its host is asked for new ones. This crate holds no database; the jobs
//! crate keeps the accounts in the `gitlab` and `gitea` tables.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tokio::sync::Mutex as AsyncMutex;

/// How long a refused refresh is remembered. A use that was waiting for the
/// refresh, or comes right after it, fails with that refusal instead of
/// asking the host again with a token it has just refused.
const REFUSAL_REMEMBERED: Duration = Duration::from_secs(30);

/// What a host answers to a request for a token.
#[derive(Debug, Clone, Deserialize)]
pub struct OAuthToken {
    /// The access token.
    pub access_token: String,
    /// What kind of token it is, usually `bearer`.
    pub token_type: Option<String>,
    /// In how many seconds the access token expires. A host that does not say
    /// gives none.
    #[serde(default, deserialize_with = "seconds")]
    pub expires_in: Option<i64>,
    /// The refresh token, when the host gives a new one with it.
    pub refresh_token: Option<String>,
    /// What the token may do.
    pub scope: Option<String>,
}

/// What is stored for an account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenState {
    /// The access token.
    pub access_token: Option<String>,
    /// The refresh token.
    pub refresh_token: Option<String>,
    /// When the access token expires, in seconds since the Unix epoch. A
    /// host that does not say leaves none.
    pub expires_at: Option<i64>,
}

impl TokenState {
    /// Whether the token has to be refreshed before a use at `now`, with
    /// `margin_secs` to spare for a clock that is not the host's.
    ///
    /// An access token with no known expiry is used as it is: nothing says it
    /// is about to end. An account with no access token needs a refresh.
    #[must_use]
    pub fn needs_refresh_at(&self, now: i64, margin_secs: i64) -> bool {
        match self.access_token.as_deref() {
            Some(token) if !token.is_empty() => {
                self.expires_at.is_some_and(|expires_at| now + margin_secs >= expires_at)
            }
            _ => true,
        }
    }
}

/// Why a host gave no new token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RefreshError {
    /// The host answered and refused: the refresh token was used, revoked or
    /// has expired, or the application's secret is wrong.
    #[error("{host} refused to give a new token ({status}): {detail}")]
    Refused {
        /// Which host refused.
        host: String,
        /// The status it answered with.
        status: u16,
        /// What it said. It holds no credential.
        detail: String,
    },
    /// The host could not be reached.
    #[error("{detail}")]
    Unreachable {
        /// Where the request stopped. It holds no credential.
        detail: String,
    },
    /// The host answered something else than a token.
    #[error("{host} answered no token: {detail}")]
    BadAnswer {
        /// Which host answered.
        host: String,
        /// What was wrong with the answer.
        detail: String,
    },
    /// The account has an access token that has expired and no refresh
    /// token to get a new one with.
    #[error("the access token has expired and no refresh token is stored to get a new one with")]
    NoRefreshToken,
    /// The OAuth application of the account is not whole: its id or its
    /// secret is not stored, so there is nothing to ask the host with.
    #[error("the {host} OAuth application of the account has no id or no secret stored")]
    NoApplication {
        /// Which host was to be asked.
        host: String,
    },
    /// The secret of the account's OAuth application is stored encrypted and
    /// cannot be read back: the process has no data key, or another one than
    /// stored it. The detail says which, and holds no credential.
    #[error("the {host} OAuth application secret of the account cannot be read back: {detail}")]
    SecretUnreadable {
        /// Which host was to be asked.
        host: String,
        /// Why the secret could not be read.
        detail: String,
    },
}

/// Why an account gave no token to use.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    /// The account holds neither token: it has to be authorized with its
    /// host first.
    #[error("the {provider} account has no token: authorize it with {provider} first")]
    NotConfigured {
        /// Which host the account is with.
        provider: &'static str,
    },
    /// The token expired or is about to, and the host gave no new one. The
    /// provider is marked broken.
    #[error(
        "the token of the {provider} account could not be refreshed, and its provider is \
             marked broken: {source}"
    )]
    Refresh {
        /// Which host the account is with.
        provider: &'static str,
        /// Why the host gave no new token.
        #[source]
        source: RefreshError,
        /// Whether this failure is the one that marked the provider broken.
        /// False when it was marked already, by a use that came first.
        newly_broken: bool,
    },
    /// The tokens could not be read from where they are stored, or the new
    /// ones could not be written.
    #[error("the tokens of the {provider} account could not be stored")]
    Store {
        /// Which host the account is with.
        provider: &'static str,
    },
}

/// An account whose access token is used through [`usable_token`].
///
/// Every method but [`refresh`](Self::refresh) is about where the tokens are
/// kept. [`refresh`](Self::refresh) asks the host.
pub trait TokenAccount: Send + Sync {
    /// The name of the host, `gitlab` or `gitea`, for messages and logs.
    fn provider(&self) -> &'static str;

    /// What tells two uses that they are of the same account.
    fn account(&self) -> &str;

    /// How long before its expiry a token is refreshed.
    fn refresh_margin_secs(&self) -> i64 {
        60
    }

    /// The tokens as they are stored.
    fn load(&self) -> impl Future<Output = Result<TokenState, TokenError>> + Send;

    /// Ask the host for a new access token with the refresh token of `state`.
    fn refresh(
        &self,
        state: &TokenState,
    ) -> impl Future<Output = Result<OAuthToken, RefreshError>> + Send;

    /// Store the new tokens, with the access token expiring at `expires_at`
    /// when that is known, and take the broken mark off the provider. The
    /// store is answered as stored where the tokens are stored and only the
    /// mark could not be taken off: it stays for the next store to take off.
    fn store(
        &self,
        token: &OAuthToken,
        expires_at: Option<i64>,
    ) -> impl Future<Output = Result<(), TokenError>> + Send;

    /// Mark the provider broken for `reason`. The answer says whether it was
    /// marked broken before.
    fn mark_broken(&self, reason: &str) -> impl Future<Output = Result<bool, TokenError>> + Send;
}

/// Seconds since the Unix epoch now.
#[must_use]
pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(i64::MAX))
}

/// The access token of `account` to use.
///
/// A token that is not expired, nor close to be, comes back as it is stored.
/// Otherwise the account is refreshed first: one refresh at a time, however
/// many uses ask at once. A use that waited for another's refresh reads the
/// tokens again under the lock and takes the new access token, so ten clones
/// of an expired token perform one refresh.
///
/// With `force` the token is refreshed even when it is still good.
///
/// When the refresh fails the provider is marked broken and
/// [`TokenError::Refresh`] comes back, saying with `newly_broken` whether
/// this was the failure that marked it.
pub async fn usable_token(account: &impl TokenAccount, force: bool) -> Result<String, TokenError> {
    if !force
        && let Some(token) = fresh_token(&account.load().await?, account.refresh_margin_secs())
    {
        return Ok(token);
    }
    let key = format!("{}:{}", account.provider(), account.account());
    let gate = gate_of(&key);
    let _one_at_a_time = gate.lock.lock().await;

    // Read again: a use that held the lock first may have refreshed the
    // token, and the refresh token read before is spent by now.
    let state = account.load().await?;
    let not_configured = || TokenError::NotConfigured { provider: account.provider() };
    let stored = |token: &Option<String>| token.as_deref().is_some_and(|t| !t.is_empty());
    if !force && let Some(token) = fresh_token(&state, account.refresh_margin_secs()) {
        return Ok(token);
    }
    if !stored(&state.refresh_token) {
        if !stored(&state.access_token) {
            return Err(not_configured());
        }
        let source = RefreshError::NoRefreshToken;
        let was_broken = account.mark_broken(&source.to_string()).await?;
        return Err(TokenError::Refresh {
            provider: account.provider(),
            source,
            newly_broken: !was_broken,
        });
    }
    if let Some(source) = remembered_refusal(&gate) {
        return Err(TokenError::Refresh {
            provider: account.provider(),
            source,
            newly_broken: false,
        });
    }

    let token = match account.refresh(&state).await {
        Ok(token) => token,
        Err(source) => {
            let was_broken = account.mark_broken(&source.to_string()).await?;
            remember_refusal(&gate, &source);
            return Err(TokenError::Refresh {
                provider: account.provider(),
                source,
                newly_broken: !was_broken,
            });
        }
    };
    let access_token = token.access_token.clone();
    let expires_at = token.expires_in.map(|secs| now_secs().saturating_add(secs));
    account.store(&token, expires_at).await?;
    forget_refusal(&gate);
    Ok(access_token)
}

/// The stored access token when it needs no refresh.
fn fresh_token(state: &TokenState, margin_secs: i64) -> Option<String> {
    (!state.needs_refresh_at(now_secs(), margin_secs))
        .then(|| state.access_token.clone())
        .flatten()
        .filter(|token| !token.is_empty())
}

/// One account's lock, with the last refusal of its host.
#[derive(Default)]
struct Gate {
    lock: AsyncMutex<()>,
    refusal: StdMutex<Option<(Instant, RefreshError)>>,
}

/// The lock of every account that was used in this process. There is one
/// entry for each account and no more, so nothing is taken off it.
static GATES: OnceLock<StdMutex<HashMap<String, Arc<Gate>>>> = OnceLock::new();

fn gate_of(key: &str) -> Arc<Gate> {
    let mut gates = GATES
        .get_or_init(|| StdMutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    Arc::clone(gates.entry(key.to_owned()).or_default())
}

/// What the host last refused this account, when it was not long ago.
fn remembered_refusal(gate: &Gate) -> Option<RefreshError> {
    let remembered = gate.refusal.lock().unwrap_or_else(PoisonError::into_inner).clone();
    remembered.filter(|(at, _)| at.elapsed() < REFUSAL_REMEMBERED).map(|(_, source)| source)
}

fn remember_refusal(gate: &Gate, source: &RefreshError) {
    *gate.refusal.lock().unwrap_or_else(PoisonError::into_inner) =
        Some((Instant::now(), source.clone()));
}

fn forget_refusal(gate: &Gate) {
    *gate.refusal.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// Read the token out of the answer of a token request.
///
/// `secrets` are left out of what is kept of a refusal.
pub(crate) async fn read_token(
    host: &str,
    response: reqwest::Response,
    secrets: &[&str],
) -> Result<OAuthToken, RefreshError> {
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    if !(200..300).contains(&status) {
        let mut detail = crate::connection::refusal(status, &body).detail;
        for secret in secrets {
            if !secret.is_empty() && detail.contains(secret) {
                detail = detail.replace(secret, "[redacted]");
            }
        }
        return Err(RefreshError::Refused { host: host.to_owned(), status, detail });
    }
    let token: OAuthToken = serde_json::from_str(&body)
        .map_err(|e| RefreshError::BadAnswer { host: host.to_owned(), detail: e.to_string() })?;
    if token.access_token.is_empty() {
        return Err(RefreshError::BadAnswer {
            host: host.to_owned(),
            detail: "no access_token in the answer".to_owned(),
        });
    }
    Ok(token)
}

/// Where a request stopped on its way to a host. The error's own text is
/// left out: it can hold the whole request, and the request carries the
/// application's secret and the refresh token.
pub(crate) fn unreachable(error: &reqwest::Error) -> RefreshError {
    RefreshError::Unreachable { detail: crate::connection::transport_words(error) }
}

/// Encode a value for the query string of a URL.
pub(crate) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// Read `expires_in` as a number or as a number in quotes, since a host may
/// answer either.
fn seconds<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::Number(number)) => number.as_i64(),
        Some(serde_json::Value::String(text)) => text.trim().parse::<i64>().ok(),
        _ => None,
    })
}
