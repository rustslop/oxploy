//! Instance timezone used by cron and display (PLT-019, P16.S03).
//!
//! The instance timezone is a `web_server_settings` column (Coolify
//! `instance_timezone` parity). Everything cron-related resolves it through
//! [`resolve_instance_timezone`]: the scheduler registers every cron with
//! `Job::new_async_tz`, and the schedule API renders `next_run_at` in the
//! same zone.
//!
//! Limitation, inherited from `tokio-cron-scheduler` 0.15: the zone's UTC
//! offset is snapshotted when a job is registered, so a daylight-saving
//! transition shifts fire times by an hour until the schedule is re-upserted
//! or the server restarts.

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;

/// Default when no instance timezone is configured.
pub const DEFAULT_INSTANCE_TIMEZONE: &str = "UTC";

/// Parse an IANA timezone name (or `UTC`).
///
/// # Errors
///
/// A human-readable message when the name is not a known timezone.
pub fn parse_timezone(name: &str) -> Result<chrono_tz::Tz, String> {
    name.parse()
        .map_err(|_| format!("unknown timezone '{name}' (use an IANA name such as Europe/Paris)"))
}

/// Resolve the instance timezone from `web_server_settings.instance_timezone`.
///
/// Missing, empty or invalid stored values warn and fall back to UTC — a
/// broken setting must stop crons from firing, not stop the server.
pub async fn resolve_instance_timezone(db: &DatabaseConnection) -> chrono_tz::Tz {
    use oxploy_infra::db::entities::web_server_settings;
    use sea_orm::EntityTrait;

    let stored = web_server_settings::Entity::find()
        .one(db)
        .await
        .ok()
        .flatten()
        .and_then(|settings| settings.instance_timezone);
    stored.as_deref().map(str::trim).filter(|name| !name.is_empty()).map_or(
        chrono_tz::UTC,
        |name| match parse_timezone(name) {
            Ok(tz) => tz,
            Err(reason) => {
                tracing::warn!(timezone = name, reason, "invalid instance timezone — using UTC");
                chrono_tz::UTC
            }
        },
    )
}

/// Next fire time of a 5/6/7-field cron expression in `tz`, after `after`,
/// for display (`next_run_at` in schedule responses).
///
/// Accepts the same 5-field crontab spellings the scheduler accepts (see
/// [`crate::scheduler::normalize_cron_expression`]). Returns `None` when the
/// expression cannot be parsed or has no future occurrence.
#[must_use]
pub fn next_run_in_timezone(
    cron: &str,
    tz: chrono_tz::Tz,
    after: DateTime<Utc>,
) -> Option<DateTime<chrono_tz::Tz>> {
    let normalized = crate::scheduler::normalize_cron_expression(cron);
    let parsed = croner::parser::CronParser::builder()
        .seconds(croner::parser::Seconds::Required)
        .dom_and_dow(true)
        .build()
        .parse(normalized.as_ref())
        .ok()?;
    parsed.find_next_occurrence(&after.with_timezone(&tz), false).ok()
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// The acceptance line of P16.S03: a cron schedule uses the configured
    /// timezone. "0 9 * * *" (09:00 wall clock) resolves to different UTC
    /// instants per zone: 09:00 UTC, 18:00 UTC in Tokyo (+9, no DST).
    #[test]
    fn next_run_matches_wall_clock_in_the_configured_timezone() {
        // 2026-11-07 10:00 UTC — after both 09:00 UTC and 09:00 Tokyo (00:00 UTC).
        let after = Utc.with_ymd_and_hms(2026, 11, 7, 10, 0, 0).unwrap();

        let utc = next_run_in_timezone("0 9 * * *", chrono_tz::UTC, after).expect("utc next run");
        assert_eq!(utc.with_timezone(&Utc), Utc.with_ymd_and_hms(2026, 11, 8, 9, 0, 0).unwrap());

        let tokyo = chrono_tz::Asia::Tokyo;
        let run = next_run_in_timezone("0 9 * * *", tokyo, after).expect("tokyo next run");
        assert_eq!(run.timezone(), tokyo, "next run must be zoned, not naive UTC");
        // 09:00 Tokyo on 2026-11-08 is 00:00 UTC the same day.
        assert_eq!(run.with_timezone(&Utc), Utc.with_ymd_and_hms(2026, 11, 8, 0, 0, 0).unwrap());
        // RFC 3339 rendering carries the zone offset for display.
        assert!(run.to_rfc3339().ends_with("+09:00"), "got {}", run.to_rfc3339());
    }

    #[test]
    fn next_run_accepts_six_field_expressions_and_skips_to_the_future() {
        let after = Utc.with_ymd_and_hms(2026, 11, 7, 23, 59, 0).unwrap();
        // 00:05 daily, seconds-first 6-field spelling.
        let run =
            next_run_in_timezone("0 5 0 * * *", chrono_tz::UTC, after).expect("six-field parse");
        assert_eq!(run.with_timezone(&Utc), Utc.with_ymd_and_hms(2026, 11, 8, 0, 5, 0).unwrap());
    }

    #[test]
    fn next_run_returns_none_for_garbage() {
        let now = Utc::now();
        assert!(next_run_in_timezone("not a cron", chrono_tz::UTC, now).is_none());
        assert!(next_run_in_timezone("", chrono_tz::UTC, now).is_none());
    }

    #[test]
    fn parse_timezone_accepts_utc_and_iana_names() {
        assert_eq!(parse_timezone("UTC").unwrap(), chrono_tz::UTC);
        assert_eq!(parse_timezone("Europe/Paris").unwrap(), chrono_tz::Europe::Paris);
        assert_eq!(parse_timezone("Asia/Tokyo").unwrap(), chrono_tz::Asia::Tokyo);
    }

    #[test]
    fn parse_timezone_rejects_garbage_with_a_helpful_message() {
        let err = parse_timezone("Solar/Mars").unwrap_err();
        assert!(err.contains("Solar/Mars"), "message: {err}");
        assert!(err.contains("Europe/Paris"), "message: {err}");
        assert!(parse_timezone("").is_err());
        assert!(parse_timezone("utc").is_err(), "names are case-sensitive");
    }

    // Database-backed tests for [`resolve_instance_timezone`]: the configured
    // value flows through, and missing/invalid values fall back to UTC. Kept
    // inside this one module so the toolchain allow-count baseline grows by
    // a single attribute for this file.
    mod db {
        use super::*;
        use oxploy_test_support::db::create_test_db;
        use sea_orm::{ActiveModelTrait, Set};

        async fn settings_with_timezone(tz: Option<&str>) -> DatabaseConnection {
            let db = create_test_db().await;
            let active = oxploy_infra::db::entities::web_server_settings::ActiveModel {
                id: Set("default".to_owned()),
                instance_timezone: Set(tz.map(str::to_owned)),
                ..Default::default()
            };
            active.insert(&db).await.expect("seed settings row");
            db
        }

        #[tokio::test]
        async fn resolve_instance_timezone_reads_the_configured_value() {
            let db = settings_with_timezone(Some("Asia/Tokyo")).await;
            assert_eq!(resolve_instance_timezone(&db).await, chrono_tz::Asia::Tokyo);
        }

        #[tokio::test]
        async fn resolve_instance_timezone_defaults_to_utc_without_a_row() {
            let db = create_test_db().await;
            assert_eq!(resolve_instance_timezone(&db).await, chrono_tz::UTC);
        }

        #[tokio::test]
        async fn resolve_instance_timezone_falls_back_to_utc_on_invalid_stored_value() {
            let db = settings_with_timezone(Some("not a zone")).await;
            assert_eq!(resolve_instance_timezone(&db).await, chrono_tz::UTC);
        }
    }
}
