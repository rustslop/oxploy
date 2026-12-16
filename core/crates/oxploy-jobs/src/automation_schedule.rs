//! Schedules for procedures and actions (AUT-004, P20.S03).
//!
//! An automation schedule names a procedure, a scripted action or a
//! repo resource and fires it on a cron expression written either as
//! cron or in plain English (`every day at 03:00`). The API validates
//! on write (422 on a bad expression); this module parses, computes
//! next/last runs, and fires due schedules.
//!
//! Firing is by tick, not by one cron registration per schedule: the
//! scheduler registers a single every-minute job
//! ([`crate::scheduler::JobScheduler::register_automation_tick`]) and
//! [`tick`] fires what is due. Due-ness is computed in the schedule's
//! own timezone from its cron, so a timezone change or a DST shift is
//! picked up without re-registration, and a test drives [`tick`] with
//! a controlled clock (P20.S03 acceptance).
//!
//! A run that fell due while the server was off is handled by the
//! P02.S07 rules: procedures and actions are not backups, so a missed
//! run is accounted for and told of, never replayed late
//! ([`catch_up`]).

use chrono::{DateTime, SubsecRound, TimeDelta, Utc};
use oxploy_domain::automation::{ParsedSchedule, parse_schedule_expression};
use oxploy_infra::db::entities::automation_schedule;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use time::OffsetDateTime;
use tracing::{info, instrument, warn};

use crate::{JobError, JobResult};

/// How long after its due time a schedule may still fire from a tick.
/// A tick runs every minute, so a due run seen within this window is
/// on time; one seen later was missed while the panel was off and is
/// accounted for by [`catch_up`] instead of run late.
pub const DUE_WINDOW: TimeDelta = TimeDelta::seconds(90);

/// Parse a user expression (cron or plain English) and validate the
/// resulting cron the way the scheduler will.
///
/// # Errors
///
/// Returns the refusal reason, which the API answers as a 422.
pub fn parse_schedule(input: &str) -> Result<ParsedSchedule, String> {
    let parsed = parse_schedule_expression(input)?;
    crate::scheduler::validate_cron_expression(&parsed.cron)?;
    Ok(parsed)
}

fn timezone_of(schedule: &automation_schedule::Model) -> chrono_tz::Tz {
    schedule
        .timezone
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .and_then(|name| crate::timezone::parse_timezone(name).ok())
        .unwrap_or(chrono_tz::UTC)
}

fn to_offset(dt: DateTime<Utc>) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(dt.timestamp())
        .unwrap_or_else(|_| OffsetDateTime::now_utc())
    // The cron due times this module stores are whole seconds, so the
    // sub-second part `from_unix_timestamp` drops is already zero.
}

fn from_offset(dt: OffsetDateTime) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(dt.unix_timestamp(), 0).unwrap_or_else(Utc::now)
}

/// The next fire time of a schedule after `after`, in its timezone.
#[must_use]
pub fn next_run(
    schedule: &automation_schedule::Model,
    after: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    crate::timezone::next_run_in_timezone(&schedule.cron_expression, timezone_of(schedule), after)
        .map(|dt| dt.with_timezone(&Utc))
}

/// The last fire time of a schedule at or before `before`, in its timezone.
#[must_use]
pub fn last_due(
    schedule: &automation_schedule::Model,
    before: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    crate::timezone::previous_run_in_timezone(
        &schedule.cron_expression,
        timezone_of(schedule),
        before,
    )
    .map(|dt| dt.with_timezone(&Utc))
}

/// Whether `schedule` is due at `now` and not yet accounted for:
/// its last due time is after its recorded last run and within
/// [`DUE_WINDOW`].
#[must_use]
pub fn is_due(schedule: &automation_schedule::Model, now: DateTime<Utc>) -> bool {
    let Some(due) = last_due(schedule, now) else {
        return false;
    };
    if now.signed_duration_since(due) > DUE_WINDOW {
        return false;
    }
    match schedule.last_run_at {
        Some(last) => due > from_offset(last),
        None => true,
    }
}

/// Queue what a schedule fires for. Returns the queue job id.
#[instrument(skip(db), fields(schedule_id = %schedule.id, target_type = %schedule.target_type))]
pub async fn enqueue_target(
    db: &DatabaseConnection,
    schedule: &automation_schedule::Model,
    data_dir: &str,
) -> JobResult<String> {
    let actor = schedule.created_by_user_id.as_deref();
    let (_run_id, job_id) = match schedule.target_type.as_str() {
        "procedure" => {
            crate::automation::enqueue_procedure(db, &schedule.target_id, actor, data_dir, None)
                .await?
        }
        "action" => {
            crate::automation::enqueue_action(db, &schedule.target_id, actor, data_dir, None)
                .await?
        }
        "repo" => crate::automation::enqueue_repo(db, &schedule.target_id, actor, data_dir).await?,
        other => {
            return Err(JobError::Other(format!(
                "an automation schedule cannot target '{other}' (expected procedure, action or repo)"
            )));
        }
    };
    Ok(job_id)
}

/// Fire every enabled schedule that is due at `now` (the controlled
/// clock of P20.S03's acceptance test passes its own `now`).
/// Returns the ids of the schedules that fired.
///
/// # Errors
///
/// Returns [`JobError::Database`] when a schedule row cannot be read
/// or its last run cannot be written.
#[instrument(skip(db, data_dir))]
pub async fn tick(
    db: &DatabaseConnection,
    data_dir: &str,
    now: DateTime<Utc>,
) -> JobResult<Vec<String>> {
    let whole = now.trunc_subsecs(0);
    let rows = automation_schedule::Entity::find()
        .filter(automation_schedule::Column::Enabled.eq(true))
        .all(db)
        .await?;
    let mut fired = Vec::new();
    for schedule in &rows {
        if !is_due(schedule, whole) {
            continue;
        }
        let Some(due) = last_due(schedule, whole) else {
            continue;
        };
        match enqueue_target(db, schedule, data_dir).await {
            Ok(job_id) => {
                info!(
                    schedule_id = %schedule.id,
                    name = %schedule.name,
                    due = %due.to_rfc3339(),
                    job_id = %job_id,
                    "automation schedule fired"
                );
                let mut active: automation_schedule::ActiveModel = schedule.clone().into();
                active.last_run_at = Set(Some(to_offset(due)));
                active.update(db).await?;
                fired.push(schedule.id.clone());
            }
            Err(e) => {
                warn!(schedule_id = %schedule.id, error = %e, "automation schedule could not fire its target; the run is still accounted for");
                let mut active: automation_schedule::ActiveModel = schedule.clone().into();
                active.last_run_at = Set(Some(to_offset(due)));
                active.update(db).await?;
            }
        }
    }
    Ok(fired)
}

/// Account for the runs that fell due while the server was off
/// (P02.S07): for a procedure/action schedule the missed run is told
/// of and marked accounted, never replayed. Returns the ids of the
/// schedules that missed a run in the last 24 hours.
#[instrument(skip(db))]
pub async fn catch_up(db: &DatabaseConnection, now: DateTime<Utc>) -> JobResult<Vec<String>> {
    let whole = now.trunc_subsecs(0);
    let rows = automation_schedule::Entity::find()
        .filter(automation_schedule::Column::Enabled.eq(true))
        .all(db)
        .await?;
    let mut missed = Vec::new();
    for schedule in &rows {
        let Some(due) = last_due(schedule, whole) else {
            continue;
        };
        if whole.signed_duration_since(due) > TimeDelta::hours(24) {
            continue;
        }
        let accounted = match schedule.last_run_at {
            Some(last) => from_offset(last) >= due,
            None => false,
        };
        if accounted {
            continue;
        }
        // Only a run missed while off counts: one due in the last
        // DUE_WINDOW is about to fire from the tick, not missed.
        if whole.signed_duration_since(due) <= DUE_WINDOW {
            continue;
        }
        warn!(
            schedule_id = %schedule.id,
            name = %schedule.name,
            due = %due.to_rfc3339(),
            "an automation schedule was due while the server was off; the missed run is not replayed"
        );
        let mut active: automation_schedule::ActiveModel = schedule.clone().into();
        active.last_run_at = Set(Some(to_offset(due)));
        active.update(db).await?;
        missed.push(schedule.id.clone());
    }
    Ok(missed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// P20.S03 acceptance, pure half: the English forms the plan names
    /// parse to the cron they mean, and a bad expression is refused
    /// (the API turns this refusal into a 422).
    #[test]
    fn schedule_english_parses_plan_forms() {
        let cases: &[(&str, &str)] = &[
            ("Every day at 03:00", "0 3 * * *"),
            ("every weekday at 09:30", "30 9 * * 1-5"),
            ("every 15 minutes", "*/15 * * * *"),
            ("0 2 * * 1", "0 2 * * 1"),
        ];
        for (input, cron) in cases {
            let parsed =
                parse_schedule(input).unwrap_or_else(|e| panic!("{input} should parse: {e}"));
            assert_eq!(parsed.cron, *cron, "input {input}");
        }
        assert!(parse_schedule("every day at lunchtime").is_err());
        assert!(parse_schedule("definitely not a schedule").is_err());
    }

    fn schedule_at(cron: &str, last_run_at: Option<DateTime<Utc>>) -> automation_schedule::Model {
        automation_schedule::Model {
            id: "sched-1".into(),
            organization_id: None,
            name: "nightly".into(),
            target_type: "procedure".into(),
            target_id: "proc-1".into(),
            expression: cron.into(),
            cron_expression: cron.into(),
            timezone: Some("UTC".into()),
            enabled: true,
            last_run_at: last_run_at.map(to_offset),
            created_by_user_id: None,
            created_at: OffsetDateTime::now_utc(),
            updated_at: OffsetDateTime::now_utc(),
        }
    }

    /// P20.S03 acceptance, controlled clock: a schedule fires at its
    /// due instant, not before, and not twice for the same run.
    #[test]
    fn schedule_due_at_controlled_instant() {
        let at =
            |h: u32, m: u32, s: u32| Utc.with_ymd_and_hms(2026, 12, 16, h, m, s).expect("instant");
        let schedule = schedule_at("0 3 * * *", None);
        assert!(!is_due(&schedule, at(2, 59, 0)), "03:00 daily is not due at 02:59");
        assert!(is_due(&schedule, at(3, 0, 0)), "due at 03:00");
        assert!(is_due(&schedule, at(3, 0, 30)), "still due just after");

        // After the 03:00 run is accounted for, the same instant is not due again.
        let fired = schedule_at("0 3 * * *", Some(at(3, 0, 0)));
        assert!(!is_due(&fired, at(3, 0, 30)));
        // The next day's run is due again.
        let next_day = Utc.with_ymd_and_hms(2026, 12, 17, 3, 0, 0).expect("instant");
        assert!(is_due(&fired, next_day));

        // Six hours late is missed, not due (P02.S07: told, not replayed).
        assert!(!is_due(&schedule, at(9, 0, 0)));

        let next = next_run(&schedule, at(3, 0, 0)).expect("next run");
        assert_eq!(next, Utc.with_ymd_and_hms(2026, 12, 17, 3, 0, 0).expect("instant"));
    }

    /// Database half of the acceptance: `tick` at a controlled instant
    /// queues the target exactly once.
    #[test]
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    async fn schedule_english_tick_fires_once_at_due_instant() {
        use oxploy_infra::db::entities::automation_procedure;
        use sea_orm::EntityTrait as _;
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db().await;
        let proc_id = "proc-tick-test";
        automation_procedure::Entity::insert(automation_procedure::ActiveModel {
            id: Set(proc_id.to_owned()),
            organization_id: Set(None),
            name: Set("tick probe".into()),
            description: Set(None),
            stages: Set(serde_json::json!([[{"kind": "command", "command": "true"}]])),
            enabled: Set(true),
            created_at: Set(OffsetDateTime::now_utc()),
            updated_at: Set(OffsetDateTime::now_utc()),
        })
        .exec(&db)
        .await
        .expect("seed procedure");
        let schedule_id = "sched-tick-test";
        automation_schedule::Entity::insert(automation_schedule::ActiveModel {
            id: Set(schedule_id.to_owned()),
            organization_id: Set(None),
            name: Set("tick probe".into()),
            target_type: Set("procedure".into()),
            target_id: Set(proc_id.into()),
            expression: Set("Every day at 03:00".into()),
            cron_expression: Set("0 3 * * *".into()),
            timezone: Set(Some("UTC".into())),
            enabled: Set(true),
            last_run_at: Set(None),
            created_by_user_id: Set(None),
            created_at: Set(OffsetDateTime::now_utc()),
            updated_at: Set(OffsetDateTime::now_utc()),
        })
        .exec(&db)
        .await
        .expect("seed schedule");

        let before = Utc.with_ymd_and_hms(2026, 12, 16, 2, 59, 0).expect("instant");
        let fired = tick(&db, "/tmp", before).await.expect("tick before");
        assert!(fired.is_empty(), "nothing fires before 03:00");

        let due = Utc.with_ymd_and_hms(2026, 12, 16, 3, 0, 0).expect("instant");
        let fired = tick(&db, "/tmp", due).await.expect("tick at due");
        assert_eq!(fired, vec![schedule_id.to_owned()], "fires at 03:00");

        let again = tick(&db, "/tmp", due).await.expect("tick again");
        assert!(again.is_empty(), "the same run does not fire twice");

        let jobs =
            crate::queue::list_jobs(&db, &crate::queue::JobFilter::default()).await.expect("jobs");
        assert_eq!(jobs.len(), 1, "one procedure job was queued");
    }
}
