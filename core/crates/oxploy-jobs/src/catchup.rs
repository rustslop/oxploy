//! Missed-run recovery: the cron runs that fell due while the server was off
//! (JOB-015, P02.S07).
//!
//! A cron fires only while the server runs, so a run that fell due during
//! downtime was lost. Every cron the scheduler registers has a row in
//! `cron_entry`, keyed as the scheduler keys it. The row remembers when the
//! entry was registered ([`record_registered`], and again after each removal,
//! [`forget`]) and when its cron last fired ([`record_fired`]).
//!
//! At boot, before the scheduler starts, [`catch_up`] takes each registered
//! entry and finds the last time its cron was due. That run was missed when it
//! is due within [`CATCH_UP_WINDOW`] before the boot and nothing fired for it:
//! the row's last fire, or its registration when nothing fired yet, is older
//! than the run. Then:
//!
//! - a backup is put on the queue once, in the place of the missed run: it is
//!   the `backup` job its cron would have started, so the server being killed
//!   during it is found by [`crate::recovery`] (JOB-023). A volume backup is
//!   too: the job its route of run now starts (P08.S08, BAK-027);
//! - anything else is not run again: a command scheduled for 03:00 may not
//!   mean the same at 09:00. The channels are told of the missed run instead.
//!
//! The row is written before either happens, so the next boot finds the run
//! accounted for, whatever became of the replay: an entry is replayed at most
//! once per boot, and never twice for one missed run.
//!
//! There is no event for the outcome of a scheduled command yet (NTF-018), so
//! the notice of a missed command goes under the event of its cause, a server
//! restart. A missed cleanup goes under the cleanup event, as
//! [`crate::recovery::notify_failed`] tells of a failed backup under the event
//! of a completed one.
//!
//! The monitoring sampler is not an entry: it keeps no row and is never caught
//! up. A sample taken hours late is worth nothing, and a notice for it at
//! every boot would drown the others.

use chrono::{DateTime, SubsecRound, TimeDelta, Utc};
use oxploy_infra::db::entities::cron_entry;
use oxploy_notifications::{NotificationEvent, NotificationMessage, Severity};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use time::OffsetDateTime;
use tracing::{debug, info, instrument};

use crate::JobError;

/// How long before the boot a missed run is still looked for. A server that
/// was off for longer has missed more than this recovers.
pub const CATCH_UP_WINDOW: TimeDelta = TimeDelta::hours(24);

/// What one registered cron fires for, and on which expression: what
/// [`catch_up`] needs to tell a missed run of a backup, which runs again, from
/// one of anything else, which is told of.
#[derive(Debug, Clone)]
pub enum CronEntry {
    /// A row of `schedule`: a command run in a container, on a server, or on
    /// this server.
    Schedule {
        /// The schedule's name, for the notice.
        name: String,
        /// The expression the cron was registered with.
        cron: String,
    },
    /// A row of `backup`.
    Backup {
        /// The backup's id.
        backup_id: String,
        /// The expression the cron was registered with.
        cron: String,
    },
    /// The nightly Docker cleanup of one server, at the fixed cleanup cron.
    Cleanup {
        /// The server the cleanup runs on: `local` or a server id.
        server_id: String,
    },
    /// A row of `volume_backup`.
    VolumeBackup {
        /// The volume backup's id.
        volume_backup_id: String,
        /// The expression the cron was registered with.
        cron: String,
    },
}

impl CronEntry {
    /// The expression the cron was registered with.
    fn cron(&self) -> &str {
        match self {
            Self::Schedule { cron, .. }
            | Self::Backup { cron, .. }
            | Self::VolumeBackup { cron, .. } => cron,
            Self::Cleanup { .. } => oxploy_domain::constants::CLEANUP_CRON,
        }
    }

    /// The last time the cron was due at or before `now`, in `tz`, and `None`
    /// when the expression has none.
    fn last_due(&self, tz: chrono_tz::Tz, now: DateTime<Utc>) -> Option<DateTime<chrono_tz::Tz>> {
        crate::timezone::previous_run_in_timezone(self.cron(), tz, now)
    }
}

/// What one [`catch_up`] did.
#[derive(Debug, Default)]
pub struct CaughtUp {
    /// The keys of the entries whose missed run was a backup's. The backup of
    /// each was put on the queue once.
    pub replayed: Vec<String>,
    /// The keys of the entries whose missed run was told of, and not run
    /// again.
    pub notified: Vec<String>,
}

/// Write the row of an entry the scheduler just registered, unless the entry
/// has one: a row that exists keeps what it remembers.
///
/// # Errors
///
/// Returns [`JobError::Database`] when the row cannot be written. Nothing is
/// remembered of the entry then, so no run of it is caught up until it fired
/// once.
#[instrument(skip_all)]
pub async fn record_registered(db: &DatabaseConnection, key: &str) -> Result<(), JobError> {
    cron_entry::Entity::insert(cron_entry::ActiveModel {
        key: Set(key.to_owned()),
        first_registered_at: Set(OffsetDateTime::now_utc()),
        last_fired_at: Set(None),
    })
    .on_conflict(OnConflict::columns([cron_entry::Column::Key]).do_nothing().to_owned())
    .exec(db)
    .await?;
    Ok(())
}

/// Record that the run of `key` is accounted for at `at`: its cron fired then,
/// or a missed run was replayed or told of then. An entry without a row gets
/// one from `at`, as if it were registered then.
///
/// # Errors
///
/// Returns [`JobError::Database`] when the row cannot be written.
#[instrument(skip_all)]
pub async fn record_fired(
    db: &DatabaseConnection,
    key: &str,
    at: DateTime<Utc>,
) -> Result<(), JobError> {
    let at = stored(at);
    cron_entry::Entity::insert(cron_entry::ActiveModel {
        key: Set(key.to_owned()),
        first_registered_at: Set(at),
        last_fired_at: Set(Some(at)),
    })
    .on_conflict(
        OnConflict::columns([cron_entry::Column::Key])
            .update_columns([cron_entry::Column::LastFiredAt])
            .to_owned(),
    )
    .exec(db)
    .await?;
    Ok(())
}

/// Delete the row of an entry whose cron the scheduler removed.
///
/// # Errors
///
/// Returns [`JobError::Database`] when the row cannot be deleted.
#[instrument(skip_all)]
pub async fn forget(db: &DatabaseConnection, key: &str) -> Result<(), JobError> {
    cron_entry::Entity::delete_many().filter(cron_entry::Column::Key.eq(key)).exec(db).await?;
    Ok(())
}

/// The instant up to which the runs of the entry are accounted for: its last
/// fire, or its registration when nothing fired yet. An entry without a row
/// counts as registered at `now`, so nothing is caught up on a guess.
///
/// # Errors
///
/// Returns [`JobError::Database`] when the row cannot be read.
async fn accounted_for_until(
    db: &DatabaseConnection,
    key: &str,
    now: DateTime<Utc>,
) -> Result<DateTime<Utc>, JobError> {
    let state = cron_entry::Entity::find_by_id(key).one(db).await?;
    Ok(state
        .as_ref()
        .and_then(|state| state.last_fired_at.or(Some(state.first_registered_at)))
        .and_then(instant)
        .unwrap_or(now))
}

/// Was the run due at `due` missed? It is when `due` lies within
/// [`CATCH_UP_WINDOW`] before `now`, and is later than `since`.
fn missed(due: DateTime<Utc>, since: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now - CATCH_UP_WINDOW <= due && due <= now && due > since
}

/// The notice of one missed run, under `event`, of `what`.
fn missed_run_notice(
    event: NotificationEvent,
    what: &str,
    due: DateTime<chrono_tz::Tz>,
    next: Option<DateTime<chrono_tz::Tz>>,
) -> NotificationMessage {
    let due_at = due.format("%Y-%m-%d %H:%M %Z");
    let next_run = next.map_or_default(|next| {
        format!(" The next run is at {}.", next.format("%Y-%m-%d %H:%M %Z"))
    });
    NotificationMessage::new(
        "Missed run",
        format!("The {what} was due at {due_at}, when the server was off. It was not run again.{next_run}"),
    )
    .severity(Severity::Warn)
    .field("event", event.as_str().to_owned())
    .field("due", due.to_rfc3339())
}

/// The instant a row stores.
fn instant(stored: OffsetDateTime) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(stored.unix_timestamp(), stored.nanosecond())
}

/// The value a row stores for an instant.
fn stored(instant: DateTime<Utc>) -> OffsetDateTime {
    let nanos = i128::from(instant.timestamp()) * 1_000_000_000
        + i128::from(instant.timestamp_subsec_nanos());
    OffsetDateTime::from_unix_timestamp_nanos(nanos).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// Put once on the queue the backups, and tell of the other crons, whose run
/// fell due while the server was off.
///
/// Call it at boot, after every cron is registered and before the scheduler
/// starts: a cron that fires while this runs is read as never fired, and its
/// run would be caught up next to it.
///
/// A backup that is caught up is put on the queue before this call returns,
/// through [`crate::scheduler::fire_backup`] with `data_dir`, as its cron puts
/// it there. Every notice runs in a task of its own and outlives this call, and
/// is best-effort: a channel that is down is logged and skipped.
///
/// # Errors
///
/// Returns [`JobError::Database`] when a row cannot be read, or the row of a
/// missed run cannot be written first. That run is then neither replayed nor
/// told of, and the entries after it are not looked at.
#[instrument(skip_all)]
pub async fn catch_up(
    db: &DatabaseConnection,
    data_dir: &str,
    entries: &[(String, CronEntry)],
) -> Result<CaughtUp, JobError> {
    let tz = crate::timezone::resolve_instance_timezone(db).await;
    // Whole seconds: the search hands back the fraction of a second it is
    // given, and a due time carrying the boot's own would read as later than
    // a fire of the same second (see `previous_run_in_timezone`).
    let now = Utc::now();
    let whole = now.trunc_subsecs(0);
    let mut caught_up = CaughtUp::default();
    for (key, entry) in entries {
        let Some(due) = entry.last_due(tz, whole) else {
            debug!(
                key = %key,
                cron = entry.cron(),
                "a cron has no due time to look a missed run up by"
            );
            continue;
        };
        let since = accounted_for_until(db, key, whole).await?;
        if !missed(due.with_timezone(&Utc), since, whole) {
            continue;
        }
        // Written first, so that the next boot finds the run accounted for,
        // whatever becomes of what follows.
        record_fired(db, key, whole).await?;
        match entry {
            CronEntry::Backup { backup_id, .. } => {
                info!(
                    key = %key,
                    backup_id = %backup_id,
                    due = %due.to_rfc3339(),
                    "a backup was due while the server was off; it is put on the queue once now"
                );
                crate::scheduler::fire_backup(db, data_dir, backup_id).await;
                caught_up.replayed.push(key.clone());
            }
            CronEntry::VolumeBackup { volume_backup_id, .. } => {
                info!(
                    key = %key,
                    volume_backup_id = %volume_backup_id,
                    due = %due.to_rfc3339(),
                    "a volume backup was due while the server was off; it is put on the queue once now"
                );
                crate::scheduler::fire_volume_backup(db, data_dir, volume_backup_id).await;
                caught_up.replayed.push(key.clone());
            }
            CronEntry::Schedule { name, .. } => {
                info!(
                    key = %key,
                    due = %due.to_rfc3339(),
                    "a scheduled command was due while the server was off; it is not run again, and \
                     the channels are told"
                );
                tell_of_missed_run(
                    db,
                    NotificationEvent::ServerRestart,
                    &format!("scheduled command \"{name}\""),
                    key,
                    entry,
                    due,
                    now,
                );
                caught_up.notified.push(key.clone());
            }
            CronEntry::Cleanup { server_id } => {
                info!(
                    key = %key,
                    due = %due.to_rfc3339(),
                    "the nightly cleanup of a server was due while the server was off; it is not \
                     run again, and the channels are told"
                );
                tell_of_missed_run(
                    db,
                    NotificationEvent::DockerCleanup,
                    &format!("nightly Docker cleanup of server \"{server_id}\""),
                    key,
                    entry,
                    due,
                    now,
                );
                caught_up.notified.push(key.clone());
            }
        }
    }
    Ok(caught_up)
}

/// Tell the channels subscribed to `event` that the run of `what` due at `due`
/// was missed, in a task of its own.
fn tell_of_missed_run(
    db: &DatabaseConnection,
    event: NotificationEvent,
    what: &str,
    key: &str,
    entry: &CronEntry,
    due: DateTime<chrono_tz::Tz>,
    now: DateTime<Utc>,
) {
    let next = crate::timezone::next_run_in_timezone(entry.cron(), due.timezone(), now);
    let notice = missed_run_notice(event, what, due, next);
    let task_db = db.clone();
    let key = key.to_owned();
    let cleaned = match entry {
        CronEntry::Cleanup { server_id } => Some(server_id.clone()),
        _ => None,
    };
    tokio::spawn(async move {
        let notice = match cleaned {
            Some(server_id) => notice.server(server_id),
            None => crate::schedule_history::attributed(&task_db, notice, &key).await,
        };
        crate::notify_event(&task_db, event, notice).await;
    });
}
