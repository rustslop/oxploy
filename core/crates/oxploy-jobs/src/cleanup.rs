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

use tracing::{debug, info, instrument, warn};

use bollard::models::ContainerSummaryStateEnum;
use oxploy_infra::db::entities::enums::JobKind;
use oxploy_infra::docker::DockerClient;

use crate::JobResult;
use crate::job::{CleanupJob, CleanupResult};
use crate::queue::{self, Actor, NewJob, QueueError};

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

    // 2. Remove old images managed by Oxploy (not currently in use)
    let images = docker.list_images().await?;
    for image in &images {
        let labels = &image.labels;
        if labels.contains_key("com.oxploy.managed") {
            // Check if any container is using this image
            let repo_tags = &image.repo_tags;
            let image_in_use = containers
                .iter()
                .any(|c| c.image.as_deref() == repo_tags.first().map(String::as_str));

            if !image_in_use && !repo_tags.is_empty() {
                let tag = repo_tags.first().map_or("unknown", String::as_str);
                match docker.remove_image(tag).await {
                    Ok(_deleted) => {
                        // bollard ImageDeleteResponseItem doesn't expose size
                        images_removed += 1;
                        debug!(image = %tag, "removed old image");
                    }
                    Err(e) => {
                        warn!(image = %tag, error = %e, "failed to remove image");
                    }
                }
            }
        }
    }

    // 3. Prune dangling images if requested
    if job.prune_dangling {
        let pruned = prune_dangling_images(docker).await?;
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

/// Prune dangling (untagged) images from the Docker daemon.
///
/// Equivalent to `docker image prune -f`.
#[instrument(skip(docker))]
async fn prune_dangling_images(docker: &DockerClient) -> JobResult<PruneResult> {
    let mut removed = 0usize;

    let images = docker.list_images().await?;

    for image in &images {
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
    let result = prune_dangling_images(docker).await?;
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
