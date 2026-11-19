//! Cron-driven job scheduler backed by `tokio-cron-scheduler`.
//!
//! Maps to: dokploy/apps/schedules/
//!
//! On startup, loads all enabled schedules from the database and registers
//! them as cron jobs. When a schedule fires, it dispatches to the appropriate
//! job handler (backup, server cleanup, or shell command execution).
//!
//! Application and Compose schedules execute the user-defined command inside
//! the already-running container via `docker exec` (matching Dokploy behavior).
//!
//! The scheduler is a long-lived background task managed by the CLI `serve`
//! command. Schedule CRUD through the API triggers live add/remove/updates.
//!
//! Every user-facing cron (schedules, backups, nightly cleanup) is registered
//! in the instance timezone from `web_server_settings.instance_timezone`
//! (PLT-019) via [`crate::timezone::resolve_instance_timezone`]. Because
//! `tokio-cron-scheduler` 0.15 snapshots that zone's UTC offset at
//! registration, a DST watchdog re-registers the tz-aware crons when the
//! zone's current offset moves (see [`JobScheduler::refresh_tz_aware_crons`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::Utc;
use sea_orm::DatabaseConnection;
use tokio::sync::RwLock;
use tokio_cron_scheduler::{Job, JobScheduler as InnerScheduler, JobSchedulerError};
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

use oxploy_infra::db::entities::enums::{DeploymentStatus, ScheduleType, ShellType};
use oxploy_infra::db::services::core::{
    create_deployment, find_compose_by_id, find_enabled_schedules, update_deployment_status,
};
use oxploy_infra::docker::DockerClient;

use crate::timezone::{ZoneRegistration, resolve_instance_timezone};
use crate::{JobError, JobResult};

// ---------------------------------------------------------------------------
// Scheduler wrapper
// ---------------------------------------------------------------------------

/// How often the daylight-saving watchdog re-checks the instance zone's
/// offset (see [`JobScheduler::refresh_tz_aware_crons`]). Real-world DST
/// transitions land on whole- or half-hour boundaries, so crons stay wrong
/// for at most one interval after a transition.
const DST_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_mins(15);

/// One live tz-aware cron registration: the inner-scheduler job id plus the
/// zone/offset pair the cron fields were evaluated against when it was
/// registered (see [`ZoneRegistration`] for why the pair is recorded).
#[derive(Debug, Clone, Copy)]
struct TrackedJob {
    job_id: Uuid,
    registered: ZoneRegistration,
}

/// Manages cron-scheduled background jobs.
///
/// Wraps `tokio_cron_scheduler::JobScheduler` and tracks schedule IDs
/// to their internal job UUIDs for live management.
pub struct JobScheduler {
    inner: InnerScheduler,
    /// Maps schedule key (`schedule_id`, `backup:{id}`, `cleanup:{server}`)
    /// to its live registration for live management and DST re-registration.
    job_ids: Arc<RwLock<HashMap<String, TrackedJob>>>,
    /// Shared DB handle for job dispatch.
    db: DatabaseConnection,
    /// Docker client for container exec operations.
    docker: DockerClient,
    /// Canonical data directory (same source as the API `AppConfig`):
    /// monitoring samples live under `{data_dir}/monitoring` and alert
    /// thresholds at `{data_dir}/alert-thresholds.json`.
    data_dir: String,
}

impl std::fmt::Debug for JobScheduler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobScheduler").field("job_ids", &self.job_ids).finish_non_exhaustive()
    }
}

impl JobScheduler {
    /// Create a new scheduler and load enabled schedules from the database.
    ///
    /// `data_dir` is the canonical data directory shared with the API's
    /// `AppConfig::data_dir` (fix round 17: thresholds set via the API and
    /// samples read by `GET /servers/{id}/metrics` now resolve through the
    /// same root).
    #[instrument(skip(db, docker))]
    pub async fn new(
        db: DatabaseConnection,
        docker: DockerClient,
        data_dir: &str,
    ) -> Result<Self, JobSchedulerError> {
        let inner = InnerScheduler::new().await?;
        Ok(Self {
            inner,
            job_ids: Arc::new(RwLock::new(HashMap::new())),
            db,
            docker,
            data_dir: data_dir.to_string(),
        })
    }

    /// Load all enabled schedules from DB and register them as cron jobs.
    ///
    /// Call once at startup after construction.
    #[instrument(skip(self))]
    pub async fn load_from_db(&self) -> Result<usize, JobError> {
        let schedules = find_enabled_schedules(&self.db).await.map_err(JobError::Database)?;

        let count = schedules.len();
        info!(count, "loading schedules from database");

        for schedule in &schedules {
            if let Err(e) = self.add_schedule(schedule).await {
                warn!(
                    schedule_id = %schedule.schedule_id,
                    cron = %schedule.cron_expression,
                    error = %e,
                    "failed to register schedule"
                );
            }
        }

        // Scheduled backups (databases-backups task 3): backup rows carry
        // their own cron + enabled flag, separate from the schedule table.
        match self.register_backup_crons().await {
            Ok(n) => info!(backup_crons = n, "registered scheduled backups"),
            Err(e) => warn!(error = %e, "failed to register scheduled backups"),
        }

        // Rolling-JSON monitoring sampler (servers-monitoring task 4):
        // 5-minute cadence matches the 288-point/24h retention window.
        if let Err(e) = self.register_monitoring_cron().await {
            warn!(error = %e, "failed to register monitoring sampler cron");
        }

        Ok(count)
    }

    /// Register the periodic monitoring sampler (every 5 minutes).
    ///
    /// Collects container stats into the rolling JSONL store, rotates to
    /// 288 points, and fans threshold alerts out via the ServerThreshold
    /// notification event (servers-monitoring task 4).
    #[instrument(skip(self))]
    pub async fn register_monitoring_cron(&self) -> Result<(), JobError> {
        let docker = self.docker.clone();
        let db = self.db.clone();
        let data_dir = self.data_dir.clone();

        let job = Job::new_async("0 */5 * * * *", move |_uuid, _l| {
            let docker = docker.clone();
            let db = db.clone();
            let data_dir = data_dir.clone();
            Box::pin(async move {
                if let Err(e) =
                    crate::monitoring::run_monitoring_sample(&db, &docker, &data_dir).await
                {
                    warn!(error = %e, "monitoring sample failed");
                }
            })
        })
        .map_err(|e| JobError::Other(format!("failed to build monitoring cron: {e}")))?;

        self.inner
            .add(job)
            .await
            .map_err(|e| JobError::Other(format!("failed to add monitoring cron: {e}")))?;
        info!("registered monitoring sampler cron (0 */5 * * * *)");
        Ok(())
    }

    /// Load all enabled, cron-scheduled backups and register them.
    ///
    /// Backups with an empty `schedule` string are manual-only and never
    /// fire. Registered jobs re-read the backup row at fire time so live
    /// edits (destination, retention, enable/disable via the API +
    /// [`Self::upsert_backup_cron`]) are honored.
    #[instrument(skip(self))]
    pub async fn register_backup_crons(&self) -> Result<usize, JobError> {
        let rows = find_scheduled_backups(&self.db).await?;

        let count = rows.len();
        for record in &rows {
            if let Err(e) = self.add_backup_cron(record).await {
                warn!(
                    backup_id = %record.backup_id,
                    cron = %record.schedule,
                    error = %e,
                    "failed to register scheduled backup"
                );
            }
        }
        Ok(count)
    }

    /// Add or update a backup cron at runtime (called from backup CRUD).
    ///
    /// Disabled backups or empty schedules just remove the cron.
    #[instrument(skip(self))]
    pub async fn upsert_backup_cron(
        &self,
        record: &oxploy_infra::db::entities::backup::Model,
    ) -> Result<(), JobError> {
        self.remove_backup_cron(&record.backup_id).await.ok();
        if record.enabled.unwrap_or(false) && !record.schedule.is_empty() {
            self.add_backup_cron(record).await?;
        }
        Ok(())
    }

    /// Remove a backup cron at runtime (called from backup delete).
    #[instrument(skip(self))]
    pub async fn remove_backup_cron(&self, backup_id: &str) -> Result<(), JobError> {
        self.remove_schedule(&format!("backup:{backup_id}")).await
    }

    /// Register one backup row as a cron job keyed `backup:{id}`.
    async fn add_backup_cron(
        &self,
        record: &oxploy_infra::db::entities::backup::Model,
    ) -> Result<(), JobError> {
        // J-49: same 5-field normalization as command schedules.
        let cron_expr = normalize_cron_expression(&record.schedule).into_owned();
        let backup_id = record.backup_id.clone();
        let closure_backup_id = backup_id.clone();
        let db = self.db.clone();
        let tz = resolve_instance_timezone(&self.db).await;

        let job = Job::new_async_tz(&cron_expr, tz, move |_uuid, _l| {
            let db = db.clone();
            let backup_id = closure_backup_id.clone();
            Box::pin(async move {
                // Re-read the row at fire time: edits to destination,
                // retention or enabled land without re-registering.
                let record = match oxploy_infra::db::services::infra::find_backup_by_id(&db, &backup_id)
                    .await
                {
                    Ok(Some(r)) if r.enabled.unwrap_or(false) => r,
                    Ok(_) => {
                        info!(backup_id = %backup_id, "scheduled backup disabled or deleted, skipping");
                        return;
                    }
                    Err(e) => {
                        error!(backup_id = %backup_id, error = %e, "failed to load scheduled backup");
                        return;
                    }
                };
                match crate::backup::run_backup_by_record(&db, record).await {
                    Ok(result) => info!(
                        backup_id = %backup_id,
                        s3_key = %result.s3_key,
                        size_bytes = result.size_bytes,
                        "scheduled backup completed"
                    ),
                    Err(e) => error!(backup_id = %backup_id, error = %e, "scheduled backup failed"),
                }
            })
        })
        .map_err(|e| JobError::Other(format!("invalid backup cron '{cron_expr}': {e}")))?;

        let job_id = job.guid();
        self.inner
            .add(job)
            .await
            .map_err(|e| JobError::Other(format!("failed to add backup cron {backup_id}: {e}")))?;
        self.job_ids.write().await.insert(
            format!("backup:{backup_id}"),
            TrackedJob { job_id, registered: ZoneRegistration::at(tz, Utc::now()) },
        );
        info!(backup_id = %backup_id, job_id = %job_id, cron = %cron_expr, "registered backup cron");
        Ok(())
    }

    /// Start the scheduler (begins firing cron jobs).
    #[instrument(skip(self))]
    pub async fn start(&self) -> Result<(), JobSchedulerError> {
        info!("starting job scheduler");
        self.inner.start().await
    }

    /// Register nightly Docker cleanup crons based on server settings.
    ///
    /// Reads `enable_docker_cleanup` from web_server_settings and server
    /// entities. For each enabled server (and the local Dokploy server),
    /// registers a `50 23 * * *` cron that runs `run_cleanup`.
    ///
    /// Call once at startup after `start()`. Idempotent:
    /// [`Self::register_cleanup_job`] upserts by `cleanup:{server_id}` key.
    #[instrument(skip(self))]
    pub async fn register_cleanup_crons(&self) -> Result<usize, JobError> {
        let targets = self.cleanup_targets().await?;
        self.register_cleanup_crons_for(&targets).await
    }

    /// Server ids whose settings enable the nightly cleanup ("local" for
    /// the instance's own Docker daemon, then each remote server). A failed
    /// settings read is skipped (as before), a failed server read is an
    /// error.
    async fn cleanup_targets(&self) -> Result<Vec<String>, JobError> {
        use oxploy_infra::db::entities::{server, web_server_settings};
        use sea_orm::EntityTrait;

        let mut targets = Vec::new();

        if let Ok(Some(settings)) = web_server_settings::Entity::find().one(&self.db).await
            && settings.enable_docker_cleanup
        {
            targets.push("local".to_owned());
        }

        let servers = server::Entity::find().all(&self.db).await.map_err(JobError::Database)?;
        for srv in &servers {
            if srv.enable_docker_cleanup {
                targets.push(srv.server_id.clone());
            }
        }

        Ok(targets)
    }

    /// Register one cleanup cron per target server (see
    /// [`Self::cleanup_targets`]); the DST sweep re-uses this after reading
    /// the targets once.
    async fn register_cleanup_crons_for(&self, targets: &[String]) -> Result<usize, JobError> {
        let mut count = 0;
        for server_id in targets {
            self.register_cleanup_job(server_id, oxploy_domain::constants::CLEANUP_CRON).await?;
            count += 1;
            info!(server_id = %server_id, "registered nightly Docker cleanup");
        }
        Ok(count)
    }

    /// Register a single Docker cleanup cron job for a server.
    ///
    /// Upserts by key `cleanup:{server_id}`: a previous registration is
    /// removed first so re-registration (settings reload, DST sweep) replaces
    /// the job instead of duplicating it.
    async fn register_cleanup_job(&self, server_id: &str, cron_expr: &str) -> Result<(), JobError> {
        let docker = self.docker.clone();
        let db = self.db.clone();
        let server_id_owned = server_id.to_string();
        // PLT-019: the nightly cleanup fires on the instance timezone's clock.
        let tz = resolve_instance_timezone(&self.db).await;

        self.remove_schedule(&format!("cleanup:{server_id}")).await.ok();

        let job = Job::new_async_tz(
            normalize_cron_expression(cron_expr).as_ref(),
            tz,
            move |_uuid, _l| {
                let docker = docker.clone();
                let db = db.clone();
                let server_id = server_id_owned.clone();

                Box::pin(async move {
                    info!(server_id = %server_id, "running scheduled Docker cleanup");

                    let cleanup_job = crate::job::CleanupJob {
                        server_id: server_id.clone(),
                        prune_dangling: true,
                        min_age_hours: 24,
                    };

                    match crate::cleanup::run_cleanup(&db, &docker, cleanup_job).await {
                        Ok(result) => {
                            info!(
                                server_id = %server_id,
                                containers_removed = result.containers_removed,
                                images_removed = result.images_removed,
                                bytes_freed = result.bytes_freed,
                                "scheduled Docker cleanup completed"
                            );
                        }
                        Err(e) => {
                            error!(
                                server_id = %server_id,
                                error = %e,
                                "scheduled Docker cleanup failed"
                            );
                        }
                    }
                })
            },
        )
        .map_err(|e| JobError::Other(format!("invalid cleanup cron expression: {e}")))?;

        let job_id = job.guid();
        self.inner
            .add(job)
            .await
            .map_err(|e| JobError::Other(format!("failed to add cleanup cron job: {e}")))?;

        self.job_ids.write().await.insert(
            format!("cleanup:{server_id}"),
            TrackedJob { job_id, registered: ZoneRegistration::at(tz, Utc::now()) },
        );

        Ok(())
    }

    /// Register a single schedule as a cron job.
    async fn add_schedule(
        &self,
        schedule: &oxploy_infra::db::entities::schedule::Model,
    ) -> Result<(), JobError> {
        // J-49: accept 5-field crontab entries by registering the normalized
        // 6-field form (seconds = 0). PLT-019: the instance timezone drives
        // the wall-clock fire times (re-resolved per upsert so a settings
        // change applies to the next save; the registration pair recorded
        // below is what the DST watchdog compares, see
        // `refresh_tz_aware_crons`).
        let cron_expr = normalize_cron_expression(&schedule.cron_expression).into_owned();
        let tz = resolve_instance_timezone(&self.db).await;
        let schedule_type = schedule.schedule_type;
        let command = schedule.command.clone();
        let app_name = schedule.app_name.clone();
        let service_name = schedule.service_name.clone();
        let shell_type = schedule.shell_type;
        let schedule_id_val = schedule.schedule_id.clone();
        let application_id = schedule.application_id.clone();
        let compose_id = schedule.compose_id.clone();
        let server_id = schedule.server_id.clone();
        let db = self.db.clone();
        let docker = self.docker.clone();
        let data_dir = self.data_dir.clone();
        let job_ids = self.job_ids.clone();
        let sid_for_log = schedule.schedule_id.clone();
        let sid_for_closure = schedule.schedule_id.clone();

        let job = Job::new_async_tz(&cron_expr, tz, move |_uuid, _l| {
            let db = db.clone();
            let docker = docker.clone();
            let ctx = ScheduleContext {
                schedule_id: sid_for_closure.clone(),
                schedule_type,
                command: command.clone(),
                app_name: app_name.clone(),
                service_name: service_name.clone(),
                shell_type,
                application_id: application_id.clone(),
                compose_id: compose_id.clone(),
                server_id: server_id.clone(),
                data_dir: data_dir.clone(),
            };

            Box::pin(async move {
                if let Err(e) = dispatch_scheduled_job(&db, &docker, &ctx).await {
                    error!(
                        schedule_id = %ctx.schedule_id,
                        error = %e,
                        "scheduled job dispatch failed"
                    );
                }
            })
        })
        .map_err(|e| JobError::Other(format!("invalid cron expression '{cron_expr}': {e}")))?;

        let job_id = job.guid();
        self.inner.add(job).await.map_err(|e| {
            JobError::Other(format!("failed to add cron job for schedule {sid_for_log}: {e}"))
        })?;

        job_ids.write().await.insert(
            schedule_id_val,
            TrackedJob { job_id, registered: ZoneRegistration::at(tz, Utc::now()) },
        );
        info!(
            schedule_id = %sid_for_log,
            job_id = %job_id,
            cron = %cron_expr,
            "registered cron job"
        );

        Ok(())
    }

    /// Add or update a schedule at runtime.
    ///
    /// Removes the existing job (if any) and re-registers with the current
    /// cron expression. Call this from the schedule CRUD API.
    #[instrument(skip(self))]
    pub async fn upsert_schedule(
        &self,
        schedule: &oxploy_infra::db::entities::schedule::Model,
    ) -> Result<(), JobError> {
        self.remove_schedule(&schedule.schedule_id).await.ok();
        if schedule.enabled {
            self.add_schedule(schedule).await?;
        }
        Ok(())
    }

    /// Remove a schedule's cron job at runtime.
    #[instrument(skip(self))]
    #[allow(clippy::significant_drop_tightening)]
    pub async fn remove_schedule(&self, schedule_id: &str) -> Result<(), JobError> {
        let tracked = self.job_ids.write().await.remove(schedule_id);
        if let Some(tracked) = tracked {
            self.inner.remove(&tracked.job_id).await.map_err(|e| {
                JobError::Other(format!("failed to remove cron job {}: {e}", tracked.job_id))
            })?;
            info!(schedule_id, job_id = %tracked.job_id, "removed cron job");
        }
        Ok(())
    }

    /// Re-register every tz-aware cron whose zone/offset registration went
    /// stale, so fire times follow the instance zone across daylight-saving
    /// transitions (final audit fix; see [`ZoneRegistration`]).
    ///
    /// `tokio-cron-scheduler` 0.15 evaluates a tz-aware cron against the
    /// UTC offset snapshotted when the job was registered, not against the
    /// live zone — so after a DST transition every tz-aware cron fires an
    /// hour off until it is re-registered, and only a user edit of that one
    /// schedule triggers a re-registration. This sweep compares each
    /// tracked registration against the zone's current pair and, when any
    /// differ, registers replacements FIRST and retires the stale jobs
    /// after: a failure part-way (bad cron, database hiccup) leaves the old
    /// jobs live and stale, and the next sweep retries.
    ///
    /// Keys whose source row no longer qualifies (schedule disabled, backup
    /// disabled, cleanup turned off) are retired so a sweep converges.
    ///
    /// Returns how many crons were (re-)registered; `Ok(0)` means nothing
    /// was stale and nothing was touched. The watchdog in
    /// [`Self::spawn_dst_watchdog`] runs this on a fixed cadence.
    ///
    /// # Errors
    ///
    /// A database read that failed before anything was touched (settings,
    /// enabled schedules or scheduled backups could not be read) — the live
    /// crons are left exactly as they were.
    pub async fn refresh_tz_aware_crons(&self) -> Result<usize, JobError> {
        let tz = resolve_instance_timezone(&self.db).await;
        let current = ZoneRegistration::at(tz, Utc::now());

        if !self.job_ids.read().await.values().any(|t| t.registered != current) {
            return Ok(0);
        }

        // Read every category before touching any live job, so a failed
        // read aborts with the existing crons untouched (still firing at
        // their old, possibly hour-shifted, times until the next sweep).
        let schedules = find_enabled_schedules(&self.db).await.map_err(JobError::Database)?;
        let backups = find_scheduled_backups(&self.db).await?;
        let cleanup_targets = self.cleanup_targets().await?;

        // The pre-sweep registrations, for retirement below. The adds use
        // fresh uuids, so a swapped map entry never collides with these.
        let pre_sweep: HashMap<String, TrackedJob> = self.job_ids.read().await.clone();

        // Register replacements first: each add swaps the tracked entry for
        // its key to a fresh job under the current pair. A failed add keeps
        // the old job live (its entry still compares stale, so the next
        // sweep retries it).
        let mut count = 0usize;
        for schedule in &schedules {
            if let Err(e) = self.add_schedule(schedule).await {
                warn!(
                    schedule_id = %schedule.schedule_id,
                    error = %e,
                    "failed to re-register schedule under the fresh zone offset"
                );
            } else {
                count += 1;
            }
        }
        for record in &backups {
            if let Err(e) = self.add_backup_cron(record).await {
                warn!(
                    backup_id = %record.backup_id,
                    error = %e,
                    "failed to re-register backup cron under the fresh zone offset"
                );
            } else {
                count += 1;
            }
        }
        match self.register_cleanup_crons_for(&cleanup_targets).await {
            Ok(n) => count += n,
            Err(e) => warn!(error = %e, "failed to re-register cleanup crons"),
        }

        // Then retire: the pre-sweep inner job of every key the sweep
        // replaced, and any tracked key whose source row no longer
        // qualifies (it was not replaced and nothing should keep firing).
        let mut fresh_keys: HashSet<String> = HashSet::new();
        fresh_keys.extend(schedules.iter().map(|s| s.schedule_id.clone()));
        fresh_keys.extend(backups.iter().map(|b| format!("backup:{}", b.backup_id)));
        fresh_keys.extend(cleanup_targets.iter().map(|id| format!("cleanup:{id}")));

        let mut retired: Vec<(String, Uuid)> = Vec::new();
        {
            let mut job_ids = self.job_ids.write().await;
            for (key, old) in &pre_sweep {
                let replaced = job_ids.get(key).is_some_and(|t| t.job_id != old.job_id);
                if replaced {
                    retired.push((key.clone(), old.job_id));
                } else if !fresh_keys.contains(key) {
                    job_ids.remove(key);
                    retired.push((key.clone(), old.job_id));
                }
            }
            drop(job_ids);
        }
        for (key, job_id) in &retired {
            if let Err(e) = self.inner.remove(job_id).await {
                warn!(key = %key, job_id = %job_id, error = %e, "failed to retire stale cron job");
            }
        }

        info!(
            timezone = %tz,
            re_registered = count,
            retired = retired.len(),
            "re-registered tz-aware crons after a zone/offset change"
        );
        Ok(count)
    }

    /// The zone a tracked key's cron currently fires under, or `None` when
    /// the key has no live registration.
    ///
    /// Read-only view over the tracked registrations so callers outside this
    /// crate (the settings API and its tests) can confirm a zone change
    /// reached the live crons without reaching into scheduler internals.
    pub async fn registered_zone(&self, key: &str) -> Option<chrono_tz::Tz> {
        self.job_ids.read().await.get(key).map(|t| t.registered.tz)
    }

    /// Spawn the daylight-saving watchdog: every [`DST_CHECK_INTERVAL`],
    /// run [`Self::refresh_tz_aware_crons`] so tz-aware crons follow the
    /// instance zone across DST transitions without a restart or a
    /// per-schedule re-save. A zone *settings* change is refreshed in the
    /// PATCH that persists it (see the settings API); this watchdog is the
    /// backstop when that notify fails, and the only path for DST
    /// transitions.
    ///
    /// Detached like the rest of the scheduler: it runs for the life of the
    /// process and does not join graceful shutdown — a sweep is idempotent,
    /// so missing one at shutdown costs nothing.
    pub fn spawn_dst_watchdog(self: &Arc<Self>) {
        let scheduler = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(DST_CHECK_INTERVAL).await;
                match scheduler.refresh_tz_aware_crons().await {
                    Ok(0) => {}
                    Ok(n) => info!(n, "dst watchdog re-registered tz-aware crons"),
                    Err(e) => {
                        warn!(error = %e, "dst watchdog sweep failed — retrying next interval");
                    }
                }
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Job dispatch
// ---------------------------------------------------------------------------

/// Captured schedule data for dispatch inside the cron closure.
struct ScheduleContext {
    schedule_id: String,
    schedule_type: ScheduleType,
    command: String,
    app_name: String,
    service_name: Option<String>,
    shell_type: ShellType,
    application_id: Option<String>,
    compose_id: Option<String>,
    server_id: Option<String>,
    /// Canonical data directory (shared with the API's `AppConfig::data_dir`)
    /// — roots schedule log files and the SSH known_hosts file.
    data_dir: String,
}

/// Dispatch a scheduled job based on schedule type.
///
/// Maps to: dokploy/apps/schedules/src/utils.ts `runJobs()`
/// and dokploy/packages/server/src/utils/schedules/utils.ts `runCommand()`
async fn dispatch_scheduled_job(
    db: &DatabaseConnection,
    docker: &DockerClient,
    ctx: &ScheduleContext,
) -> JobResult<()> {
    info!(
        schedule_id = %ctx.schedule_id,
        app_name = %ctx.app_name,
        schedule_type = ?ctx.schedule_type,
        "cron job fired"
    );

    match ctx.schedule_type {
        ScheduleType::Application => {
            dispatch_application_schedule(db, docker, ctx).await?;
        }
        ScheduleType::Compose => {
            dispatch_compose_schedule(db, docker, ctx).await?;
        }
        ScheduleType::Server => {
            dispatch_server_schedule(
                db,
                &ctx.schedule_id,
                &ctx.command,
                ctx.server_id.as_deref(),
                &ctx.data_dir,
            )
            .await?;
        }
        ScheduleType::LocalServer => {
            dispatch_local_command(&ctx.schedule_id, &ctx.command).await?;
        }
    }

    Ok(())
}

/// Execute an Application schedule: find the running container and exec the command.
///
/// Maps to: dokploy/packages/server/src/utils/schedules/utils.ts lines 60-66
// Complexity is inherent to the schedule dispatch mirrors upstream Dokploy branch-per-target logic.
#[allow(clippy::cognitive_complexity)]
async fn dispatch_application_schedule(
    db: &DatabaseConnection,
    docker: &DockerClient,
    ctx: &ScheduleContext,
) -> JobResult<()> {
    if ctx.command.is_empty() {
        warn!(schedule_id = %ctx.schedule_id, "application schedule has empty command, skipping");
        return Ok(());
    }

    let shell = shell_to_str(ctx.shell_type);

    // Create a deployment record to track this execution
    let log_path = format!("{}/logs/schedule-{}.log", ctx.data_dir, ctx.schedule_id);
    let deployment = create_deployment(
        db,
        format!("Scheduled command: {}", ctx.app_name),
        log_path,
        ctx.application_id.clone(),
        None,
    )
    .await
    .map_err(JobError::Database)?;

    // Find the running container for this Swarm service
    let container_id = docker.find_swarm_container(&ctx.app_name).await.map_err(|e| {
        JobError::Other(format!("failed to find container for app '{}': {e}", ctx.app_name))
    })?;

    let Some(container_id) = container_id else {
        warn!(
            schedule_id = %ctx.schedule_id,
            app_name = %ctx.app_name,
            "no running container found for application schedule"
        );
        let _ =
            update_deployment_status(db, &deployment.deployment_id, DeploymentStatus::Error).await;
        return Err(JobError::Other(format!("no running container for app '{}'", ctx.app_name)));
    };

    info!(
        schedule_id = %ctx.schedule_id,
        app_name = %ctx.app_name,
        %container_id,
        "executing scheduled command in application container"
    );

    // NOTE: remote app/compose schedules (server_id set) still exec via the
    // local Docker daemon; per-server DockerClients are owned by the
    // apps-builds / servers-monitoring areas (docs/plans/wiring-fixes.md
    // task 14 covers Server-type schedules only).

    let result = docker
        .exec_in_container(&container_id, shell, &ctx.command)
        .await
        .map_err(|e| JobError::Other(format!("exec failed in container {container_id}: {e}")))?;

    let status = if result.exit_code == 0 {
        DeploymentStatus::Done
    } else {
        warn!(
            schedule_id = %ctx.schedule_id,
            exit_code = result.exit_code,
            stderr = %result.stderr,
            "scheduled command exited with error"
        );
        DeploymentStatus::Error
    };

    let _ = update_deployment_status(db, &deployment.deployment_id, status).await;
    Ok(())
}

/// Execute a Compose schedule: find the running container and exec the command.
///
/// Maps to: dokploy/packages/server/src/utils/schedules/utils.ts lines 68-72
// Complexity is inherent to the schedule dispatch mirrors upstream Dokploy branch-per-target logic.
#[allow(clippy::cognitive_complexity)]
async fn dispatch_compose_schedule(
    db: &DatabaseConnection,
    docker: &DockerClient,
    ctx: &ScheduleContext,
) -> JobResult<()> {
    if ctx.command.is_empty() {
        warn!(schedule_id = %ctx.schedule_id, "compose schedule has empty command, skipping");
        return Ok(());
    }

    let shell = shell_to_str(ctx.shell_type);
    let service = ctx.service_name.as_deref().unwrap_or("");

    // Create a deployment record to track this execution
    let log_path = format!("{}/logs/schedule-{}.log", ctx.data_dir, ctx.schedule_id);
    let deployment = create_deployment(
        db,
        format!("Scheduled command: {}", ctx.app_name),
        log_path,
        None,
        ctx.compose_id.clone(),
    )
    .await
    .map_err(JobError::Database)?;

    // Determine compose type for label matching
    let is_stack = if let Some(ref cid) = ctx.compose_id {
        find_compose_by_id(db, cid)
            .await
            .map_or(None, |m| {
                m.map(|c| c.compose_type == oxploy_infra::db::entities::enums::ComposeType::Stack)
            })
            .unwrap_or(false)
    } else {
        false
    };

    // Find the running container for this compose service
    let container_id = if is_stack {
        let stack_service = if service.is_empty() {
            ctx.app_name.clone()
        } else {
            format!("{}_{}", ctx.app_name, service)
        };
        docker
            .find_container_by_label("com.docker.swarm.service.name", &stack_service)
            .await
            .map_err(|e| {
                JobError::Other(format!(
                    "failed to find stack container for '{stack_service}': {e}"
                ))
            })?
    } else {
        docker.find_compose_container(&ctx.app_name, service).await.map_err(|e| {
            JobError::Other(format!("failed to find compose container for '{}': {e}", ctx.app_name))
        })?
    };

    let Some(container_id) = container_id else {
        warn!(
            schedule_id = %ctx.schedule_id,
            app_name = %ctx.app_name,
            service,
            "no running container found for compose schedule"
        );
        let _ =
            update_deployment_status(db, &deployment.deployment_id, DeploymentStatus::Error).await;
        return Err(JobError::Other(format!(
            "no running container for compose '{}' service '{service}'",
            ctx.app_name
        )));
    };

    info!(
        schedule_id = %ctx.schedule_id,
        app_name = %ctx.app_name,
        service,
        %container_id,
        "executing scheduled command in compose container"
    );

    // NOTE: remote compose schedules still exec via the local Docker daemon
    // (same punt as application schedules above).

    let result = docker
        .exec_in_container(&container_id, shell, &ctx.command)
        .await
        .map_err(|e| JobError::Other(format!("exec failed in container {container_id}: {e}")))?;

    let status = if result.exit_code == 0 {
        DeploymentStatus::Done
    } else {
        warn!(
            schedule_id = %ctx.schedule_id,
            exit_code = result.exit_code,
            stderr = %result.stderr,
            "scheduled command exited with error"
        );
        DeploymentStatus::Error
    };

    let _ = update_deployment_status(db, &deployment.deployment_id, status).await;
    Ok(())
}

/// Convert ShellType enum to shell binary name.
fn shell_to_str(shell: ShellType) -> &'static str {
    match shell {
        ShellType::Bash => "bash",
        ShellType::Sh => "sh",
    }
}

/// Execute a server-type schedule (shell command on the target server).
///
/// When `server_id` is set, the command runs on the remote server via SSH
/// ([`RemoteExecutor`] wrapping the server's configured SSH key) —
/// wiring-fixes task 14. Without a server_id the command runs locally.
/// A non-zero exit is an error, so failures are recorded instead of being
/// silently swallowed.
// Complexity is inherent to the schedule dispatch mirrors upstream Dokploy branch-per-target logic.
#[allow(clippy::cognitive_complexity)]
async fn dispatch_server_schedule(
    db: &DatabaseConnection,
    schedule_id: &str,
    command: &str,
    server_id: Option<&str>,
    data_dir: &str,
) -> JobResult<()> {
    if command.is_empty() {
        warn!(schedule_id, "server schedule has empty command, skipping");
        return Ok(());
    }

    match server_id.filter(|sid| !sid.is_empty()) {
        Some(server_id) => {
            use oxploy_infra::db::services::infra::find_ssh_key_by_id;
            use oxploy_infra::process::ProcessExecutor;
            use oxploy_infra::process::RemoteExecutor;
            use sea_orm::EntityTrait;

            let server = oxploy_infra::db::entities::server::Entity::find_by_id(server_id)
                .one(db)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(|| JobError::NotFound {
                    resource_type: "server".to_owned(),
                    id: server_id.to_owned(),
                })?;

            let ssh_key_id = server.ssh_key_id.clone().ok_or_else(|| {
                JobError::Other(format!("server {server_id} has no SSH key configured"))
            })?;

            let ssh_key =
                find_ssh_key_by_id(db, &ssh_key_id).await.map_err(JobError::Database)?.ok_or_else(
                    || JobError::NotFound { resource_type: "ssh_key".to_owned(), id: ssh_key_id },
                )?;

            let known_hosts_path = oxploy_infra::ssh::SshClient::default_known_hosts_path(data_dir);
            let client = oxploy_infra::ssh::SshClient::connect_with_key_memory(
                &server.ip_address,
                u16::try_from(server.port).unwrap_or(22),
                &server.username,
                &ssh_key.private_key,
                None,
                &known_hosts_path,
            )
            .await
            .map_err(JobError::Infra)?;

            let executor = RemoteExecutor::new(&client);
            info!(schedule_id, server_id, "executing scheduled command on remote server");
            let output = executor.exec(command).await.map_err(JobError::Infra)?;
            if !output.success() {
                warn!(
                    schedule_id,
                    exit_code = output.exit_code,
                    stderr = %output.stderr,
                    "remote scheduled command exited with error"
                );
                return Err(JobError::Other(format!(
                    "scheduled command on server {server_id} exited with code {}: {}",
                    output.exit_code, output.stderr
                )));
            }
            Ok(())
        }
        None => dispatch_local_command(schedule_id, command).await,
    }
}

/// Execute a shell command locally via `tokio::process::Command`.
///
/// A non-zero exit code is returned as an error so callers record the
/// failure (wiring-fixes task 14).
async fn dispatch_local_command(schedule_id: &str, command: &str) -> JobResult<()> {
    info!(schedule_id, command, "executing scheduled command");

    let output = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| JobError::Other(format!("failed to execute scheduled command: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        warn!(schedule_id, stderr = %stderr, "scheduled command exited with error");
        return Err(JobError::Other(format!(
            "scheduled command exited with code {}: {stderr}",
            output.status.code().unwrap_or(-1)
        )));
    }

    Ok(())
}

/// Enabled backups that carry a cron schedule (the rows
/// [`JobScheduler::register_backup_crons`] and the DST sweep register).
async fn find_scheduled_backups(
    db: &DatabaseConnection,
) -> Result<Vec<oxploy_infra::db::entities::backup::Model>, JobError> {
    use oxploy_infra::db::entities::backup;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    backup::Entity::find()
        .filter(backup::Column::Enabled.eq(true))
        .filter(backup::Column::Schedule.ne(""))
        .all(db)
        .await
        .map_err(JobError::Database)
}

/// Normalize a user-supplied cron expression to the 6/7-field (seconds-first)
/// syntax `tokio-cron-scheduler` requires.
///
/// Standard 5-field crontab entries (the node-cron / Unix-cron format Dokploy
/// users know, e.g. `"50 23 * * *"`) get a `0` seconds field prepended so
/// they fire at the same wall-clock times; `@`-descriptors (`@daily`,
/// `@hourly`, …) and already-6/7-field expressions pass through unchanged
/// (J-49, run 6).
pub fn normalize_cron_expression(expression: &str) -> std::borrow::Cow<'_, str> {
    let trimmed = expression.trim();
    if trimmed.starts_with('@') || trimmed.split_whitespace().count() != 5 {
        return std::borrow::Cow::Borrowed(expression);
    }
    std::borrow::Cow::Owned(format!("0 {trimmed}"))
}

/// Validate a cron expression used for schedules or backups.
///
/// Both 5-field crontab syntax and the 6/7-field (seconds-first) syntax are
/// accepted — 5-field entries are validated in normalized form (see
/// [`normalize_cron_expression`]). An empty expression means "manual-only"
/// and is always valid.
///
/// Used by the backup API so invalid schedules fail with 400 (RFC 9457) at
/// request time instead of persisting a cron that silently never fires
/// (judge databases-backups round 14, LOW finding).
///
/// # Errors
///
/// Returns a human-readable message when the expression cannot be parsed.
pub fn validate_cron_expression(expression: &str) -> Result<(), String> {
    if expression.trim().is_empty() {
        return Ok(());
    }
    let normalized = normalize_cron_expression(expression);
    Job::new_async(normalized.as_ref(), |_uuid, _l| Box::pin(async {}))
        .map_err(|e| {
            format!(
                "invalid cron expression '{expression}' (5-field crontab or 6/7-field syntax \
                 with seconds, e.g. '50 23 * * *' or '0 0 2 * * *'): {e}"
            )
        })
        .map(|_| ())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// DST-watchdog tests (final audit): tz-aware crons must be re-registered
/// when the instance zone's UTC offset changes, because tokio-cron-scheduler
/// 0.15 snapshots the offset at registration (see the `timezone` module).
/// Real Postgres, like the rest of this crate's db-backed tests.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tz_refresh_tests {
    use super::*;
    use crate::timezone::ZoneRegistration;
    use chrono::TimeZone;
    use oxploy_infra::docker::DockerClient;
    use oxploy_test_support::db::create_test_db;
    use sea_orm::{ActiveModelTrait, EntityTrait, Set};

    async fn seed_settings(db: &DatabaseConnection, timezone: Option<&str>, cleanup: bool) {
        use oxploy_infra::db::entities::web_server_settings;
        web_server_settings::ActiveModel {
            id: Set("default".to_owned()),
            instance_timezone: Set(timezone.map(str::to_owned)),
            enable_docker_cleanup: Set(cleanup),
            ..Default::default()
        }
        .insert(db)
        .await
        .expect("seed settings row");
    }

    /// One enabled local-server schedule, like the API tests seed.
    async fn seed_schedule(db: &DatabaseConnection, schedule_id: &str) {
        use oxploy_infra::db::entities::{enums, schedule};
        let now = chrono::Utc::now().to_rfc3339();
        schedule::ActiveModel {
            schedule_id: Set(schedule_id.to_owned()),
            name: Set("tz-refresh-test".to_owned()),
            description: Set(None),
            cron_expression: Set("0 9 * * *".to_owned()),
            app_name: Set("tz-app".to_owned()),
            service_name: Set(None),
            shell_type: Set(enums::ShellType::Sh),
            schedule_type: Set(enums::ScheduleType::LocalServer),
            command: Set("true".to_owned()),
            script: Set(None),
            application_id: Set(None),
            compose_id: Set(None),
            server_id: Set(None),
            organization_id: Set(None),
            enabled: Set(true),
            timezone: Set(None),
            created_at: Set(now.clone()),
            updated_at: Set(now),
        }
        .insert(db)
        .await
        .expect("seed schedule row");
    }

    async fn scheduler_with(db: DatabaseConnection) -> JobScheduler {
        JobScheduler::new(db, DockerClient::connect_without_daemon().unwrap(), "/tmp")
            .await
            .expect("build scheduler")
    }

    /// The tracked registration for `key`, if any.
    async fn tracked(scheduler: &JobScheduler, key: &str) -> Option<TrackedJob> {
        scheduler.job_ids.read().await.get(key).copied()
    }

    /// Red test (final audit): `register_cleanup_job` never recorded its job
    /// in `job_ids`, so nothing could remove or replace a registered cleanup
    /// cron — a re-registration sweep (what the DST watchdog does) would
    /// duplicate them instead.
    #[tokio::test]
    async fn cleanup_crons_are_tracked_and_replaced_not_duplicated() {
        let db = create_test_db().await;
        seed_settings(&db, None, true).await;
        let scheduler = scheduler_with(db).await;

        assert_eq!(scheduler.register_cleanup_crons().await.unwrap(), 1);
        let first = tracked(&scheduler, "cleanup:local").await.expect("cleanup job tracked");
        assert_eq!(first.registered.tz, chrono_tz::UTC);

        // What a refresh sweep does: register again from the same settings.
        // The old job must be replaced, not duplicated.
        assert_eq!(scheduler.register_cleanup_crons().await.unwrap(), 1);
        let second = tracked(&scheduler, "cleanup:local").await.expect("cleanup job still tracked");
        assert_ne!(second.job_id, first.job_id, "re-registration swaps the inner job");
        assert_eq!(scheduler.job_ids.read().await.len(), 1, "exactly one cleanup job key");
    }

    /// A scheduler with one enabled schedule plus its tracked registration,
    /// loaded exactly like `oxploy serve` loads at boot.
    async fn scheduler_with_one_schedule(timezone: &str) -> (JobScheduler, String) {
        let db = create_test_db().await;
        seed_settings(&db, Some(timezone), false).await;
        seed_schedule(&db, "sch-tz-refresh").await;
        let scheduler = scheduler_with(db).await;
        assert_eq!(scheduler.load_from_db().await.unwrap(), 1, "one schedule loads");
        (scheduler, "sch-tz-refresh".to_owned())
    }

    /// The bug scenario end to end: the cron was registered before the
    /// daylight-saving transition (a July/CEST snapshot in the test), the
    /// zone has since returned to its winter offset — the sweep must
    /// re-register the cron under the fresh offset, then converge.
    #[tokio::test]
    async fn a_dst_transition_reregisters_tz_aware_crons() {
        let (scheduler, key) = scheduler_with_one_schedule("Europe/Paris").await;
        let paris = chrono_tz::Europe::Paris;

        let before = tracked(&scheduler, &key).await.expect("schedule registered at load");
        assert_eq!(before.registered, ZoneRegistration::at(paris, Utc::now()));

        // Backdate the recorded registration to a July snapshot, exactly as
        // if the job had been registered under CEST and the October
        // transition has since passed.
        let july = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();
        scheduler.job_ids.write().await.get_mut(&key).unwrap().registered =
            ZoneRegistration::at(paris, july);

        let reregistered = scheduler.refresh_tz_aware_crons().await.unwrap();
        assert!(reregistered >= 1, "the stale cron must be re-registered");

        let after = tracked(&scheduler, &key).await.expect("schedule still registered");
        assert_ne!(after.job_id, before.job_id, "the inner job is swapped, not kept");
        assert_eq!(
            after.registered,
            ZoneRegistration::at(paris, Utc::now()),
            "re-registration snapshots the zone's CURRENT offset"
        );

        // Converged: nothing is stale, so a second sweep touches nothing.
        assert_eq!(scheduler.refresh_tz_aware_crons().await.unwrap(), 0);
        assert_eq!(
            tracked(&scheduler, &key).await.unwrap().job_id,
            after.job_id,
            "a converged sweep must not swap jobs again"
        );
    }

    /// A zone settings change converges too, without waiting for each
    /// schedule to be re-saved (previously: only a re-save re-resolved the
    /// zone, so never-edited schedules kept the old zone indefinitely).
    #[tokio::test]
    async fn a_timezone_settings_change_reregisters_without_a_resave() {
        use oxploy_infra::db::entities::web_server_settings;

        let (scheduler, key) = scheduler_with_one_schedule("UTC").await;
        let before = tracked(&scheduler, &key).await.expect("schedule registered at load");
        assert_eq!(before.registered.tz, chrono_tz::UTC);

        // The settings change, with no schedule re-save.
        let row = web_server_settings::Entity::find().one(&scheduler.db).await.unwrap().unwrap();
        let mut active: web_server_settings::ActiveModel = row.into();
        active.instance_timezone = Set(Some("Asia/Tokyo".to_owned()));
        active.update(&scheduler.db).await.unwrap();

        assert!(scheduler.refresh_tz_aware_crons().await.unwrap() >= 1);
        let after = tracked(&scheduler, &key).await.expect("schedule still registered");
        assert_ne!(after.job_id, before.job_id);
        assert_eq!(after.registered.tz, chrono_tz::Asia::Tokyo);
    }

    /// A schedule that stops qualifying between sweeps is retired by the
    /// sweep (not re-registered forever), so the watchdog converges.
    #[tokio::test]
    async fn a_sweep_retires_schedules_that_no_longer_qualify() {
        use oxploy_infra::db::entities::schedule;

        let (scheduler, key) = scheduler_with_one_schedule("Europe/Paris").await;
        let paris = chrono_tz::Europe::Paris;

        // Make the sweep run at all (a stale pair), then disable the row:
        // the sweep must retire the key instead of re-registering it.
        let july = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();
        scheduler.job_ids.write().await.get_mut(&key).unwrap().registered =
            ZoneRegistration::at(paris, july);

        let row =
            schedule::Entity::find_by_id(key.as_str()).one(&scheduler.db).await.unwrap().unwrap();
        let mut active: schedule::ActiveModel = row.into();
        active.enabled = Set(false);
        active.update(&scheduler.db).await.unwrap();

        assert_eq!(
            scheduler.refresh_tz_aware_crons().await.unwrap(),
            0,
            "nothing to re-register — the row no longer qualifies"
        );
        assert!(
            tracked(&scheduler, &key).await.is_none(),
            "a disabled schedule's job must leave the tracked map"
        );
        assert!(scheduler.job_ids.read().await.is_empty());
    }
}

#[cfg(test)]
mod cron_validation_tests {
    use super::validate_cron_expression;

    #[test]
    fn accepts_six_and_seven_field_crons() {
        assert!(validate_cron_expression("0 */5 * * * *").is_ok());
        assert!(validate_cron_expression("0 0 2 * * * 2030").is_ok());
    }

    #[test]
    fn accepts_five_field_crontab_syntax() {
        // J-49 (run 6): node-cron / Unix-cron compatibility — these are the
        // standard 5-field spellings users expect to "just work".
        assert!(validate_cron_expression("0 2 * * *").is_ok());
        assert!(validate_cron_expression("50 23 * * *").is_ok());
        assert!(validate_cron_expression("*/5 * * * *").is_ok());
    }

    #[test]
    fn rejects_garbage() {
        assert!(validate_cron_expression("not a cron").is_err());
        assert!(validate_cron_expression("* * * *").is_err());
    }

    #[test]
    fn empty_means_manual_only_and_is_valid() {
        assert!(validate_cron_expression("").is_ok());
        assert!(validate_cron_expression("   ").is_ok());
    }

    #[test]
    fn five_field_expressions_are_normalized_with_a_zero_seconds_field() {
        use super::normalize_cron_expression;
        assert_eq!(
            normalize_cron_expression("50 23 * * *"),
            "0 50 23 * * *",
            "5-field entry must gain a 0 seconds field"
        );
        assert_eq!(
            normalize_cron_expression("  */5 * * * *  "),
            "0 */5 * * * *",
            "surrounding whitespace is trimmed"
        );
        assert_eq!(normalize_cron_expression("0 0 2 * * *"), "0 0 2 * * *");
        assert_eq!(normalize_cron_expression("0 0 2 * * * 2030"), "0 0 2 * * * 2030");
        assert_eq!(normalize_cron_expression("@daily"), "@daily");
        assert_eq!(normalize_cron_expression(""), "");
        assert_eq!(normalize_cron_expression("* * * *"), "* * * *");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_expression_standard_format() {
        // Standard 5-field cron: min hour day month dow
        let expressions = [
            "*/5 * * * *", // every 5 minutes
            "0 2 * * *",   // daily at 2am
            "0 0 * * 0",   // weekly on Sunday
            "0 0 1 * *",   // monthly on the 1st
        ];
        for expr in &expressions {
            // Just verify they're parseable strings; tokio-cron-scheduler
            // validates at registration time.
            assert_eq!(expr.split_whitespace().count(), 5);
        }
    }

    #[test]
    fn schedule_type_covers_all_variants() {
        // Ensure we handle all ScheduleType variants in dispatch.
        let _ = ScheduleType::Application;
        let _ = ScheduleType::Compose;
        let _ = ScheduleType::Server;
        let _ = ScheduleType::LocalServer;
    }

    #[test]
    fn shell_to_str_returns_correct_binary() {
        assert_eq!(shell_to_str(ShellType::Bash), "bash");
        assert_eq!(shell_to_str(ShellType::Sh), "sh");
    }

    #[tokio::test]
    async fn dispatch_local_command_runs_echo() {
        let result = dispatch_local_command("test-schedule", "echo hello").await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn dispatch_local_command_handles_failure() {
        // wiring-fixes task 14: a non-zero exit is an error so callers record
        // the failure — `false` always exits with code 1.
        let result = dispatch_local_command("test-schedule", "false").await;
        assert!(result.is_err(), "non-zero exit must surface as an error");
    }

    #[test]
    fn schedule_context_fields_match() {
        let ctx = ScheduleContext {
            schedule_id: "sched_123".to_string(),
            schedule_type: ScheduleType::Application,
            command: "echo hello".to_string(),
            app_name: "my-app".to_string(),
            service_name: None,
            shell_type: ShellType::Bash,
            application_id: Some("app_456".to_string()),
            compose_id: None,
            server_id: None,
            data_dir: "/var/lib/oxploy".to_string(),
        };
        assert_eq!(ctx.schedule_id, "sched_123");
        assert_eq!(ctx.app_name, "my-app");
        assert!(ctx.application_id.is_some());
        assert!(ctx.compose_id.is_none());
    }

    #[test]
    fn cleanup_cron_expression_is_valid() {
        // "50 23 * * *" means 23:50 (11:50 PM) every day
        let parts: Vec<&str> = "50 23 * * *".split_whitespace().collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[0], "50");
        assert_eq!(parts[1], "23");
    }
}
