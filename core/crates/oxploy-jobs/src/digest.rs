//! Weekly notification digest scheduled job (NTF-030; P13.S04).

use sea_orm::DatabaseConnection;
use tracing::{info, instrument, warn};

/// Default 6-field cron schedule for the weekly digest: Mondays at 08:00.
pub const DEFAULT_CRON: &str = oxploy_notifications::digest::DEFAULT_WEEKLY_DIGEST_CRON;

/// Run one scheduled weekly digest pass, respecting the persisted `enabled`
/// flag in `notification_digest_settings`.
#[instrument(skip(db))]
pub async fn run_weekly_digest(db: &DatabaseConnection) {
    match oxploy_notifications::digest::send_weekly_digest(db, false).await {
        Ok(res) if res.skipped_disabled => {
            info!("weekly digest skipped: disabled in settings");
        }
        Ok(res) => {
            info!(
                subscribed = res.report.subscribed,
                delivered = res.report.delivered,
                "weekly digest dispatched"
            );
        }
        Err(e) => {
            warn!(error = %e, "weekly digest dispatch failed");
        }
    }
}
