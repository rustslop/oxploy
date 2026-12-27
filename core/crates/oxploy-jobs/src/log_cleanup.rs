//! Empties the access log of this host on the `log_cleanup_cron` schedule.

use chrono::{DateTime, TimeDelta, Utc};
use chrono_tz::Tz;
use oxploy_infra::db::services::core::find_web_server_settings;
use oxploy_proxy::ProxyType;
use sea_orm::DatabaseConnection;
use tracing::{info, warn};

use crate::timezone::{next_run_in_timezone, resolve_instance_timezone};
use crate::traffic::{TrafficCollector, access_log_path_of};

/// When [`tick`] runs: once a minute.
pub const TICK_CRON: &str = "30 * * * * *";

/// Empty the access log when the schedule was due in the minute before `now`,
/// after traffic analytics read it.
pub async fn tick(
    db: &DatabaseConnection,
    collector: &TrafficCollector,
    data_dir: &str,
    now: DateTime<Utc>,
) {
    let cron = match find_web_server_settings(db, "default").await {
        Ok(settings) => settings.and_then(|settings| settings.log_cleanup_cron),
        Err(e) => {
            warn!(error = %e, "log cleanup: the settings could not be read");
            return;
        }
    };
    let Some(cron) = cron.filter(|cron| !cron.trim().is_empty()) else {
        return;
    };
    if !is_due(&cron, resolve_instance_timezone(db).await, now) {
        return;
    }
    collector.run_pass(db, data_dir).await;
    for proxy in [ProxyType::Traefik, ProxyType::Caddy] {
        let path = access_log_path_of(proxy, data_dir);
        match empty(&path).await {
            Ok(()) => info!(path = %path.display(), "log cleanup: the access log was emptied"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                warn!(path = %path.display(), error = %e, "log cleanup: the access log could not be emptied");
            }
        }
    }
}

async fn empty(path: &std::path::Path) -> std::io::Result<()> {
    tokio::fs::OpenOptions::new().write(true).open(path).await?.set_len(0).await
}

fn is_due(cron: &str, zone: Tz, now: DateTime<Utc>) -> bool {
    next_run_in_timezone(cron, zone, now - TimeDelta::seconds(60)).is_some_and(|at| at <= now)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_schedule_is_due_for_one_minute_tick() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let due = |now: &str| is_due("0 3 * * *", chrono_tz::UTC, at(now));
        assert!(due("2026-03-01T03:00:30Z"));
        assert!(!due("2026-03-01T02:59:30Z"));
        assert!(!due("2026-03-01T03:01:30Z"));
        assert!(is_due("0 3 * * *", chrono_tz::Europe::Berlin, at("2026-03-01T02:00:30Z")));
    }
}
