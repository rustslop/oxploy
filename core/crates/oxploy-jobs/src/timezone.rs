//! Instance timezone used by cron and display (PLT-019, P16.S03).
//!
//! The instance timezone is a `web_server_settings` column (Coolify
//! `instance_timezone` parity). Everything cron-related resolves it through
//! [`resolve_instance_timezone`]: the scheduler registers every cron with
//! `Job::new_async_tz`, and the schedule API renders `next_run_at` in the
//! same zone.
//!
//! `tokio-cron-scheduler` 0.15 evaluates a tz-aware cron against the zone's
//! UTC offset *snapshotted at registration*, not against the live zone, so
//! a daylight-saving transition would shift fire times by an hour until
//! every job is re-registered. The scheduler compensates: each tz-aware
//! registration records the [`ZoneRegistration`] pair it used, and a
//! watchdog re-registers the affected crons once the zone's current offset
//! differs (see `JobScheduler::refresh_tz_aware_crons`), so fire times are
//! wrong for at most one watchdog interval after a transition.

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;

/// Default when no instance timezone is configured.
pub const DEFAULT_INSTANCE_TIMEZONE: &str = "UTC";

/// The `(zone, offset)` pair a tz-aware cron registration ran under.
///
/// Mirrors the snapshot `tokio-cron-scheduler` 0.15 takes in
/// `Job::new_async_tz` — `timezone.offset_from_utc_datetime(&Utc::now())`
/// stored as a scalar, never updated — which is exactly why the pair must
/// be recorded per job: comparing a job's pair against the zone's *current*
/// pair is how the scheduler detects that a daylight-saving transition (or
/// a zone settings change) left the job firing an hour off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneRegistration {
    /// The zone the cron fields were evaluated in. Compared by name, so a
    /// settings change to a different zone with the same offset still
    /// counts as stale.
    pub tz: chrono_tz::Tz,
    /// The zone's UTC offset at registration, in seconds east of UTC.
    pub offset_seconds: i32,
}

impl ZoneRegistration {
    /// The pair for `tz` at `now`, using the same offset computation the
    /// dependency's registration path uses.
    #[must_use]
    pub fn at(tz: chrono_tz::Tz, now: DateTime<Utc>) -> Self {
        use chrono::Offset as _;
        use chrono::TimeZone as _;

        Self {
            tz,
            offset_seconds: tz.offset_from_utc_datetime(&now.naive_utc()).fix().local_minus_utc(),
        }
    }
}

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

/// Last fire time of a 5/6/7-field cron expression in `tz`, at or before
/// `before`: the run that a server starting at `before` may have missed (see
/// [`crate::catchup`]).
///
/// `before` is cut to whole seconds first. The search hands back the fraction
/// of a second it was given along with the match, and a match that carried the
/// boot's own fraction would read as later than a fire of the same second.
/// Returns `None` when the expression cannot be parsed or has no occurrence at
/// or before `before`.
#[must_use]
pub fn previous_run_in_timezone(
    cron: &str,
    tz: chrono_tz::Tz,
    before: DateTime<Utc>,
) -> Option<DateTime<chrono_tz::Tz>> {
    use chrono::SubsecRound as _;

    let normalized = crate::scheduler::normalize_cron_expression(cron);
    let parsed = croner::parser::CronParser::builder()
        .seconds(croner::parser::Seconds::Required)
        .dom_and_dow(true)
        .build()
        .parse(normalized.as_ref())
        .ok()?;
    parsed.find_previous_occurrence(&before.trunc_subsecs(0).with_timezone(&tz), true).ok()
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

    /// Root cause of the DST drift, pinned: this mirrors exactly what
    /// tokio-cron-scheduler 0.15 does (verified against the dependency
    /// source) — `Job::new_async_tz` snapshots the zone's offset as a scalar
    /// (`timezone.offset_from_utc_datetime(&Utc::now())`, job/mod.rs:222-224)
    /// and every later tick evaluates the cron against
    /// `FixedOffset::east_opt(snapshot)` (scheduler.rs:183), never against
    /// the live zone. A Europe/Paris job registered under CEST (+02:00) and
    /// evaluated after the October return to CET (+01:00) reads a wall clock
    /// one hour ahead, so `50 23 * * *` fires at 22:50 Paris instead of
    /// 23:50 — for as long as the job stays registered, which is what the
    /// scheduler's re-registration sweep compensates for. If a dependency
    /// upgrade ever makes the two evaluations agree, this test fails and
    /// the watchdog can be retired.
    #[test]
    fn snapshot_offset_math_drifts_one_hour_across_a_dst_transition() {
        use chrono::FixedOffset;
        use croner::parser::{CronParser, Seconds};

        let paris = chrono_tz::Europe::Paris;
        let cron = CronParser::builder()
            .seconds(Seconds::Required)
            .dom_and_dow(true)
            .build()
            .parse("0 50 23 * * *")
            .expect("six-field parse");

        // Registered in July: the snapshot is CEST, +7200s.
        let july = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();
        let snapshot = ZoneRegistration::at(paris, july).offset_seconds;
        assert_eq!(snapshot, 2 * 3600, "Paris in July is CEST, +02:00");

        // Evaluated in January: the dependency shifts "now" onto the July
        // snapshot and iterates the cron against that fixed-offset clock.
        let january = Utc.with_ymd_and_hms(2026, 1, 15, 10, 0, 0).unwrap();
        let snapshot_clock = january.with_timezone(&FixedOffset::east_opt(snapshot).unwrap());
        let snapshot_next =
            cron.iter_after(snapshot_clock).next().expect("snapshot next").with_timezone(&Utc);

        // What the fire time should be: the same cron against the live zone
        // (this is what `next_run_in_timezone` computes for display).
        let zone_next = cron
            .find_next_occurrence(&january.with_timezone(&paris), false)
            .expect("zone next")
            .with_timezone(&Utc);

        assert_eq!(zone_next, Utc.with_ymd_and_hms(2026, 1, 15, 22, 50, 0).unwrap());
        assert_eq!(
            snapshot_next,
            zone_next - chrono::Duration::hours(1),
            "the July snapshot fires the January run one hour early ({} vs {})",
            snapshot_next.to_rfc3339(),
            zone_next.to_rfc3339()
        );
    }

    /// The pair a registration records must move with the zone's offset
    /// across a DST transition, stay put in a DST-free zone, and distinguish
    /// zones that merely share an offset.
    #[test]
    fn zone_registration_moves_with_dst_and_distinguishes_zones() {
        let july = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();
        let january = Utc.with_ymd_and_hms(2026, 1, 15, 12, 0, 0).unwrap();

        // Europe/Paris: CEST (+2) in July, CET (+1) in January — a July
        // registration is stale once the zone returns to CET.
        let paris_summer = ZoneRegistration::at(chrono_tz::Europe::Paris, july);
        let paris_winter = ZoneRegistration::at(chrono_tz::Europe::Paris, january);
        assert_eq!(paris_summer.offset_seconds, 2 * 3600);
        assert_eq!(paris_winter.offset_seconds, 3600);
        assert_ne!(paris_summer, paris_winter);

        // Asia/Tokyo has no DST: the pair is identical year-round, so a
        // registration never goes stale there.
        assert_eq!(
            ZoneRegistration::at(chrono_tz::Asia::Tokyo, july),
            ZoneRegistration::at(chrono_tz::Asia::Tokyo, january)
        );

        // Same offset, different zone (CET +1 vs Africa/Lagos +1): a zone
        // settings change must still count as stale, hence the tz in the
        // pair.
        let lagos = ZoneRegistration::at(chrono_tz::Africa::Lagos, january);
        assert_eq!(lagos.offset_seconds, paris_winter.offset_seconds);
        assert_ne!(lagos, paris_winter);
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
        use oxploy_test_support::skip_without_database;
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
            if skip_without_database().await {
                return;
            }
            let db = settings_with_timezone(Some("Asia/Tokyo")).await;
            assert_eq!(resolve_instance_timezone(&db).await, chrono_tz::Asia::Tokyo);
        }

        #[tokio::test]
        async fn resolve_instance_timezone_defaults_to_utc_without_a_row() {
            if skip_without_database().await {
                return;
            }
            let db = create_test_db().await;
            assert_eq!(resolve_instance_timezone(&db).await, chrono_tz::UTC);
        }

        #[tokio::test]
        async fn resolve_instance_timezone_falls_back_to_utc_on_invalid_stored_value() {
            if skip_without_database().await {
                return;
            }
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
