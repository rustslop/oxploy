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

use tracing::{debug, info, instrument, warn};

use bollard::models::{ContainerSummary, ContainerSummaryStateEnum, ImageSummary};
use oxploy_infra::db::entities::enums::JobKind;
use oxploy_infra::db::services::infra::find_all_rollback_images;
use oxploy_infra::docker::DockerClient;

use crate::JobResult;
use crate::job::{CleanupJob, CleanupResult};
use crate::queue::{self, Actor, NewJob, QueueError};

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
    db: &sea_orm::DatabaseConnection,
    server_id: &str,
) -> Result<String, QueueError> {
    let job =
        CleanupJob { server_id: server_id.to_owned(), prune_dangling: true, min_age_hours: 24 };
    let new_job = NewJob::new(
        JobKind::Cleanup,
        &job,
        Some(server_id),
        Actor::Schedule(server_id.to_owned()),
    )?;
    let queued = queue::enqueue(db, new_job).await?;
    Ok(queued.id)
}

/// Execute Docker resource cleanup for a server.
///
/// Removes old containers and images to free disk space. On success the
/// `docker_cleanup` notification event fires (notifications-git task 1).
#[instrument(skip(db, docker), fields(server_id = %job.server_id))]
pub async fn run_cleanup(
    db: &sea_orm::DatabaseConnection,
    docker: &DockerClient,
    job: CleanupJob,
) -> JobResult<CleanupResult> {
    info!(
        prune_dangling = job.prune_dangling,
        min_age_hours = job.min_age_hours,
        "starting Docker cleanup"
    );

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
        remove_unused_managed_images(docker, &containers, &images, &retained_tags, &retained_ids)
            .await;
    images_removed += managed_pruned.images;
    bytes_freed += managed_pruned.bytes;

    // 3. Prune dangling images if requested
    if job.prune_dangling {
        let pruned = prune_dangling_images(docker, &retained_ids).await?;
        images_removed += pruned.images;
        // bollard doesn't report freed bytes, so we don't track them
        bytes_freed += pruned.bytes;
    }

    info!(containers_removed, images_removed, bytes_freed, "Docker cleanup completed");

    let result =
        CleanupResult { server_id: job.server_id, images_removed, containers_removed, bytes_freed };

    crate::notify_event(
        db,
        oxploy_notifications::NotificationEvent::DockerCleanup,
        oxploy_notifications::fanout::docker_cleanup_message(
            result.containers_removed,
            result.images_removed,
            result.bytes_freed,
        ),
    )
    .await;

    Ok(result)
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

/// Resolve the Docker image IDs that carry at least one retained rollback tag.
fn collect_retained_image_ids(
    images: &[ImageSummary],
    retained_tags: &HashSet<String>,
) -> HashSet<String> {
    images
        .iter()
        .filter(|img| img.repo_tags.iter().any(|tag| retained_tags.contains(tag)))
        .map(|img| img.id.clone())
        .collect()
}

/// Whether `image` is managed by Oxploy and therefore eligible for automatic
/// image cleanup when neither running nor retained for rollback.
fn is_oxploy_managed_image(image: &ImageSummary) -> bool {
    image.labels.contains_key("com.oxploy.managed")
        || image.repo_tags.iter().any(|tag| {
            tag.starts_with("localhost:5000/")
                || tag.starts_with(oxploy_domain::rollback::ROLLBACK_LOCAL_REPO_PREFIX)
        })
}

/// Remove Oxploy-managed images that are not referenced by any container and
/// are not retained by any rollback snapshot.
async fn remove_unused_managed_images(
    docker: &DockerClient,
    containers: &[ContainerSummary],
    images: &[ImageSummary],
    retained_tags: &HashSet<String>,
    retained_ids: &HashSet<String>,
) -> PruneResult {
    let in_use_image_ids: HashSet<&str> =
        containers.iter().filter_map(|c| c.image_id.as_deref()).collect();
    let in_use_image_refs: HashSet<&str> =
        containers.iter().filter_map(|c| c.image.as_deref()).collect();

    let mut removed = 0usize;
    let mut bytes = 0u64;

    for image in images {
        if !is_oxploy_managed_image(image) {
            continue;
        }
        let is_retained = retained_ids.contains(&image.id)
            || image.repo_tags.iter().any(|tag| retained_tags.contains(tag));
        if is_retained {
            debug!(image_id = %image.id, tags = ?image.repo_tags, "keeping retained rollback image");
            continue;
        }
        let image_in_use = in_use_image_ids.contains(image.id.as_str())
            || image.repo_tags.iter().any(|tag| in_use_image_refs.contains(tag.as_str()));
        if image_in_use || image.repo_tags.is_empty() {
            continue;
        }

        let mut removed_any = false;
        for tag in &image.repo_tags {
            match docker.remove_image(tag).await {
                Ok(_deleted) => {
                    removed_any = true;
                    debug!(image = %tag, "removed old unused Oxploy image");
                }
                Err(e) => {
                    warn!(image = %tag, error = %e, "failed to remove image");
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

    let managed =
        remove_unused_managed_images(docker, &containers, &images, &retained_tags, &retained_ids)
            .await;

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
#[instrument(skip(docker, retained_ids))]
async fn prune_dangling_images(
    docker: &DockerClient,
    retained_ids: &HashSet<String>,
) -> JobResult<PruneResult> {
    let mut removed = 0usize;

    let images = docker.list_images().await?;

    for image in &images {
        if retained_ids.contains(&image.id) {
            continue;
        }
        let repo_tags: &Vec<String> = &image.repo_tags;
        let repo_digests: &Vec<String> = &image.repo_digests;
        let is_dangling = repo_tags.is_empty() && repo_digests.is_empty();

        if is_dangling {
            let id = &image.id;
            match docker.remove_image(id).await {
                Ok(_deleted) => {
                    removed += 1;
                }
                Err(e) => {
                    debug!(image_id = %id, error = %e, "failed to prune dangling image");
                }
            }
        }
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

/// Prune all dangling images from the Docker daemon.
///
/// Public wrapper for use by the scheduler.
#[instrument(skip(docker))]
pub async fn cleanup_dangling_images(docker: &DockerClient) -> JobResult<usize> {
    let result = prune_dangling_images(docker, &HashSet::new()).await?;
    Ok(result.images)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_job_default_fields() {
        let job =
            CleanupJob { server_id: "srv_1".to_string(), prune_dangling: true, min_age_hours: 24 };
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
        };
        let json = serde_json::to_string(&result).unwrap();
        let parsed: CleanupResult = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.images_removed, 5);
        assert_eq!(parsed.containers_removed, 2);
    }
}
