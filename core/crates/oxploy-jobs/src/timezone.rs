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
/// Missing, empty, invalid or unreadable stored values warn and fall back to
/// UTC — a broken setting must stop crons from firing, not stop the server.
pub async fn resolve_instance_timezone(db: &DatabaseConnection) -> chrono_tz::Tz {
    use oxploy_infra::db::entities::web_server_settings;
    use sea_orm::EntityTrait;

    resolve_timezone_from(
        web_server_settings::Entity::find()
            .one(db)
            .await
            .map(|settings| settings.and_then(|row| row.instance_timezone)),
    )
}

/// Timezone decision for one read of `web_server_settings.instance_timezone`:
/// `Ok(None)` is no row (or a NULL column), `Ok(Some(name))` the stored value,
/// `Err` a failed query. Every non-UTC outcome of a broken read is logged, so
/// cron schedules never shift zones silently.
fn resolve_timezone_from(stored: Result<Option<String>, sea_orm::DbErr>) -> chrono_tz::Tz {
    match stored {
        Err(error) => {
            tracing::warn!(%error, "cannot read instance timezone — using UTC");
            chrono_tz::UTC
        }
        Ok(stored) => stored.as_deref().map(str::trim).filter(|name| !name.is_empty()).map_or(
            chrono_tz::UTC,
            |name| match parse_timezone(name) {
                Ok(tz) => tz,
                Err(reason) => {
                    tracing::warn!(
                        timezone = name,
                        reason,
                        "invalid instance timezone — using UTC"
                    );
                    chrono_tz::UTC
                }
            },
        ),
    }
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

    /// A failed `web_server_settings` read must be distinguishable from "no
    /// row": it warns, so crons silently running on UTC during a database
    /// hiccup leave a log trace instead of shifting schedules invisibly.
    /// Pinned on the pure decision function because a real Postgres does not
    /// fail this read on demand, and sea-orm's `mock` feature drops
    /// `DatabaseConnection: Clone`, which the scheduler's shared handle needs.
    mod read_error {
        use super::*;
        use std::io::Write;
        use std::sync::{Arc, Mutex};
        use tracing_subscriber::fmt::writer::MakeWriter;

        /// Writer that captures formatted log events for assertions.
        #[derive(Clone, Default)]
        struct Capture(Arc<Mutex<Vec<u8>>>);

        impl Write for Capture {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        impl MakeWriter<'_> for Capture {
            type Writer = Self;

            fn make_writer(&self) -> Self::Writer {
                self.clone()
            }
        }

        /// Run `decision` under a subscriber that records its warnings.
        fn captured_warnings(decision: impl FnOnce() -> chrono_tz::Tz) -> (chrono_tz::Tz, String) {
            let capture = Capture::default();
            let subscriber =
                tracing_subscriber::fmt().with_writer(capture.clone()).with_ansi(false).finish();
            let _guard = tracing::subscriber::set_default(subscriber);
            (decision(), String::from_utf8(capture.0.lock().unwrap().clone()).unwrap())
        }

        #[test]
        fn a_failed_read_warns_and_falls_back_to_utc() {
            let (tz, logged) = captured_warnings(|| {
                resolve_timezone_from(Err(sea_orm::DbErr::Custom("connection reset".to_owned())))
            });

            assert_eq!(tz, chrono_tz::UTC, "a failed read still resolves to UTC");
            assert!(
                logged.contains("instance timezone"),
                "the failed read must leave a log trace, got: {logged:?}"
            );
        }

        #[test]
        fn the_invalid_and_missing_paths_are_unchanged() {
            let (tz, logged) =
                captured_warnings(|| resolve_timezone_from(Ok(Some("Solar/Mars".to_owned()))));
            assert_eq!(tz, chrono_tz::UTC);
            assert!(
                logged.contains("invalid instance timezone"),
                "invalid stored value still warns, got: {logged:?}"
            );

            let (tz, logged) = captured_warnings(|| resolve_timezone_from(Ok(None)));
            assert_eq!(tz, chrono_tz::UTC);
            assert!(logged.is_empty(), "no row is normal, not a warning: {logged:?}");

            let (tz, logged) =
                captured_warnings(|| resolve_timezone_from(Ok(Some("  Asia/Tokyo  ".to_owned()))));
            assert_eq!(tz, chrono_tz::Asia::Tokyo);
            assert!(logged.is_empty(), "a good value is not a warning: {logged:?}");
        }
    }
}
