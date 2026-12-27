//! Cleanup job logic for pruning old Docker resources.
//!
//! Maps to: dokploy/packages/server/src/services/cleanup.ts
//!           dokploy/packages/server/src/utils/docker/utils.ts
//!
//! Performs:
//! 1. Removal of old application images (based on label filtering)
//! 2. Removal of stopped containers for a specific app
//! 3. Pruning dangling (untagged) images
//!
//! The nightly cleanup of a server is a `cleanup` job on the queue
//! ([`queue`](crate::queue)): [`enqueue_scheduled`] puts it there and
//! [`run_cleanup`] is what the worker runs.

use std::collections::HashSet;

use sea_orm::sea_query::Condition;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, Set,
};
use time::OffsetDateTime;
use tracing::{debug, info, instrument, warn};

use bollard::models::{ContainerSummary, ContainerSummaryStateEnum, ImageSummary};
use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
use oxploy_infra::db::entities::{docker_cleanup_execution, job as job_entity};
use oxploy_infra::db::services::core::generate_id;
use oxploy_infra::db::services::infra::find_all_rollback_images;
use oxploy_infra::docker::DockerClient;
use oxploy_infra::server::{ServerContext, is_local_server_id};

use crate::JobResult;
use crate::job::{CleanupJob, CleanupResult, CleanupTrigger};
use crate::queue::{self, Actor, NewJob, QueueError};
use crate::server_health;

/// Maximum cleanup execution history rows kept per server.
pub const KEEP_CLEANUP_EXECUTIONS: u64 = 200;

/// Age after which a running execution with no linked queue job is marked failed.
const INTERRUPTED_EXECUTION_AGE: time::Duration = time::Duration::hours(1);

/// Message recorded when a running cleanup execution loses its worker.
const INTERRUPTED_MESSAGE: &str = "Docker cleanup was interrupted before it finished.";

/// Summary returned by [`prune_unused_images_preserving_rollbacks`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImagePruneSummary {
    /// Number of non-retained Oxploy images removed.
    pub images_removed: usize,
    /// Total disk space reclaimed in bytes (best-effort estimate + Docker prune output).
    pub space_reclaimed_bytes: i64,
}

// ---------------------------------------------------------------------------
// Main cleanup entry point
// ---------------------------------------------------------------------------

/// Put the nightly cleanup of `server_id` on the queue, started by its cron as a `schedule` actor,
/// and return the id of the job, or the error of [`queue::enqueue`] when it cannot be written.
#[instrument(skip_all, fields(server_id))]
pub async fn enqueue_scheduled(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<String, QueueError> {
    let job = CleanupJob {
        server_id: server_id.to_owned(),
        prune_dangling: true,
        min_age_hours: 24,
        trigger: CleanupTrigger::Schedule,
        force: false,
        delete_unused_volumes: false,
        delete_unused_networks: false,
    };
    let new_job = NewJob::new(
        JobKind::Cleanup,
        &job,
        Some(server_id),
        Actor::Schedule(server_id.to_owned()),
    )?
    .target("cleanup:schedule");
    let queued = queue::enqueue(db, new_job).await?;
    Ok(queued.id)
}

/// Put a disk-threshold cleanup of `server_id` on the queue (SRV-018).
///
/// # Errors
///
/// Returns [`QueueError`] when the job row cannot be written.
#[instrument(skip_all, fields(server_id))]
pub async fn enqueue_threshold_cleanup(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<String, QueueError> {
    let canonical = server_health::canonical_server_id(Some(server_id));
    let health = server_health::get_health(db, &canonical)
        .await
        .unwrap_or_else(|_| server_health::default_health_model(&canonical));
    let job = CleanupJob {
        server_id: canonical.clone(),
        prune_dangling: true,
        min_age_hours: 24,
        trigger: CleanupTrigger::Threshold,
        force: true,
        delete_unused_volumes: health.delete_unused_volumes,
        delete_unused_networks: health.delete_unused_networks,
    };
    let new_job = NewJob::new(JobKind::Cleanup, &job, Some(&canonical), Actor::System)?
        .target("cleanup:threshold");
    let queued = queue::enqueue(db, new_job).await?;
    Ok(queued.id)
}

/// Put an on-demand manual Docker cleanup of `server_id` on the queue (SRV-018).
///
/// # Errors
///
/// Returns [`QueueError`] when the job row cannot be written.
#[instrument(skip_all, fields(server_id))]
pub async fn enqueue_manual_cleanup(
    db: &DatabaseConnection,
    server_id: &str,
    prune_dangling: bool,
    delete_unused_volumes: bool,
    delete_unused_networks: bool,
    actor: Actor,
) -> Result<String, QueueError> {
    let canonical = server_health::canonical_server_id(Some(server_id));
    let job = CleanupJob {
        server_id: canonical.clone(),
        prune_dangling,
        min_age_hours: 24,
        trigger: CleanupTrigger::Manual,
        force: true,
        delete_unused_volumes,
        delete_unused_networks,
    };
    let new_job =
        NewJob::new(JobKind::Cleanup, &job, Some(&canonical), actor)?.target("cleanup:manual");
    let queued = queue::enqueue(db, new_job).await?;
    Ok(queued.id)
}

/// Returns `true` when a `cleanup` job is currently queued or running for `server_id`.
pub async fn cleanup_in_flight(db: &DatabaseConnection, server_id: &str) -> bool {
    let mut query = job_entity::Entity::find()
        .filter(job_entity::Column::Kind.eq(JobKind::Cleanup))
        .filter(job_entity::Column::Status.is_in([
            JobStatus::Queued,
            JobStatus::Running,
            JobStatus::CancelRequested,
        ]));
    query = if is_local_server_id(Some(server_id)) {
        query.filter(
            Condition::any()
                .add(job_entity::Column::ServerId.is_null())
                .add(job_entity::Column::ServerId.eq("local"))
                .add(job_entity::Column::ServerId.eq("")),
        )
    } else {
        query.filter(job_entity::Column::ServerId.eq(server_id))
    };
    query.count(db).await.is_ok_and(|n| n > 0)
}

/// List recorded Docker cleanup executions for `server_id`, newest first (SRV-018).
///
/// # Errors
///
/// Returns [`sea_orm::DbErr`] on database error.
#[instrument(skip(db), fields(server_id))]
pub async fn list_executions(
    db: &DatabaseConnection,
    server_id: &str,
    limit: u64,
) -> Result<Vec<docker_cleanup_execution::Model>, sea_orm::DbErr> {
    let canonical = server_health::canonical_server_id(Some(server_id));
    let capped = limit.clamp(1, KEEP_CLEANUP_EXECUTIONS);
    docker_cleanup_execution::Entity::find()
        .filter(docker_cleanup_execution::Column::ServerId.eq(canonical))
        .order_by_desc(docker_cleanup_execution::Column::StartedAt)
        .limit(capped)
        .all(db)
        .await
}

/// Mark stale `running` cleanup executions as `failed` when their linked worker
/// job has already ended or no longer exists.
pub async fn fail_interrupted_executions(db: &DatabaseConnection) {
    let Ok(running) = docker_cleanup_execution::Entity::find()
        .filter(docker_cleanup_execution::Column::Status.eq("running"))
        .filter(docker_cleanup_execution::Column::FinishedAt.is_null())
        .all(db)
        .await
    else {
        return;
    };

    let now = OffsetDateTime::now_utc();
    for exec in running {
        let interrupted = if let Some(ref jid) = exec.job_id {
            match job_entity::Entity::find_by_id(jid.clone()).one(db).await {
                Ok(Some(row)) => !matches!(
                    row.status,
                    JobStatus::Queued | JobStatus::Running | JobStatus::CancelRequested
                ),
                Ok(None) => true,
                Err(_) => false,
            }
        } else {
            (now - exec.started_at) >= INTERRUPTED_EXECUTION_AGE
        };

        if interrupted {
            let mut active: docker_cleanup_execution::ActiveModel = exec.into();
            active.status = Set("failed".to_owned());
            active.message = Set(Some(INTERRUPTED_MESSAGE.to_owned()));
            active.finished_at = Set(Some(now));
            if let Err(e) = active.update(db).await {
                warn!(error = %e, "failed to mark interrupted cleanup execution as failed");
            }
        }
    }
}

/// Execute Docker resource cleanup for a server without an explicit queue job ID.
///
/// Resolves remote servers through [`ServerContext`] (D-05), respects
/// `docker_cleanup_threshold` for non-forced runs, records the run in
/// `docker_cleanup_execution`, and emits `docker_cleanup` notifications.
///
/// # Errors
///
/// Returns [`crate::JobError`] when the server cannot be reached or Docker cleanup fails.
#[instrument(skip(db, docker), fields(server_id = %job.server_id))]
pub async fn run_cleanup(
    db: &DatabaseConnection,
    docker: &DockerClient,
    job: CleanupJob,
) -> JobResult<CleanupResult> {
    run_cleanup_for_job(db, docker, None, job).await
}

/// Execute Docker resource cleanup for a server, linking the history record to `job_id`.
///
/// # Errors
///
/// Returns [`crate::JobError`] when the server cannot be reached or Docker cleanup fails.
#[instrument(skip(db, local_docker), fields(server_id = %job.server_id, job_id = ?job_id))]
pub async fn run_cleanup_for_job(
    db: &DatabaseConnection,
    local_docker: &DockerClient,
    job_id: Option<&str>,
    job: CleanupJob,
) -> JobResult<CleanupResult> {
    let canonical_id = server_health::canonical_server_id(Some(&job.server_id));
    let health = server_health::get_health(db, &canonical_id)
        .await
        .unwrap_or_else(|_| server_health::default_health_model(&canonical_id));

    let execution_id = start_execution(db, &canonical_id, job_id, job.trigger).await;

    let ctx = if canonical_id == "local" {
        ServerContext::local(local_docker.clone())
    } else {
        match ServerContext::resolve(db, Some(&canonical_id)).await {
            Ok(ctx) => ctx,
            Err(e) => {
                let reason = format!("server could not be reached for cleanup: {e}");
                if let Some(ref eid) = execution_id {
                    finish_execution_failed(db, eid, None, &reason).await;
                }
                return Err(e.into());
            }
        }
    };

    let disk_before = server_health::read_disk_usage(&ctx, &health.disk_mount).await.ok();
    let threshold = u32::try_from(health.docker_cleanup_threshold).unwrap_or(80);
    let should_run =
        job.force || health.force_docker_cleanup || disk_before.is_none_or(|pct| pct >= threshold);

    if !should_run {
        ctx.close().await;
        let before = disk_before.unwrap_or(0);
        let msg = format!(
            "No cleanup needed on {canonical_id}: disk usage {before}% is below threshold {threshold}%."
        );
        info!(server_id = %canonical_id, before, threshold, "skipping scheduled Docker cleanup");
        if let Some(ref eid) = execution_id {
            finish_execution_success(db, eid, disk_before, disk_before, 0, 0, 0, &msg).await;
            prune_old_executions(db, &canonical_id).await;
        }
        return Ok(CleanupResult {
            server_id: canonical_id,
            images_removed: 0,
            containers_removed: 0,
            bytes_freed: 0,
            execution_id,
            disk_usage_before: disk_before,
            disk_usage_after: disk_before,
            skipped: true,
        });
    }

    let delete_volumes = job.delete_unused_volumes || health.delete_unused_volumes;
    let delete_networks = job.delete_unused_networks || health.delete_unused_networks;

    info!(
        server_id = %canonical_id,
        trigger = job.trigger.as_str(),
        prune_dangling = job.prune_dangling,
        delete_volumes,
        delete_networks,
        disk_before = ?disk_before,
        "starting Docker cleanup"
    );

    let outcome = execute_docker_cleanup(
        db,
        ctx.docker(),
        job.prune_dangling,
        delete_volumes,
        delete_networks,
    )
    .await;

    let (containers_removed, images_removed, bytes_freed) = match outcome {
        Ok(counts) => counts,
        Err(e) => {
            ctx.close().await;
            if let Some(ref eid) = execution_id {
                finish_execution_failed(db, eid, disk_before, &e.to_string()).await;
                prune_old_executions(db, &canonical_id).await;
            }
            return Err(e);
        }
    };

    let disk_after = server_health::read_disk_usage(&ctx, &health.disk_mount).await.ok();
    ctx.close().await;

    if let Some(after) = disk_after {
        server_health::record_post_cleanup_disk(db, &canonical_id, after).await;
    }

    let summary = format_cleanup_summary(
        job.trigger,
        containers_removed,
        images_removed,
        bytes_freed,
        disk_before,
        disk_after,
    );

    info!(
        server_id = %canonical_id,
        containers_removed,
        images_removed,
        bytes_freed,
        disk_before = ?disk_before,
        disk_after = ?disk_after,
        "Docker cleanup completed"
    );

    if let Some(ref eid) = execution_id {
        finish_execution_success(
            db,
            eid,
            disk_before,
            disk_after,
            containers_removed,
            images_removed,
            bytes_freed,
            &summary,
        )
        .await;
        prune_old_executions(db, &canonical_id).await;
    }

    let result = CleanupResult {
        server_id: canonical_id,
        images_removed,
        containers_removed,
        bytes_freed,
        execution_id,
        disk_usage_before: disk_before,
        disk_usage_after: disk_after,
        skipped: false,
    };

    crate::notify_event(
        db,
        oxploy_notifications::NotificationEvent::DockerCleanup,
        oxploy_notifications::fanout::docker_cleanup_message(
            result.containers_removed,
            result.images_removed,
            result.bytes_freed,
        )
        .server(&result.server_id),
    )
    .await;

    Ok(result)
}

async fn execute_docker_cleanup(
    db: &DatabaseConnection,
    docker: &DockerClient,
    prune_dangling: bool,
    delete_volumes: bool,
    delete_networks: bool,
) -> JobResult<(usize, usize, u64)> {
    let mut containers_removed = 0usize;
    let mut images_removed = 0usize;
    let mut bytes_freed: u64 = 0;

    // 1. Remove stopped containers managed by Oxploy
    let containers = docker.list_containers().await?;
    for container in &containers {
        if let Some(labels) = &container.labels
            && labels.contains_key("com.oxploy.managed")
            && container.state != Some(ContainerSummaryStateEnum::RUNNING)
            && let Some(id) = &container.id
        {
            match docker.remove_container(id, true).await {
                Ok(()) => {
                    containers_removed += 1;
                    info!(container_id = %id, "removed stopped container");
                }
                Err(e) => {
                    warn!(container_id = %id, error = %e, "failed to remove container");
                }
            }
        }
    }

    // 2. Remove old images managed by Oxploy (not currently in use and not
    //    retained by an active rollback snapshot).
    let retained_tags = load_retained_rollback_tags(db).await?;
    let images = docker.list_images().await?;
    let retained_ids = collect_retained_image_ids(&images, &retained_tags);
    let managed_pruned =
        remove_unused_managed_images(docker, &containers, &images, &retained_ids).await;
    images_removed += managed_pruned.images;
    bytes_freed = bytes_freed.saturating_add(managed_pruned.bytes);

    // 3. Prune dangling images if requested
    if prune_dangling {
        let pruned = prune_dangling_images(docker, &containers, &retained_ids).await?;
        images_removed += pruned.images;
        bytes_freed = bytes_freed.saturating_add(pruned.bytes);
    }

    // 4. Prune unused build cache (best-effort)
    match docker.prune_build_cache().await {
        Ok(res) => {
            if let Some(reclaimed) = res.space_reclaimed.and_then(|v| u64::try_from(v).ok()) {
                bytes_freed = bytes_freed.saturating_add(reclaimed);
            }
        }
        Err(e) => {
            warn!(error = %e, "failed to prune Docker build cache during cleanup");
        }
    }

    // 5. Optional unused network prune
    if delete_networks && let Err(e) = docker.prune_networks().await {
        warn!(error = %e, "failed to prune unused Docker networks during cleanup");
    }

    // 6. Optional unused volume prune
    if delete_volumes {
        match docker.prune_volumes().await {
            Ok(res) => {
                if let Some(reclaimed) = res.space_reclaimed.and_then(|v| u64::try_from(v).ok()) {
                    bytes_freed = bytes_freed.saturating_add(reclaimed);
                }
            }
            Err(e) => {
                warn!(error = %e, "failed to prune unused Docker volumes during cleanup");
            }
        }
    }

    Ok((containers_removed, images_removed, bytes_freed))
}

fn format_cleanup_summary(
    trigger: CleanupTrigger,
    containers_removed: usize,
    images_removed: usize,
    bytes_freed: u64,
    disk_before: Option<u32>,
    disk_after: Option<u32>,
) -> String {
    let label = match trigger {
        CleanupTrigger::Schedule => "Scheduled",
        CleanupTrigger::Threshold => "Threshold-triggered",
        CleanupTrigger::Manual => "Manual",
    };
    let mut msg = format!(
        "{label} Docker cleanup removed {containers_removed} container(s) and {images_removed} image(s), freeing {bytes_freed} bytes."
    );
    match (disk_before, disk_after) {
        (Some(before), Some(after)) => {
            use std::fmt::Write as _;
            let _ = write!(msg, " Disk usage: {before}% -> {after}%.");
        }
        (Some(before), None) => {
            use std::fmt::Write as _;
            let _ = write!(msg, " Disk usage before: {before}%.");
        }
        _ => {}
    }
    msg
}

async fn start_execution(
    db: &DatabaseConnection,
    canonical_id: &str,
    job_id: Option<&str>,
    trigger: CleanupTrigger,
) -> Option<String> {
    let id = generate_id();
    let active = docker_cleanup_execution::ActiveModel {
        id: Set(id.clone()),
        server_id: Set(canonical_id.to_owned()),
        job_id: Set(job_id.map(str::to_owned)),
        trigger: Set(trigger.as_str().to_owned()),
        status: Set("running".to_owned()),
        disk_usage_before: Set(None),
        disk_usage_after: Set(None),
        containers_removed: Set(0),
        images_removed: Set(0),
        bytes_freed: Set(0),
        message: Set(None),
        started_at: Set(OffsetDateTime::now_utc()),
        finished_at: Set(None),
    };
    match active.insert(db).await {
        Ok(_) => Some(id),
        Err(e) => {
            warn!(server_id = canonical_id, error = %e, "failed to record Docker cleanup start");
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn finish_execution_success(
    db: &DatabaseConnection,
    execution_id: &str,
    disk_before: Option<u32>,
    disk_after: Option<u32>,
    containers_removed: usize,
    images_removed: usize,
    bytes_freed: u64,
    message: &str,
) {
    let active = docker_cleanup_execution::ActiveModel {
        id: Set(execution_id.to_owned()),
        status: Set("success".to_owned()),
        disk_usage_before: Set(disk_before.and_then(|v| i32::try_from(v).ok())),
        disk_usage_after: Set(disk_after.and_then(|v| i32::try_from(v).ok())),
        containers_removed: Set(i32::try_from(containers_removed).unwrap_or(i32::MAX)),
        images_removed: Set(i32::try_from(images_removed).unwrap_or(i32::MAX)),
        bytes_freed: Set(i64::try_from(bytes_freed).unwrap_or(i64::MAX)),
        message: Set(Some(message.to_owned())),
        finished_at: Set(Some(OffsetDateTime::now_utc())),
        ..Default::default()
    };
    if let Err(e) = active.update(db).await {
        warn!(execution_id, error = %e, "failed to record Docker cleanup completion");
    }
}

async fn finish_execution_failed(
    db: &DatabaseConnection,
    execution_id: &str,
    disk_before: Option<u32>,
    error: &str,
) {
    let active = docker_cleanup_execution::ActiveModel {
        id: Set(execution_id.to_owned()),
        status: Set("failed".to_owned()),
        disk_usage_before: Set(disk_before.and_then(|v| i32::try_from(v).ok())),
        message: Set(Some(error.to_owned())),
        finished_at: Set(Some(OffsetDateTime::now_utc())),
        ..Default::default()
    };
    if let Err(e) = active.update(db).await {
        warn!(execution_id, error = %e, "failed to record Docker cleanup failure");
    }
}

async fn prune_old_executions(db: &DatabaseConnection, canonical_id: &str) {
    let Ok(stale) = docker_cleanup_execution::Entity::find()
        .filter(docker_cleanup_execution::Column::ServerId.eq(canonical_id))
        .order_by_desc(docker_cleanup_execution::Column::StartedAt)
        .offset(KEEP_CLEANUP_EXECUTIONS)
        .all(db)
        .await
    else {
        return;
    };
    if stale.is_empty() {
        return;
    }
    let ids: Vec<String> = stale.into_iter().map(|r| r.id).collect();
    if let Err(e) = docker_cleanup_execution::Entity::delete_many()
        .filter(docker_cleanup_execution::Column::Id.is_in(ids))
        .exec(db)
        .await
    {
        warn!(server_id = canonical_id, error = %e, "failed to prune old cleanup executions");
    }
}

// ---------------------------------------------------------------------------
// Individual cleanup operations
// ---------------------------------------------------------------------------

/// Result of a dangling image prune operation.
struct PruneResult {
    /// Number of images removed.
    images: usize,
    /// Approximate bytes freed.
    bytes: u64,
}

/// Load all image references currently pinned by rows in the `rollback` table.
async fn load_retained_rollback_tags(
    db: &sea_orm::DatabaseConnection,
) -> JobResult<HashSet<String>> {
    let images = find_all_rollback_images(db).await?;
    Ok(images.into_iter().collect())
}

/// The tags and digests Docker knows `image` by.
fn image_names(image: &ImageSummary) -> impl Iterator<Item = &str> {
    image
        .repo_tags
        .iter()
        .chain(&image.repo_digests)
        .map(String::as_str)
        .filter(|name| !name.starts_with("<none>"))
}

/// `reference` as Docker lists it: a digest reference carries no tag, and
/// the default registry is not written.
fn listed_form(reference: &str) -> String {
    let reference = reference.strip_prefix("docker.io/").unwrap_or(reference);
    let reference = reference.strip_prefix("library/").unwrap_or(reference);
    let Some((name, digest)) = reference.split_once('@') else {
        return reference.to_owned();
    };
    let last = name.rfind('/').map_or(0, |at| at + 1);
    let name = name[last..].find(':').map_or(name, |at| &name[..last + at]);
    format!("{name}@{digest}")
}

/// Resolve the Docker image IDs that carry at least one retained rollback reference.
fn collect_retained_image_ids(
    images: &[ImageSummary],
    retained_tags: &HashSet<String>,
) -> HashSet<String> {
    let retained: HashSet<String> = retained_tags.iter().map(|tag| listed_form(tag)).collect();
    images
        .iter()
        .filter(|image| {
            retained.contains(&image.id)
                || image_names(image).any(|name| retained.contains(&listed_form(name)))
        })
        .map(|image| image.id.clone())
        .collect()
}

/// Whether `image` is managed by Oxploy and therefore eligible for automatic
/// image cleanup when neither running nor retained for rollback.
fn is_oxploy_managed_image(image: &ImageSummary) -> bool {
    image.labels.contains_key("com.oxploy.managed")
        || image_names(image).any(|name| {
            name.starts_with("localhost:5000/")
                || name.starts_with(oxploy_domain::rollback::ROLLBACK_LOCAL_REPO_PREFIX)
        })
}

/// Whether a container, running or not, was made from `image`.
fn is_in_use(image: &ImageSummary, containers: &[ContainerSummary]) -> bool {
    containers.iter().any(|container| {
        container.image_id.as_deref() == Some(image.id.as_str())
            || container.image.as_deref().is_some_and(|used| {
                let used = listed_form(used);
                used == image.id || image_names(image).any(|name| listed_form(name) == used)
            })
    })
}

/// What has to be removed for `image` to go: every name it has, else its ID.
fn removal_targets(image: &ImageSummary) -> Vec<&str> {
    let mut targets: Vec<&str> =
        image.repo_tags.iter().map(String::as_str).filter(|t| !t.starts_with("<none>")).collect();
    if targets.is_empty() {
        targets = image_names(image).collect();
    }
    if targets.is_empty() {
        targets.push(&image.id);
    }
    targets
}

/// Whether `image` has no tag, is in no container and is not retained. A
/// digest is no tag, as for `docker image prune`.
fn is_dangling(
    image: &ImageSummary,
    containers: &[ContainerSummary],
    retained_ids: &HashSet<String>,
) -> bool {
    image.repo_tags.iter().all(|tag| tag.starts_with("<none>"))
        && !retained_ids.contains(&image.id)
        && !is_in_use(image, containers)
}

/// Remove Oxploy-managed images that are not referenced by any container and
/// are not retained by any rollback snapshot.
async fn remove_unused_managed_images(
    docker: &DockerClient,
    containers: &[ContainerSummary],
    images: &[ImageSummary],
    retained_ids: &HashSet<String>,
) -> PruneResult {
    let mut removed = 0usize;
    let mut bytes = 0u64;

    for image in images {
        if !is_oxploy_managed_image(image) {
            continue;
        }
        if retained_ids.contains(&image.id) {
            debug!(image_id = %image.id, tags = ?image.repo_tags, "keeping retained rollback image");
            continue;
        }
        if is_in_use(image, containers) {
            continue;
        }

        let mut removed_any = false;
        for target in removal_targets(image) {
            match docker.remove_image(target).await {
                Ok(_deleted) => {
                    removed_any = true;
                    debug!(image = %target, "removed old unused Oxploy image");
                }
                Err(e) => {
                    warn!(image = %target, error = %e, "failed to remove image");
                }
            }
        }
        if removed_any {
            removed += 1;
            if let Ok(size) = u64::try_from(image.size) {
                bytes = bytes.saturating_add(size);
            }
        }
    }

    PruneResult { images: removed, bytes }
}

/// Prune unused Oxploy images and dangling Docker images while preserving every
/// image retained by a rollback snapshot in `db` (APP-008, P05.S07).
#[instrument(skip(db, docker))]
pub async fn prune_unused_images_preserving_rollbacks(
    db: &sea_orm::DatabaseConnection,
    docker: &DockerClient,
) -> JobResult<ImagePruneSummary> {
    let retained_tags = load_retained_rollback_tags(db).await?;
    let containers = docker.list_containers().await?;
    let images = docker.list_images().await?;
    let retained_ids = collect_retained_image_ids(&images, &retained_tags);

    let managed = remove_unused_managed_images(docker, &containers, &images, &retained_ids).await;

    let daemon_prune = docker.prune_images().await?;
    let daemon_reclaimed = daemon_prune.space_reclaimed.unwrap_or(0);
    let managed_reclaimed = i64::try_from(managed.bytes).unwrap_or(i64::MAX);

    Ok(ImagePruneSummary {
        images_removed: managed.images,
        space_reclaimed_bytes: daemon_reclaimed.saturating_add(managed_reclaimed),
    })
}

/// Prune dangling (untagged) images from the Docker daemon.
///
/// Equivalent to `docker image prune -f`, skipping any image ID in `retained_ids`.
#[instrument(skip(docker, containers, retained_ids))]
async fn prune_dangling_images(
    docker: &DockerClient,
    containers: &[ContainerSummary],
    retained_ids: &HashSet<String>,
) -> JobResult<PruneResult> {
    let mut removed = 0usize;

    for image in &docker.list_images().await? {
        if !is_dangling(image, containers, retained_ids) {
            continue;
        }
        let mut removed_any = false;
        for target in removal_targets(image) {
            match docker.remove_image(target).await {
                Ok(_deleted) => removed_any = true,
                Err(e) => {
                    debug!(image = %target, error = %e, "failed to prune dangling image");
                }
            }
        }
        removed += usize::from(removed_any);
    }

    if removed > 0 {
        info!(removed, "pruned dangling images");
    }

    Ok(PruneResult { images: removed, bytes: 0 })
}

/// Remove old deployment artifacts for a specific application.
///
/// Keeps the most recent `keep` images and containers, removes the rest.
#[instrument(skip(docker), fields(app_name = %app_name))]
pub async fn cleanup_old_deployments(
    docker: &DockerClient,
    app_name: &str,
    keep: usize,
) -> JobResult<usize> {
    let mut removed = 0usize;

    let containers = docker.list_containers().await?;

    // Find stopped containers for this app
    let mut app_containers: Vec<_> = containers
        .iter()
        .filter(|c| {
            c.labels
                .as_ref()
                .is_some_and(|l| l.get("com.oxploy.app-name").is_some_and(|v| v == app_name))
        })
        .filter(|c| c.state != Some(ContainerSummaryStateEnum::RUNNING))
        .collect();

    // Sort by creation timestamp (oldest first) and remove all but last `keep`
    app_containers.sort_by_key(|c| c.created);

    let to_remove = if app_containers.len() > keep {
        &app_containers[..app_containers.len() - keep]
    } else {
        &[]
    };

    for container in to_remove {
        if let Some(id) = &container.id {
            match docker.remove_container(id, true).await {
                Ok(()) => {
                    removed += 1;
                    info!(container_id = %id, app_name = %app_name, "removed old container");
                }
                Err(e) => {
                    warn!(container_id = %id, error = %e, "failed to remove old container");
                }
            }
        }
    }

    info!(
        app_name = %app_name,
        removed,
        "cleaned up old deployments"
    );

    Ok(removed)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn image(id: &str, tags: &[&str], digests: &[&str]) -> ImageSummary {
        ImageSummary {
            id: id.to_owned(),
            repo_tags: tags.iter().map(|&t| t.to_owned()).collect(),
            repo_digests: digests.iter().map(|&d| d.to_owned()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_digest_pinned_image_follows_the_retention_rules() {
        let pinned = image("sha256:1", &[], &["nginx@sha256:aa"]);
        let local = image("sha256:2", &[], &["localhost:5000/web@sha256:bb"]);
        let none = HashSet::new();

        assert!(is_dangling(&pinned, &[], &none));
        assert!(is_oxploy_managed_image(&local));
        assert_eq!(removal_targets(&local), ["localhost:5000/web@sha256:bb"]);

        let used = ContainerSummary {
            image: Some("docker.io/library/nginx:1.27@sha256:aa".to_owned()),
            ..Default::default()
        };
        assert!(is_in_use(&pinned, std::slice::from_ref(&used)));
        assert!(!is_dangling(&pinned, std::slice::from_ref(&used), &none));

        let retained = HashSet::from(["localhost:5000/web:v3@sha256:bb".to_owned()]);
        let ids = collect_retained_image_ids(&[pinned, local.clone()], &retained);
        assert_eq!(ids, HashSet::from(["sha256:2".to_owned()]));
        assert!(!is_dangling(&local, &[], &ids));
    }

    #[test]
    fn a_tagged_image_is_not_dangling() {
        let tagged = image("sha256:3", &["web:1"], &["web@sha256:cc"]);
        assert!(!is_dangling(&tagged, &[], &HashSet::new()));
        assert_eq!(removal_targets(&tagged), ["web:1"]);
        let bare = image("sha256:4", &["<none>:<none>"], &["<none>@<none>"]);
        assert!(is_dangling(&bare, &[], &HashSet::new()));
        assert_eq!(removal_targets(&bare), ["sha256:4"]);
    }

    #[test]
    fn cleanup_job_default_fields() {
        let job = CleanupJob {
            server_id: "srv_1".to_string(),
            prune_dangling: true,
            min_age_hours: 24,
            trigger: CleanupTrigger::Schedule,
            force: false,
            delete_unused_volumes: false,
            delete_unused_networks: false,
        };
        assert_eq!(job.server_id, "srv_1");
        assert!(job.prune_dangling);
        assert_eq!(job.min_age_hours, 24);
    }

    #[test]
    fn cleanup_result_fields() {
        let result = CleanupResult {
            server_id: "srv_1".to_string(),
            images_removed: 10,
            containers_removed: 3,
            bytes_freed: 1024 * 1024 * 100,
            execution_id: None,
            disk_usage_before: None,
            disk_usage_after: None,
            skipped: false,
        };
        assert_eq!(result.images_removed, 10);
        assert_eq!(result.containers_removed, 3);
        assert_eq!(result.bytes_freed, 104_857_600);
    }

    #[test]
    fn cleanup_job_serialization_roundtrip() {
        let job = CleanupJob {
            server_id: "srv_test".to_string(),
            prune_dangling: false,
            min_age_hours: 48,
            trigger: CleanupTrigger::Threshold,
            force: true,
            delete_unused_volumes: false,
            delete_unused_networks: false,
        };
        let json = serde_json::to_string(&job).unwrap();
        let parsed: CleanupJob = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.server_id, "srv_test");
        assert!(!parsed.prune_dangling);
        assert_eq!(parsed.min_age_hours, 48);
    }

    #[test]
    fn cleanup_result_serialization_roundtrip() {
        let result = CleanupResult {
            server_id: "srv_1".to_string(),
            images_removed: 5,
            containers_removed: 2,
            bytes_freed: 0,
            execution_id: None,
            disk_usage_before: None,
            disk_usage_after: None,
            skipped: false,
        };
        let json = serde_json::to_string(&result).unwrap();
        let parsed: CleanupResult = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.images_removed, 5);
        assert_eq!(parsed.containers_removed, 2);
    }
}
