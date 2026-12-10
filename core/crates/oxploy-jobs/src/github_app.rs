//! Keeps what GitHub says a GitHub App may do up to date (P10.S02, GIT-016).
//!
//! The scheduler runs [`run_pass`] every few hours. For each GitHub account
//! that is for an App it asks GitHub, as the App itself, what the App may do
//! ([`read_of`], `GET /app`) and writes the answer to the account
//! ([`write_reading`]) with the permissions Oxploy needs that the App lacks.
//! A reading that fails writes why it failed and leaves what the last one
//! read, so an account never looks up to date because nothing was written.

use oxploy_infra::db::entities::github;
use oxploy_providers::github_app::{self, AppPermissions};
use sea_orm::{DatabaseConnection, EntityTrait, Set, Unchanged};
use tracing::{info, instrument, warn};

/// How often the pass runs: at half past every six hours, when little else
/// is scheduled. A reading is also taken when an App is installed.
pub const SYNC_CRON: &str = "0 30 */6 * * *";

/// How much of a refusal is kept on the account.
const ERROR_MAX_CHARS: usize = 500;

/// Read the permissions of every GitHub App that has an account and write
/// them to it. An account that cannot be read is logged and left for the
/// next pass; the others are still synced.
#[instrument(skip_all)]
pub async fn run_pass(db: &DatabaseConnection) {
    let accounts = match github::Entity::find().all(db).await {
        Ok(accounts) => accounts,
        Err(error) => {
            warn!(error = %error, "the GitHub accounts could not be read; permissions not synced");
            return;
        }
    };
    let mut synced = 0usize;
    for account in &accounts {
        if account.github_app_id.is_none() {
            continue;
        }
        let read = match private_key_of(account) {
            Ok(key) => read_of(account, &key).await,
            Err(reason) => Err(reason),
        };
        match write_reading(db, account, read).await {
            Ok(missing) => {
                synced += 1;
                info!(
                    github_id = %account.github_id,
                    missing = missing.join(", "),
                    "GitHub App permissions synced"
                );
            }
            Err(reason) => {
                warn!(github_id = %account.github_id, reason = %reason, "GitHub App permissions not synced");
            }
        }
    }
    info!(accounts = accounts.len(), synced, "GitHub App permissions pass done");
}

/// The private key of an account's App, read back from under the data key
/// of the worker (`OXPLOY_DATA_KEY`).
fn private_key_of(account: &github::Model) -> Result<String, String> {
    account
        .github_private_key
        .as_deref()
        .filter(|stored| !stored.is_empty())
        .ok_or_else(|| "the account has no private key for its GitHub App".to_owned())
        .and_then(|stored| {
            crate::secrets::decrypt_stored(stored).map_err(|error| error.to_string())
        })
}

/// Ask GitHub what the App of an account may do, as the App itself.
///
/// `private_key` is the App's private key, read back from wherever the
/// account keeps it.
#[instrument(skip_all, fields(github_id = account.github_id))]
pub async fn read_of(account: &github::Model, private_key: &str) -> Result<AppPermissions, String> {
    let Some(app_id) = account.github_app_id else {
        return Err("the account has no GitHub App".to_owned());
    };
    let api_base = github_app::api_base_of(&account.github_url);
    github_app::app_permissions(api_base, i64::from(app_id), private_key)
        .await
        .map_err(|error| error.to_string())
}

/// Write a reading of what one GitHub App may do to its account.
///
/// `db` is the connection, or the transaction that holds the row of the
/// provider (GIT-036).
///
/// `read` is what GitHub answered, or why it did not answer. A reading that
/// succeeded writes what the App may do, the permissions Oxploy needs that it
/// lacks, and when it was taken. One that failed writes only why, and leaves
/// what the reading before wrote. Returns the permissions Oxploy needs that
/// the App lacked, or why nothing could be written.
#[instrument(skip_all, fields(github_id = account.github_id))]
pub async fn write_reading(
    db: &(impl sea_orm::ConnectionTrait + Send),
    account: &github::Model,
    read: Result<AppPermissions, String>,
) -> Result<Vec<String>, String> {
    let mut active = github::ActiveModel {
        github_id: Unchanged(account.github_id.clone()),
        ..Default::default()
    };
    let missing = match read {
        Ok(read) => {
            let missing = read.missing();
            active.github_app_permissions = Set(Some(to_json(&read.permissions)));
            active.github_app_events = Set(Some(to_json(&read.events)));
            active.github_missing_permissions = Set(Some(to_json(&missing)));
            active.github_permissions_synced_at = Set(Some(chrono::Utc::now().to_rfc3339()));
            active.github_permissions_sync_error = Set(None);
            Ok(missing)
        }
        Err(reason) => {
            let reason: String = reason.chars().take(ERROR_MAX_CHARS).collect();
            active.github_permissions_sync_error = Set(Some(reason.clone()));
            Err(reason)
        }
    };
    if let Err(error) = sea_orm::ActiveModelTrait::update(active, db).await {
        return Err(format!("the permissions could not be written: {error}"));
    }
    missing
}

/// Write a value as the JSON text an account keeps it as.
fn to_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}
