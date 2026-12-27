//! The access token of a GitLab or Gitea account, refreshed before it is
//! used (P10.S03, GIT-011 and GIT-013).
//!
//! [`access_token`] is what a listing, a clone or a connection check goes
//! through. It reads the account's tokens and hands them to
//! [`usable_token`], which refreshes them when the access token is expired
//! or close to be, one refresh at a time for an account. The new tokens go
//! back to the account. When the host gives none, the provider is marked
//! broken ([`TokenAccount::mark_broken`]) and the members are told through
//! the `app_build_error` channels, once per break: a provider that stays
//! broken fails the builds that clone from it, and needs no second telling.
//!
//! A refresh asks the host and the OAuth application of the row its refresh
//! token was read from, and puts the new tokens only where the account still
//! names them and holds that refresh token: a `PATCH /{host}/{id}/account`
//! that changes the instance or the application takes the tokens, and one
//! that lands while a refresh is on its way leaves the account without them
//! and is sent nothing of the old ones (GIT-041).
//!
//! A code is exchanged with the host and the OAuth application of the row it
//! was read with, and its tokens are put only where the account still names
//! them: a `PATCH` that lands while the code is being exchanged leaves the
//! account without them, is sent nothing of the old ones, and the exchange is
//! answered as not stored (GIT-045).
//!
//! The secret of the account's OAuth application is stored encrypted by the
//! account routes (P10.S06), and read back here with the data key each
//! function is given: the one the API keeps in its state, or, where none is
//! given, the one the process runs with (`OXPLOY_DATA_KEY`), as a worker
//! does. A secret stored before those routes, in the clear, reads back as it
//! is. The account's own access and refresh tokens are sealed here, in the
//! one store ([`Row::store`]), with that same key, and opened where they are
//! read ([`Row::state`]): with no key configured they are stored as they
//! are, and a token stored before this, in the clear, reads back as it is
//! (P15.S03).
//!
//! A Bitbucket account has no token to refresh: its API token, or its app
//! password, is read as it is stored by [`bitbucket_clone_credentials`], for
//! the clone of a deploy, which GitLab and Gitea go through [`access_token`]
//! (GIT-025).

use oxploy_infra::db::entities::{azure_devops, bitbucket, git_provider, gitea, gitlab};
use oxploy_notifications::{NotificationEvent, NotificationMessage, Severity};
use oxploy_providers::token_refresh::{
    OAuthToken, RefreshError, TokenAccount, TokenError, TokenState, usable_token,
};
use sea_orm::sea_query::SimpleExpr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set, UpdateResult};
use std::sync::{Mutex, PoisonError};
use tracing::{instrument, warn};

/// The data key the secret of an account's OAuth application is read back
/// with, and the account's access and refresh tokens are sealed and opened
/// with ([`data_key`](crate::secrets)).
pub type SecretKey<'a> = Option<&'a [u8]>;

/// Which host an account is with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenHost {
    /// A row of `gitlab`.
    Gitlab,
    /// A row of `gitea`.
    Gitea,
}

impl TokenHost {
    /// The name of the host, as it is written in messages.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Gitlab => "gitlab",
            Self::Gitea => "gitea",
        }
    }

    /// How long before its expiry a token is refreshed: what Dokploy leaves
    /// itself on each host, for a clock that is not the host's.
    fn refresh_margin_secs(self) -> i64 {
        match self {
            Self::Gitlab => 60,
            Self::Gitea => 300,
        }
    }
}

/// What a column holds, when it holds something.
fn stored(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

/// Seal a token for its column under `key`, as the secret of the account's
/// OAuth application is opened in [`Row::application`]: with the key the
/// caller is given, or, where none is given, the one the process runs with
/// (`OXPLOY_DATA_KEY`). With no key configured the token is stored as it is,
/// and an empty token stays empty, so that it still reads as no token
/// (P15.S03).
///
/// # Errors
///
/// Returns the underlying [`oxploy_auth::AuthError`] when the key cannot
/// seal the value. The error holds no token.
fn seal_token(key: SecretKey<'_>, value: &str) -> Result<String, oxploy_auth::AuthError> {
    if value.is_empty() {
        return Ok(value.to_owned());
    }
    match key {
        Some(key) => {
            let ciphertext = oxploy_auth::encrypt(key, value)?;
            Ok(format!("enc:{ciphertext}"))
        }
        None => crate::secrets::encrypt_stored(value),
    }
}

/// Open a token read from its column under `key`, as [`seal_token`] seals
/// it. A token stored before those columns were sealed, in the clear, reads
/// back as it is.
///
/// # Errors
///
/// Returns the underlying [`oxploy_auth::AuthError`] when a sealed token
/// cannot be opened with `key`, or where none is given, with the process
/// key. The error holds no token.
fn open_token(key: SecretKey<'_>, value: &str) -> Result<String, oxploy_auth::AuthError> {
    key.map_or_else(
        || crate::secrets::decrypt_stored(value),
        |key| crate::secrets::decrypt_stored_with(key, value),
    )
}

/// A row of `gitlab` or of `gitea`.
#[derive(Clone)]
enum Row {
    Gitlab(Box<gitlab::Model>),
    Gitea(Box<gitea::Model>),
}

impl Row {
    async fn find(
        db: &DatabaseConnection,
        host: TokenHost,
        account_id: &str,
    ) -> Result<Option<Self>, TokenError> {
        let not_stored = || TokenError::Store { provider: host.name() };
        let row = match host {
            TokenHost::Gitlab => gitlab::Entity::find_by_id(account_id.to_owned())
                .one(db)
                .await
                .map_err(|_| not_stored())?
                .map(|row| Self::Gitlab(Box::new(row))),
            TokenHost::Gitea => gitea::Entity::find_by_id(account_id.to_owned())
                .one(db)
                .await
                .map_err(|_| not_stored())?
                .map(|row| Self::Gitea(Box::new(row))),
        };
        Ok(row)
    }

    fn git_provider_id(&self) -> &str {
        match self {
            Self::Gitlab(row) => &row.git_provider_id,
            Self::Gitea(row) => &row.git_provider_id,
        }
    }

    /// The tokens of the row, opened under `key` (P15.S03): what a use or a
    /// refresh is handed, and what the store after that refresh seals back
    /// where the host gave no new refresh token of its own — opened once, so
    /// the store seals it once and never twice.
    ///
    /// # Errors
    ///
    /// [`TokenError::Store`] when a sealed token cannot be opened.
    fn state(&self, key: SecretKey<'_>) -> Result<TokenState, TokenError> {
        let not_read = || TokenError::Store { provider: self.host().name() };
        let (access_token, refresh_token, expires_at) = match self {
            Self::Gitlab(row) => (&row.access_token, &row.refresh_token, row.expires_at),
            Self::Gitea(row) => (&row.access_token, &row.refresh_token, row.expires_at),
        };
        let open = |value: &Option<String>| -> Result<Option<String>, TokenError> {
            value.as_deref().map(|value| open_token(key, value)).transpose().map_err(|_| not_read())
        };
        Ok(TokenState {
            access_token: open(access_token)?,
            refresh_token: open(refresh_token)?,
            expires_at: expires_at.map(i64::from),
        })
    }

    /// Whether the account holds neither token, as a `PATCH` that changes its
    /// instance or its OAuth application leaves it. Asked of the columns as
    /// they stand: a sealed token is a token there too.
    fn holds_no_token(&self) -> bool {
        let (access_token, refresh_token) = match self {
            Self::Gitlab(row) => (&row.access_token, &row.refresh_token),
            Self::Gitea(row) => (&row.access_token, &row.refresh_token),
        };
        stored(access_token).is_none() && stored(refresh_token).is_none()
    }

    /// Where the host is asked for its tokens: through the internal URL
    /// when the account has one, as a clone of its repositories goes.
    fn token_url_base(&self) -> &str {
        let (internal, public) = match self {
            Self::Gitlab(row) => (&row.gitlab_internal_url, &row.gitlab_url),
            Self::Gitea(row) => (&row.gitea_internal_url, &row.gitea_url),
        };
        internal.as_deref().filter(|url| !url.is_empty()).unwrap_or(public)
    }

    /// The id and the secret of the OAuth application the tokens are bound
    /// to, the secret read back under `key`: the account routes store it
    /// encrypted (P10.S06), and a value stored before them is in the clear.
    /// `None` when the account stores no whole application.
    fn application(&self, key: SecretKey<'_>) -> Result<Option<(&str, String)>, RefreshError> {
        let (id, secret) = match self {
            Self::Gitlab(row) => (&row.application_id, &row.secret),
            Self::Gitea(row) => (&row.client_id, &row.client_secret),
        };
        let (Some(id), Some(secret)) = (stored(id), stored(secret)) else {
            return Ok(None);
        };
        let read = key.map_or_else(
            || crate::secrets::decrypt_stored(secret),
            |key| crate::secrets::decrypt_stored_with(key, secret),
        );
        let secret = read.map_err(|error| RefreshError::SecretUnreadable {
            host: self.host().name().to_owned(),
            detail: error.to_string(),
        })?;
        Ok(Some((id, secret)))
    }

    fn host(&self) -> TokenHost {
        match self {
            Self::Gitlab(_) => TokenHost::Gitlab,
            Self::Gitea(_) => TokenHost::Gitea,
        }
    }

    async fn ask(
        &self,
        application_id: &str,
        secret: &str,
        refresh_token: &str,
    ) -> Result<OAuthToken, RefreshError> {
        let base = self.token_url_base();
        match self {
            Self::Gitlab(_) => {
                oxploy_providers::GitLabClient::refresh_access_token(
                    base,
                    application_id,
                    secret,
                    refresh_token,
                )
                .await
            }
            Self::Gitea(_) => {
                oxploy_providers::GiteaClient::refresh_access_token(
                    base,
                    application_id,
                    secret,
                    refresh_token,
                )
                .await
            }
        }
    }

    /// The account's own row, whatever it names now.
    fn own_row(&self) -> SimpleExpr {
        match self {
            Self::Gitlab(row) => gitlab::Column::GitlabId.eq(&row.gitlab_id),
            Self::Gitea(row) => gitea::Column::GiteaId.eq(&row.gitea_id),
        }
    }

    /// The account's own row where it still names the instance and the OAuth
    /// application this row read, whatever tokens it holds now. These two are
    /// what a code is exchanged with, so it is where the tokens it was
    /// exchanged for are written: a `PATCH` that changes the instance or the
    /// application takes the tokens with them, so the account it leaves is
    /// none of this (GIT-045). A column that holds nothing picks out no row.
    fn still_same_instance_and_application(&self) -> SimpleExpr {
        match self {
            Self::Gitlab(row) => self
                .own_row()
                .and(gitlab::Column::GitlabUrl.eq(&row.gitlab_url))
                .and(gitlab::Column::ApplicationId.eq(row.application_id.as_deref())),
            Self::Gitea(row) => self
                .own_row()
                .and(gitea::Column::GiteaUrl.eq(&row.gitea_url))
                .and(gitea::Column::ClientId.eq(row.client_id.as_deref())),
        }
    }

    /// The account's own row where it is still what this row read: it still
    /// names the instance and the OAuth application that gave the tokens
    /// ([`Row::still_same_instance_and_application`]), and still holds the
    /// refresh token they were had for. The refresh token is the one the
    /// refresh spent, so a refresh that landed meanwhile leaves an account
    /// that is none of this too. A column that holds nothing picks out no
    /// row.
    fn still_as_read(&self) -> SimpleExpr {
        match self {
            Self::Gitlab(row) => self
                .still_same_instance_and_application()
                .and(gitlab::Column::RefreshToken.eq(row.refresh_token.as_deref())),
            Self::Gitea(row) => self
                .still_same_instance_and_application()
                .and(gitea::Column::RefreshToken.eq(row.refresh_token.as_deref())),
        }
    }

    /// Write the tokens to the rows `rows` picks out: the account's own row
    /// where it still names the instance and the application this row read,
    /// as a code is exchanged by ([`Row::still_same_instance_and_application`]),
    /// or that row where it is still what it was read as, as a refresh is
    /// stored by ([`Row::still_as_read`]). The answer says how many were
    /// written. Both tokens are sealed here, the one place they are written
    /// (P15.S03): `token` and `refresh_token` are the values in the clear —
    /// the ones of [`Row::state`] among them, opened there — so what lands
    /// is sealed exactly once.
    async fn store(
        &self,
        db: &DatabaseConnection,
        key: SecretKey<'_>,
        token: &OAuthToken,
        refresh_token: &str,
        expires_at: Option<i32>,
        rows: SimpleExpr,
    ) -> Result<UpdateResult, sea_orm::DbErr> {
        let seal = |value: &str| {
            seal_token(key, value)
                .map_err(|error| sea_orm::DbErr::Custom(format!("cannot seal a token: {error}")))
        };
        let access_token = seal(&token.access_token)?;
        let refresh_token = seal(refresh_token)?;
        match self {
            Self::Gitlab(_) => {
                gitlab::Entity::update_many()
                    .set(gitlab::ActiveModel {
                        access_token: Set(Some(access_token)),
                        refresh_token: Set(Some(refresh_token)),
                        expires_at: Set(expires_at),
                        ..Default::default()
                    })
                    .filter(rows)
                    .exec(db)
                    .await
            }
            Self::Gitea(row) => {
                gitea::Entity::update_many()
                    .set(gitea::ActiveModel {
                        access_token: Set(Some(access_token)),
                        refresh_token: Set(Some(refresh_token)),
                        expires_at: Set(expires_at),
                        scopes: Set(token.scope.clone().or_else(|| row.scopes.clone())),
                        last_authenticated_at: Set(oxploy_providers::token_refresh::now_secs()
                            .try_into()
                            .ok()
                            .or(row.last_authenticated_at)),
                        ..Default::default()
                    })
                    .filter(rows)
                    .exec(db)
                    .await
            }
        }
    }
}

/// The account a row names, for [`usable_token`].
struct StoredAccount<'a> {
    db: &'a DatabaseConnection,
    key: SecretKey<'a>,
    host: TokenHost,
    account_id: String,
    /// The row [`TokenAccount::load`] read last, with the state it answered:
    /// the one whose host and OAuth application the refresh that follows asks,
    /// and the one the store after it writes, where the account is still what
    /// it read (GIT-041).
    row_read: Mutex<Option<Row>>,
}

impl StoredAccount<'_> {
    async fn row(&self) -> Result<Row, TokenError> {
        Row::find(self.db, self.host, &self.account_id)
            .await?
            .ok_or_else(|| TokenError::NotConfigured { provider: self.host.name() })
    }

    /// The row [`TokenAccount::load`] read last.
    fn row_as_read(&self) -> Result<Row, TokenError> {
        self.row_read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| TokenError::Store { provider: self.host.name() })
    }
}

/// Why tokens that were written to no row are answered as not stored, by
/// what the account holds now that it is read again: neither token, as a
/// `PATCH` that changed the instance or the application leaves it, is
/// [`TokenError::NotConfigured`], as for a use that came after that
/// `PATCH`, and so is an account that is gone; tokens another gave are
/// [`TokenError::Store`], for the new ones could not be written beside them.
async fn not_written(db: &DatabaseConnection, host: TokenHost, account_id: &str) -> TokenError {
    let no_token = || TokenError::NotConfigured { provider: host.name() };
    match Row::find(db, host, account_id).await {
        Ok(Some(row)) if row.holds_no_token() => no_token(),
        Ok(Some(_)) => TokenError::Store { provider: host.name() },
        Ok(None) => no_token(),
        Err(error) => error,
    }
}

impl TokenAccount for StoredAccount<'_> {
    fn provider(&self) -> &'static str {
        self.host.name()
    }

    fn account(&self) -> &str {
        &self.account_id
    }

    fn refresh_margin_secs(&self) -> i64 {
        self.host.refresh_margin_secs()
    }

    async fn load(&self) -> Result<TokenState, TokenError> {
        let row = self.row().await?;
        let state = row.state(self.key)?;
        *self.row_read.lock().unwrap_or_else(PoisonError::into_inner) = Some(row);
        Ok(state)
    }

    /// The host and the OAuth application asked are those of the row the
    /// refresh token was read from: a `PATCH` that changed them meanwhile is
    /// sent nothing (GIT-041).
    async fn refresh(&self, state: &TokenState) -> Result<OAuthToken, RefreshError> {
        let no_application = || RefreshError::NoApplication { host: self.host.name().to_owned() };
        let row = self.row_as_read().map_err(|_| no_application())?;
        let Some((application_id, secret)) = row.application(self.key)? else {
            return Err(no_application());
        };
        let refresh_token = state.refresh_token.as_deref().filter(|t| !t.is_empty());
        let Some(refresh_token) = refresh_token else {
            return Err(RefreshError::NoRefreshToken);
        };
        row.ask(application_id, &secret, refresh_token).await
    }

    async fn store(&self, token: &OAuthToken, expires_at: Option<i64>) -> Result<(), TokenError> {
        let not_stored = || TokenError::Store { provider: self.host.name() };
        let row = self.row_as_read()?;
        // Opened here, so the refresh token the host gave none of is sealed
        // once by the store below, as the new access token is (P15.S03).
        let state = row.state(self.key)?;
        let refresh_token =
            token.refresh_token.as_deref().or(state.refresh_token.as_deref()).unwrap_or("");
        let expires_at = expires_at.and_then(|at| at.try_into().ok());
        let written = row
            .store(self.db, self.key, token, refresh_token, expires_at, row.still_as_read())
            .await
            .map_err(|_| not_stored())?
            .rows_affected;
        // The account is not the one the tokens were had for: a `PATCH`
        // changed its instance or its application and took its tokens
        // meanwhile, or it is gone. Nothing of the old ones is put on it, and
        // none is handed out (GIT-041).
        if written == 0 {
            warn!(
                host = self.host.name(),
                account = %self.account_id,
                "the tokens a refresh gave were not stored: the account names another instance, \
                 application or refresh token since it was read"
            );
            return Err(not_written(self.db, self.host, &self.account_id).await);
        }
        if let Err(error) = unmark_broken(self.db, row.git_provider_id()).await {
            warn!(
                host = self.host.name(),
                account = %self.account_id,
                provider = row.git_provider_id(),
                %error,
                "the tokens a refresh gave were stored, but the broken mark could not be taken \
                 off its provider: it stays for the next store to take off"
            );
        }
        Ok(())
    }

    async fn mark_broken(&self, reason: &str) -> Result<bool, TokenError> {
        let not_stored = TokenError::Store { provider: self.host.name() };
        let row = self.row().await?;
        let db = self.db;
        let id = row.git_provider_id();
        let was_broken = git_provider::Entity::find_by_id(id.to_owned())
            .one(db)
            .await
            .map_err(|_| not_stored.clone())?
            .is_some_and(|provider| provider.broken_reason.is_some());
        git_provider::Entity::update_many()
            .set(git_provider::ActiveModel {
                broken_reason: Set(Some(reason.to_owned())),
                broken_at: Set(Some(chrono::Utc::now().to_rfc3339())),
                ..Default::default()
            })
            .filter(git_provider::Column::GitProviderId.eq(id))
            .exec(db)
            .await
            .map_err(|_| not_stored)?;
        Ok(was_broken)
    }
}

/// Take the broken mark off a provider.
async fn unmark_broken(
    db: &DatabaseConnection,
    git_provider_id: &str,
) -> Result<(), sea_orm::DbErr> {
    git_provider::Entity::update_many()
        .set(git_provider::ActiveModel {
            broken_reason: Set(None),
            broken_at: Set(None),
            ..Default::default()
        })
        .filter(git_provider::Column::GitProviderId.eq(git_provider_id))
        .exec(db)
        .await
        .map(|_| ())
}

/// What went wrong exchanging a code or storing what it was exchanged for.
#[derive(Debug, thiserror::Error)]
pub enum ExchangeError {
    /// The host refused the code, could not be reached, or answered anything
    /// but a token.
    #[error("{0}")]
    Refused(#[from] RefreshError),
    /// The host exchanged the code, and the tokens it gave were written to no
    /// row: the account names another instance or another OAuth application
    /// than the row the code was exchanged with, as a `PATCH` that landed
    /// meanwhile leaves it (GIT-045), or the write itself failed. The host
    /// refused nothing. [`TokenError`] says why.
    #[error("the tokens the code was exchanged for were not stored: {0}")]
    NotStored(TokenError),
    /// The account could not be read, or has no OAuth application.
    #[error(transparent)]
    Token(#[from] TokenError),
}

/// The message that says a provider is broken.
#[must_use]
fn broken_message(name: &str, host: TokenHost, reason: &str) -> NotificationMessage {
    NotificationMessage::new(
        "Build Error",
        format!(
            "Git provider \"{name}\" is broken: {reason}. Nothing is read from {} through it \
             until it is authorized with {} again.",
            host.name(),
            host.name()
        ),
    )
    .severity(Severity::Error)
    .field("event", NotificationEvent::AppBuildError.as_str().to_owned())
    .field("provider", name.to_owned())
}

async fn provider_of(
    db: &DatabaseConnection,
    host: TokenHost,
    account_id: &str,
) -> Option<git_provider::Model> {
    let row = Row::find(db, host, account_id).await.ok().flatten()?;
    git_provider::Entity::find_by_id(row.git_provider_id().to_owned()).one(db).await.ok().flatten()
}

/// Read a token through [`usable_token`], and tell the members when the
/// failure that comes back is the one that marked the provider broken.
async fn use_token(
    db: &DatabaseConnection,
    key: SecretKey<'_>,
    host: TokenHost,
    account_id: &str,
    force: bool,
) -> Result<String, TokenError> {
    let account = StoredAccount {
        db,
        key,
        host,
        account_id: account_id.to_owned(),
        row_read: Mutex::new(None),
    };
    let result = usable_token(&account, force).await;
    if let Err(TokenError::Refresh { newly_broken: true, source, provider }) = &result {
        warn!(host = provider, account = account_id, reason = %source, "git provider marked broken");
        let message = match provider_of(db, host, account_id).await {
            Some(owner) => broken_message(&owner.name, host, &source.to_string())
                .organization(owner.organization_id),
            None => broken_message(account_id, host, &source.to_string()),
        };
        crate::notify_event(db, NotificationEvent::AppBuildError, message).await;
    }
    result
}

/// The access token to use for the account `account_id`, a row of `gitlab`
/// or of `gitea` according to `host`.
///
/// A token that is not expired, nor close to be, is the one stored. Otherwise
/// the host is asked for a new one first, one refresh at a time for the
/// account however many uses ask at once, and the new tokens are stored. The
/// host asked is the one the account named when the refresh token was read,
/// and the tokens are stored only where the account still names that host and
/// that OAuth application, so that one changed meanwhile by a `PATCH` is left
/// without them and is sent nothing of the old ones (GIT-041). When the host
/// gives none the provider is marked broken and the members are told once.
///
/// `key` is the data key the secret of the account's OAuth application is
/// read back with, and its access and refresh tokens are sealed and opened
/// with; [`None`] uses the one the process runs with for both.
///
/// Where the broken mark cannot be taken off the provider once the tokens
/// are stored, the refresh is answered all the same, the failure is logged,
/// and the mark stays for the next store to take off (GIT-066).
///
/// # Errors
///
/// [`TokenError::NotConfigured`] when the account holds no token at all,
/// [`TokenError::Refresh`] when the token expired and was not renewed, and
/// [`TokenError::Store`] when the account could not be read or written. A
/// refresh whose tokens are written to no row, because the account was
/// changed meanwhile (GIT-041), answers what a use coming after the change
/// does: [`TokenError::NotConfigured`] where the account holds neither token,
/// and [`TokenError::Store`] where it holds tokens another gave.
#[instrument(skip_all, fields(host = host.name()))]
pub async fn access_token(
    db: &DatabaseConnection,
    key: SecretKey<'_>,
    host: TokenHost,
    account_id: &str,
) -> Result<String, TokenError> {
    use_token(db, key, host, account_id, false).await
}

/// Ask the host for new tokens for the account `account_id` now: the
/// refresh asked for by hand.
///
/// The tokens are renewed whatever the expiry of the one stored. The refresh
/// waits for one already on its way, and marks the provider broken and tells
/// the members when the host gives none. Where the tokens are stored and only
/// the broken mark cannot be taken off the provider, the refresh is answered
/// as stored all the same (GIT-066). `key` is as for [`access_token`].
///
/// # Errors
///
/// The same as [`access_token`].
#[instrument(skip_all, fields(host = host.name()))]
pub async fn refresh_now(
    db: &DatabaseConnection,
    key: SecretKey<'_>,
    host: TokenHost,
    account_id: &str,
) -> Result<(), TokenError> {
    use_token(db, key, host, account_id, true).await.map(|_| ())
}

/// Exchange a code for the tokens of an account and store them.
///
/// `code` is the code a host gave a member, for the account `account_id`.
/// The host asked and the OAuth application asked are those of the account's
/// row as it is read, and the tokens are stored only where the account still
/// names that instance and that application, as the store of a refresh does
/// (GIT-041): a `PATCH /{host}/{id}/account` that changed the instance or the
/// application while the code was being exchanged, and took the tokens, is
/// left without them, and is answered that they were not stored (GIT-045).
/// The refresh token is no part of what the account must still name, for a
/// code is exchanged for neither: a refresh that lands meanwhile leaves the
/// account naming the same two, and the exchanged tokens are stored over the
/// refreshed ones.
///
/// `key` is the data key the secret of the account's OAuth application is
/// read back with, and its access and refresh tokens are sealed and opened
/// with; [`None`] uses the one the process runs with for both.
///
/// Where the broken mark cannot be taken off the provider once the tokens
/// are stored, the exchange is answered all the same, the failure is logged,
/// and the mark stays for the next store to take off (GIT-062).
///
/// # Errors
///
/// [`ExchangeError::Refused`] when the host refused the code, or the secret
/// of its OAuth application cannot be read back; [`ExchangeError::Token`]
/// when the account has no OAuth application or could not be read; and
/// [`ExchangeError::NotStored`] when the host exchanged the code and its
/// tokens were written to no row. That last is what a `PATCH` that changed
/// the account meanwhile comes to (GIT-045), and it answers
/// [`TokenError::NotConfigured`] where the account then holds neither
/// token, and [`TokenError::Store`] where it holds tokens another gave or
/// the write itself failed.
#[instrument(skip_all, fields(host = host.name()))]
pub async fn exchange_code(
    db: &DatabaseConnection,
    key: SecretKey<'_>,
    host: TokenHost,
    account_id: &str,
    code: &str,
    redirect_uri: &str,
) -> Result<(), ExchangeError> {
    let not_stored = || TokenError::Store { provider: host.name() };
    let no_account = || TokenError::NotConfigured { provider: host.name() };
    let row = Row::find(db, host, account_id).await?.ok_or_else(no_account)?;
    let Some((application_id, secret)) = row.application(key)? else {
        return Err(no_account().into());
    };
    let base = row.token_url_base().to_owned();
    let token = match host {
        TokenHost::Gitlab => {
            oxploy_providers::GitLabClient::exchange_code(
                &base,
                application_id,
                &secret,
                code,
                redirect_uri,
            )
            .await
        }
        TokenHost::Gitea => {
            oxploy_providers::GiteaClient::exchange_code(
                &base,
                application_id,
                &secret,
                code,
                redirect_uri,
            )
            .await
        }
    }?;
    let expires_at = token
        .expires_in
        .map(|secs| oxploy_providers::token_refresh::now_secs().saturating_add(secs));
    // Opened here, so a refresh token kept from before is sealed once by
    // the store below, as the exchanged tokens are (P15.S03).
    let state = row.state(key)?;
    let refresh_token =
        token.refresh_token.as_deref().or(state.refresh_token.as_deref()).unwrap_or("");
    let written = row
        .store(
            db,
            key,
            &token,
            refresh_token,
            expires_at.and_then(|at| at.try_into().ok()),
            row.still_same_instance_and_application(),
        )
        .await
        .map_err(|_| ExchangeError::NotStored(not_stored()))?
        .rows_affected;
    // The account names another instance or another application than the
    // code was exchanged with: a `PATCH` changed them and took its tokens
    // meanwhile, or it is gone. Nothing of the old ones is put on it, and the
    // caller is answered that they were not stored (GIT-045).
    if written == 0 {
        warn!(
            host = host.name(),
            account = account_id,
            "the tokens a code was exchanged for were not stored: the account names another \
             instance or application since it was read"
        );
        return Err(ExchangeError::NotStored(not_written(db, host, account_id).await));
    }
    if let Err(error) = unmark_broken(db, row.git_provider_id()).await {
        warn!(
            host = host.name(),
            account = account_id,
            provider = row.git_provider_id(),
            %error,
            "the tokens a code was exchanged for were stored, but the broken mark could not be \
             taken off its provider: it stays for the next store to take off"
        );
    }
    Ok(())
}

/// The account whose stored refresh token is `refresh_token`, when there is
/// one: the account a refresh asked for by hand is for. `key` is as for
/// [`access_token`].
///
/// The stored tokens are sealed (P15.S03), so no column value equals the
/// token sent: each account's refresh token is opened under `key` and
/// compared in the clear, a token stored before the sealing included. The
/// accounts of a host are few, as [`oauth_accounts`] already reads them all.
///
/// # Errors
///
/// [`TokenError::Store`] when the accounts could not be read, or a sealed
/// refresh token cannot be opened.
#[instrument(skip_all, fields(host = host.name()))]
pub async fn account_of_refresh_token(
    db: &DatabaseConnection,
    key: SecretKey<'_>,
    host: TokenHost,
    refresh_token: &str,
) -> Result<Option<String>, TokenError> {
    let not_stored = TokenError::Store { provider: host.name() };
    let accounts: Vec<(String, Option<String>)> = match host {
        TokenHost::Gitlab => gitlab::Entity::find()
            .all(db)
            .await
            .map_err(|_| not_stored.clone())?
            .into_iter()
            .map(|row| (row.gitlab_id, row.refresh_token))
            .collect(),
        TokenHost::Gitea => gitea::Entity::find()
            .all(db)
            .await
            .map_err(|_| not_stored.clone())?
            .into_iter()
            .map(|row| (row.gitea_id, row.refresh_token))
            .collect(),
    };
    for (account_id, stored_token) in accounts {
        let Some(stored_token) = stored(&stored_token) else {
            continue;
        };
        let opened = open_token(key, stored_token).map_err(|_| not_stored.clone())?;
        if opened == refresh_token {
            return Ok(Some(account_id));
        }
    }
    Ok(None)
}

/// The accounts of a host that have an OAuth application: an application id
/// and a secret stored. A code can be exchanged with these and no others.
///
/// # Errors
///
/// [`TokenError::Store`] when the accounts could not be read.
#[instrument(skip_all, fields(host = host.name()))]
pub async fn oauth_accounts(
    db: &DatabaseConnection,
    host: TokenHost,
) -> Result<Vec<String>, TokenError> {
    let not_stored = TokenError::Store { provider: host.name() };
    let whole = |id: &Option<String>, secret: &Option<String>| {
        id.as_deref()
            .zip(secret.as_deref())
            .is_some_and(|(id, secret)| !id.is_empty() && !secret.is_empty())
    };
    let ids = match host {
        TokenHost::Gitlab => gitlab::Entity::find()
            .all(db)
            .await
            .map_err(|_| not_stored)?
            .into_iter()
            .filter(|row| whole(&row.application_id, &row.secret))
            .map(|row| row.gitlab_id)
            .collect(),
        TokenHost::Gitea => gitea::Entity::find()
            .all(db)
            .await
            .map_err(|_| not_stored)?
            .into_iter()
            .filter(|row| whole(&row.client_id, &row.client_secret))
            .map(|row| row.gitea_id)
            .collect(),
    };
    Ok(ids)
}

/// The personal access token of the Azure DevOps account `account`, read back
/// under `key`, or `None` when it stores none.
///
/// # Errors
///
/// [`CloneCredentialError::Unreadable`] when the stored token cannot be read
/// back.
pub fn azure_token(
    key: SecretKey<'_>,
    account: &azure_devops::Model,
) -> Result<Option<String>, CloneCredentialError> {
    let Some(value) = account.token.as_deref().filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    key.map_or_else(
        || crate::secrets::decrypt_stored(value),
        |key| crate::secrets::decrypt_stored_with(key, value),
    )
    .map(Some)
    .map_err(|error| CloneCredentialError::Unreadable {
        field: "Azure DevOps token",
        detail: error.to_string(),
    })
}

/// Why the credentials of a Bitbucket account could not be read.
#[derive(Debug, thiserror::Error)]
pub enum CloneCredentialError {
    /// A credential is stored encrypted and cannot be read back: the process
    /// has no data key, or another one than stored it. The detail says which,
    /// and holds no credential.
    #[error("the {field} of the account cannot be read: {detail}")]
    Unreadable {
        /// Which credential of the account.
        field: &'static str,
        /// Why it could not be read back.
        detail: String,
    },
}

/// The username and the secret a clone reads a repository of the Bitbucket
/// account `account` with, or `None` when the account stores neither whole.
///
/// `x-bitbucket-api-token-auth` with its API token, where one is stored, and
/// else the Bitbucket username, or `owner` when the account stores none, with
/// its app password (GIT-025, GIT-012). With `None` the clone goes without.
///
/// Both are read back under `key`, as for GitLab and Gitea: the account routes
/// store them encrypted (P10.S06), and an account stored before them holds
/// them in the clear, which reads back as it is. Nothing is refreshed, since
/// neither of them expires.
///
/// # Errors
///
/// [`CloneCredentialError::Unreadable`] when a stored credential cannot be
/// read back.
pub fn bitbucket_clone_credentials(
    key: SecretKey<'_>,
    account: &bitbucket::Model,
    owner: Option<&str>,
) -> Result<Option<(String, String)>, CloneCredentialError> {
    let stored = |value: &Option<String>| {
        value.as_deref().filter(|value| !value.is_empty()).map(str::to_owned)
    };
    let read = |field: &'static str,
                value: &Option<String>|
     -> Result<Option<String>, CloneCredentialError> {
        let Some(value) = stored(value) else {
            return Ok(None);
        };
        key.map_or_else(
            || crate::secrets::decrypt_stored(&value),
            |key| crate::secrets::decrypt_stored_with(key, &value),
        )
        .map(Some)
        .map_err(|error| CloneCredentialError::Unreadable { field, detail: error.to_string() })
    };
    if let Some(token) = read("API token", &account.api_token)? {
        return Ok(Some((oxploy_providers::CLONE_TOKEN_USER.to_owned(), token)));
    }
    let Some(password) = read("app password", &account.app_password)? else {
        return Ok(None);
    };
    let Some(username) = stored(&account.bitbucket_username)
        .or_else(|| owner.filter(|o| !o.is_empty()).map(str::to_owned))
    else {
        return Ok(None);
    };
    Ok(Some((username, password)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use oxploy_infra::db::entities::{gitea, gitlab};
    use sea_orm::{ActiveModelTrait, EntityTrait, Set};
    use std::sync::{Arc, Mutex as StdMutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn start_fake_token_host(
        hold: Option<Arc<tokio::sync::Notify>>,
        access_token: &'static str,
        refresh_token: &'static str,
    ) -> (String, Arc<StdMutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
        let server_seen = Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                let seen = Arc::clone(&server_seen);
                let hold = hold.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    loop {
                        let Ok(n) = stream.read(&mut chunk).await else { return };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        let Some(header_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                            continue;
                        };
                        let headers = String::from_utf8_lossy(&buf[..header_end]).to_lowercase();
                        let len = headers
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if buf.len() >= header_end + 4 + len {
                            break;
                        }
                    }
                    seen.lock().unwrap().push(String::from_utf8_lossy(&buf).into_owned());
                    if let Some(hold) = hold {
                        hold.notified().await;
                    }
                    let body = format!(
                        "{{\"access_token\":\"{access_token}\",\"refresh_token\":\"{refresh_token}\",\"expires_in\":7200,\"token_type\":\"Bearer\"}}"
                    );
                    let response = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.flush().await;
                });
            }
        });
        (format!("http://127.0.0.1:{port}"), seen)
    }

    async fn seed_provider(db: &sea_orm::DatabaseConnection, provider_id: &str) {
        use oxploy_infra::db::entities::{git_provider, organization, user};
        let now = chrono::Utc::now().naive_utc();
        user::ActiveModel {
            id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            first_name: Set("Test".to_owned()),
            last_name: Set("Tokens".to_owned()),
            is_registered: Set(true),
            expiration_date: Set("2099-12-31".to_owned()),
            created_at_text: Set(now.to_string()),
            created_at_ts: Set(now),
            two_factor_enabled: Set(None),
            email: Set("tokens@jobs.test".to_owned()),
            email_verified: Set(true),
            image: Set(None),
            banned: Set(None),
            ban_expires: Set(None),
            ban_reason: Set(None),
            updated_at: Set(now),
            role: Set("admin".to_owned()),
            enable_paid_features: Set(false),
            allow_impersonation: Set(false),
            enable_enterprise_features: Set(false),
            license_key: Set(None),
            is_valid_enterprise_license: Set(false),
            stripe_customer_id: Set(None),
            stripe_subscription_id: Set(None),
            servers_quantity: Set(0),
            send_invoice_notifications: Set(false),
            is_enterprise_cloud: Set(false),
            bookmarked_templates: Set(None),
            onboarding_completed_at: Set(None),
            force_password_reset: Set(false),
        }
        .insert(db)
        .await
        .unwrap();
        organization::ActiveModel {
            id: Set("org-tokens".to_owned()),
            name: Set("Tokens Org".to_owned()),
            slug: Set(None),
            logo: Set(None),
            created_at: Set(now),
            metadata: Set(None),
            owner_id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            default_role: Set(None),
        }
        .insert(db)
        .await
        .unwrap();
        git_provider::ActiveModel {
            git_provider_id: Set(provider_id.to_owned()),
            name: Set(provider_id.to_owned()),
            provider_type: Set(oxploy_infra::db::entities::enums::GitProviderType::Gitlab),
            created_at: Set(now.format("%Y-%m-%dT%H:%M:%SZ").to_string()),
            organization_id: Set("org-tokens".to_owned()),
            user_id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            shared_with_organization: Set(false),
            broken_reason: Set(None),
            broken_at: Set(None),
        }
        .insert(db)
        .await
        .unwrap();
    }

    async fn wait_seen(seen: &Arc<StdMutex<Vec<String>>>) {
        for _ in 0..400 {
            if !seen.lock().unwrap().is_empty() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(!seen.lock().unwrap().is_empty(), "fake token host was never asked");
    }

    /// P10.S25 (GIT-041): a refresh answered after the account's instance
    /// changed (and its tokens were taken) writes nothing and hands out no
    /// token; a PATCH of the secret alone leaves the refreshed tokens
    /// stored.
    #[tokio::test]
    async fn refresh_kept_with_instance() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }

        let db = oxploy_test_support::db::create_test_db().await;
        seed_provider(&db, "gp-s25").await;
        let past: i32 = (chrono::Utc::now().timestamp() - 3600).try_into().unwrap();

        let hold = Arc::new(tokio::sync::Notify::new());
        let (old_base, old_seen) =
            start_fake_token_host(Some(Arc::clone(&hold)), "gl-new-access", "gl-new-refresh").await;
        let (new_base, new_seen) = start_fake_token_host(None, "gl-other", "gl-other-r").await;
        gitlab::ActiveModel {
            gitlab_id: Set("gl-s25".to_owned()),
            gitlab_url: Set(old_base.clone()),
            gitlab_internal_url: Set(None),
            application_id: Set(Some("app-s25".to_owned())),
            redirect_uri: Set(None),
            secret: Set(Some("app-secret-s25".to_owned())),
            access_token: Set(Some("gl-old-access".to_owned())),
            refresh_token: Set(Some("rt-s25-1".to_owned())),
            group_name: Set(None),
            expires_at: Set(Some(past)),
            git_provider_id: Set("gp-s25".to_owned()),
        }
        .insert(&db)
        .await
        .unwrap();

        let db_task = db.clone();
        let refreshing =
            tokio::spawn(
                async move { access_token(&db_task, None, TokenHost::Gitlab, "gl-s25").await },
            );
        wait_seen(&old_seen).await;

        // The instance changes (and tokens are taken) while the old
        // instance is being asked.
        let row = gitlab::Entity::find_by_id("gl-s25").one(&db).await.unwrap().unwrap();
        let mut active: gitlab::ActiveModel = row.into();
        active.gitlab_url = Set(new_base.clone());
        active.access_token = Set(None);
        active.refresh_token = Set(None);
        active.update(&db).await.unwrap();
        hold.notify_one();

        let result = refreshing.await.unwrap();
        assert!(
            matches!(result, Err(TokenError::NotConfigured { .. })),
            "refresh after instance change answered {result:?}"
        );
        let row = gitlab::Entity::find_by_id("gl-s25").one(&db).await.unwrap().unwrap();
        assert_eq!(row.access_token, None, "refreshed token stored on the new instance");
        assert_eq!(row.refresh_token, None);
        assert_eq!(row.gitlab_url, new_base);
        assert!(new_seen.lock().unwrap().is_empty(), "new instance was asked");

        // Secret-only change while a refresh is on its way keeps the tokens.
        let hold2 = Arc::new(tokio::sync::Notify::new());
        let (base2, seen2) =
            start_fake_token_host(Some(Arc::clone(&hold2)), "gl-b-access", "gl-b-refresh").await;
        gitlab::ActiveModel {
            gitlab_id: Set("gl-s25b".to_owned()),
            gitlab_url: Set(base2),
            gitlab_internal_url: Set(None),
            application_id: Set(Some("app-s25".to_owned())),
            redirect_uri: Set(None),
            secret: Set(Some("app-secret-s25".to_owned())),
            access_token: Set(Some("gl-b-old".to_owned())),
            refresh_token: Set(Some("rt-s25-b".to_owned())),
            group_name: Set(None),
            expires_at: Set(Some(past)),
            git_provider_id: Set("gp-s25".to_owned()),
        }
        .insert(&db)
        .await
        .unwrap();
        let db_task = db.clone();
        let refreshing = tokio::spawn(async move {
            access_token(&db_task, None, TokenHost::Gitlab, "gl-s25b").await
        });
        wait_seen(&seen2).await;
        let row = gitlab::Entity::find_by_id("gl-s25b").one(&db).await.unwrap().unwrap();
        let mut active: gitlab::ActiveModel = row.into();
        active.secret = Set(Some("app-secret-rotated".to_owned()));
        active.update(&db).await.unwrap();
        hold2.notify_one();

        let token = refreshing.await.unwrap().unwrap();
        assert_eq!(token, "gl-b-access");
        let again = access_token(&db, None, TokenHost::Gitlab, "gl-s25b").await.unwrap();
        assert_eq!(again, "gl-b-access");
        assert_eq!(seen2.lock().unwrap().len(), 1, "stored token was refreshed again");
    }

    /// P10.S29 (GIT-045): a code exchanged with an account whose instance
    /// or OAuth application changed while the code was on its way is not
    /// stored; a secret-only change keeps the exchanged tokens; a Gitea
    /// account is kept the same way.
    #[tokio::test]
    async fn exchange_kept_with_instance() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }

        let db = oxploy_test_support::db::create_test_db().await;
        seed_provider(&db, "gp-s29").await;

        let hold = Arc::new(tokio::sync::Notify::new());
        let (old_base, old_seen) =
            start_fake_token_host(Some(Arc::clone(&hold)), "gl-ex-access", "gl-ex-refresh").await;
        let (new_base, new_seen) = start_fake_token_host(None, "gl-other", "gl-other-r").await;
        gitlab::ActiveModel {
            gitlab_id: Set("gl-s29".to_owned()),
            gitlab_url: Set(old_base.clone()),
            gitlab_internal_url: Set(None),
            application_id: Set(Some("app-s29".to_owned())),
            redirect_uri: Set(None),
            secret: Set(Some("app-secret-s29".to_owned())),
            access_token: Set(None),
            refresh_token: Set(None),
            group_name: Set(None),
            expires_at: Set(None),
            git_provider_id: Set("gp-s29".to_owned()),
        }
        .insert(&db)
        .await
        .unwrap();

        let db_task = db.clone();
        let exchanging = tokio::spawn(async move {
            exchange_code(
                &db_task,
                None,
                TokenHost::Gitlab,
                "gl-s29",
                "code-s29",
                "https://example.com/cb",
            )
            .await
        });
        wait_seen(&old_seen).await;
        let row = gitlab::Entity::find_by_id("gl-s29").one(&db).await.unwrap().unwrap();
        let mut active: gitlab::ActiveModel = row.into();
        active.gitlab_url = Set(new_base.clone());
        active.update(&db).await.unwrap();
        hold.notify_one();

        let result = exchanging.await.unwrap();
        assert!(
            matches!(result, Err(ExchangeError::NotStored(TokenError::NotConfigured { .. }))),
            "exchange after instance change answered {result:?}"
        );
        let row = gitlab::Entity::find_by_id("gl-s29").one(&db).await.unwrap().unwrap();
        assert_eq!(row.access_token, None, "exchanged token stored on the new instance");
        assert!(new_seen.lock().unwrap().is_empty(), "new instance was asked");

        // Secret-only change while the code is on its way: stored.
        let hold2 = Arc::new(tokio::sync::Notify::new());
        let (base2, seen2) =
            start_fake_token_host(Some(Arc::clone(&hold2)), "gl-ex2-access", "gl-ex2-refresh")
                .await;
        gitlab::ActiveModel {
            gitlab_id: Set("gl-s29b".to_owned()),
            gitlab_url: Set(base2),
            gitlab_internal_url: Set(None),
            application_id: Set(Some("app-s29".to_owned())),
            redirect_uri: Set(None),
            secret: Set(Some("app-secret-s29".to_owned())),
            access_token: Set(None),
            refresh_token: Set(None),
            group_name: Set(None),
            expires_at: Set(None),
            git_provider_id: Set("gp-s29".to_owned()),
        }
        .insert(&db)
        .await
        .unwrap();
        let db_task = db.clone();
        let exchanging = tokio::spawn(async move {
            exchange_code(
                &db_task,
                None,
                TokenHost::Gitlab,
                "gl-s29b",
                "code-s29b",
                "https://example.com/cb",
            )
            .await
        });
        wait_seen(&seen2).await;
        let row = gitlab::Entity::find_by_id("gl-s29b").one(&db).await.unwrap().unwrap();
        let mut active: gitlab::ActiveModel = row.into();
        active.secret = Set(Some("app-secret-rotated".to_owned()));
        active.update(&db).await.unwrap();
        hold2.notify_one();
        exchanging.await.unwrap().unwrap();
        let token = access_token(&db, None, TokenHost::Gitlab, "gl-s29b").await.unwrap();
        assert_eq!(token, "gl-ex2-access");

        // Gitea kept the same way.
        let hold3 = Arc::new(tokio::sync::Notify::new());
        let (gt_old, gt_seen) =
            start_fake_token_host(Some(Arc::clone(&hold3)), "gt-ex-access", "gt-ex-refresh").await;
        gitea::ActiveModel {
            gitea_id: Set("gt-s29".to_owned()),
            gitea_url: Set(gt_old),
            gitea_internal_url: Set(None),
            redirect_uri: Set(None),
            client_id: Set(Some("cid-s29".to_owned())),
            client_secret: Set(Some("gt-secret-s29".to_owned())),
            git_provider_id: Set("gp-s29".to_owned()),
            access_token: Set(None),
            refresh_token: Set(None),
            expires_at: Set(None),
            scopes: Set(None),
            last_authenticated_at: Set(None),
        }
        .insert(&db)
        .await
        .unwrap();
        let db_task = db.clone();
        let exchanging = tokio::spawn(async move {
            exchange_code(
                &db_task,
                None,
                TokenHost::Gitea,
                "gt-s29",
                "code-gt29",
                "https://example.com/cb",
            )
            .await
        });
        wait_seen(&gt_seen).await;
        let row = gitea::Entity::find_by_id("gt-s29").one(&db).await.unwrap().unwrap();
        let mut active: gitea::ActiveModel = row.into();
        active.gitea_url = Set(new_base.clone());
        active.update(&db).await.unwrap();
        hold3.notify_one();
        let result = exchanging.await.unwrap();
        assert!(
            matches!(result, Err(ExchangeError::NotStored(TokenError::NotConfigured { .. }))),
            "gitea exchange after instance change answered {result:?}"
        );
    }
}
