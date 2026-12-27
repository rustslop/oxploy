//! API token expiration warning job (IAM-013, NTF-017; P14.S04).
//!
//! Periodically scans enabled API keys expiring within 7 days that have not
//! yet received a warning notification. Tokens with a total lifetime of 7 days
//! or less are warned 24 hours before expiry so short-lived keys are not
//! warned immediately after creation. Each token is warned at most once per
//! expiry window via an atomic `expiration_warning_sent_at` update.

use chrono::{Duration, NaiveDateTime, Utc};
use oxploy_infra::db::entities::{api_key, member, user};
use oxploy_notifications::NotificationEvent;
use oxploy_notifications::fanout::api_token_expiring_message;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder,
};
use serde::Serialize;
use tracing::{info, instrument};

use crate::JobError;

/// Lead time in days before an API token expires at which a warning is sent.
pub const TOKEN_EXPIRY_WARNING_DAYS: i64 = 7;

/// Lead time in hours for short-lived tokens whose total lifetime is at most
/// [`TOKEN_EXPIRY_WARNING_DAYS`] days.
pub const SHORT_LIVED_WARNING_HOURS: i64 = 24;

/// Hourly 6-field cron schedule for the API token expiry warning sweep.
pub const TOKEN_EXPIRY_CHECK_CRON: &str = "0 0 * * * *";

async fn organization_of_key_owner(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<Option<String>, DbErr> {
    Ok(member::Entity::find()
        .filter(member::Column::UserId.eq(user_id))
        .order_by_desc(member::Column::IsDefault)
        .order_by_asc(member::Column::CreatedAt)
        .one(db)
        .await?
        .map(|membership| membership.organization_id))
}

/// Summary of one API token expiration warning sweep.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TokenExpiryReport {
    /// Enabled non-expired tokens inside the 7-day window inspected.
    pub checked: usize,
    /// Tokens whose warning was due at the check timestamp.
    pub due: usize,
    /// Warnings actually dispatched (claimed atomically in the database).
    pub warned: usize,
}

/// Returns `true` when an API token created at `created_at` and expiring at
/// `expires_at` should emit an expiration warning at `now`.
///
/// - Already-expired tokens (`expires_at <= now`) are not due.
/// - Tokens expiring more than [`TOKEN_EXPIRY_WARNING_DAYS`] days out are not due.
/// - Tokens living longer than 7 days warn 7 days before expiry.
/// - Tokens living 7 days or less warn [`SHORT_LIVED_WARNING_HOURS`] hours
///   before expiry so they are not warned right after creation.
#[must_use]
pub fn is_expiration_warning_due(
    created_at: NaiveDateTime,
    expires_at: NaiveDateTime,
    now: NaiveDateTime,
) -> bool {
    if expires_at <= now {
        return false;
    }
    let warning_window = Duration::days(TOKEN_EXPIRY_WARNING_DAYS);
    if expires_at > now + warning_window {
        return false;
    }
    if expires_at - created_at > warning_window {
        return true;
    }
    expires_at <= now + Duration::hours(SHORT_LIVED_WARNING_HOURS)
}

/// Scan API tokens expiring soon and dispatch
/// [`NotificationEvent::ApiTokenExpiring`] warnings using the current UTC time.
///
/// # Errors
///
/// Returns [`JobError::Database`] if querying or updating `apikey` fails.
#[instrument(skip(db))]
pub async fn check_api_token_expiry(
    db: &DatabaseConnection,
) -> Result<TokenExpiryReport, JobError> {
    check_api_token_expiry_at(db, Utc::now().naive_utc()).await
}

/// Scan API tokens expiring soon relative to `now` and dispatch
/// [`NotificationEvent::ApiTokenExpiring`] warnings.
///
/// # Errors
///
/// Returns [`JobError::Database`] if querying or updating `apikey` fails.
#[instrument(skip(db))]
pub async fn check_api_token_expiry_at(
    db: &DatabaseConnection,
    now: NaiveDateTime,
) -> Result<TokenExpiryReport, JobError> {
    let horizon = now + Duration::days(TOKEN_EXPIRY_WARNING_DAYS);

    let candidates = api_key::Entity::find()
        .filter(
            Condition::any()
                .add(api_key::Column::Enabled.is_null())
                .add(api_key::Column::Enabled.eq(true)),
        )
        .filter(api_key::Column::ExpiresAt.is_not_null())
        .filter(api_key::Column::ExpiresAt.gt(now))
        .filter(api_key::Column::ExpiresAt.lte(horizon))
        .filter(api_key::Column::ExpirationWarningSentAt.is_null())
        .all(db)
        .await?;

    let mut report = TokenExpiryReport::default();

    for token in candidates {
        let Some(expires_at) = token.expires_at else {
            continue;
        };
        report.checked += 1;

        if !is_expiration_warning_due(token.created_at, expires_at, now) {
            continue;
        }

        // Skip orphaned tokens whose owner has been deleted.
        let owner_exists = user::Entity::find_by_id(&token.reference_id).one(db).await?.is_some();
        if !owner_exists {
            continue;
        }

        report.due += 1;

        // Atomically claim the warning slot so concurrent runs never send
        // duplicate notifications for the same token.
        let claimed = api_key::Entity::update_many()
            .col_expr(api_key::Column::ExpirationWarningSentAt, Expr::value(Some(now)))
            .filter(api_key::Column::Id.eq(&token.id))
            .filter(api_key::Column::ExpirationWarningSentAt.is_null())
            .exec(db)
            .await?;

        if claimed.rows_affected != 1 {
            continue;
        }

        let token_label = token
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .or(token.prefix.as_deref())
            .unwrap_or(&token.id);
        let expires_rfc3339 = expires_at.and_utc().to_rfc3339();
        let remaining_secs = (expires_at - now).num_seconds().max(0);
        let days_left = u32::try_from(remaining_secs / 86_400).unwrap_or(u32::MAX);

        let message = api_token_expiring_message(token_label, &expires_rfc3339, days_left);
        let message = match organization_of_key_owner(db, &token.reference_id).await? {
            Some(organization_id) => message.organization(organization_id),
            None => message,
        };
        crate::notify_event(db, NotificationEvent::ApiTokenExpiring, message).await;
        report.warned += 1;
    }

    if report.warned > 0 {
        info!(
            checked = report.checked,
            due = report.due,
            warned = report.warned,
            "dispatched API token expiration warnings"
        );
    }

    Ok(report)
}
