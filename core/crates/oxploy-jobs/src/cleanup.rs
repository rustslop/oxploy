//! Cleanup job logic for pruning old resources.

use crate::{JobError, JobResult};

/// Cleanup old deployment artifacts.
pub async fn cleanup_old_deployments(app_id: &str, keep: usize) -> JobResult<usize> {
    // TODO: List old images/containers for app, remove all but last N
    let _ = (app_id, keep);
    Ok(0)
}

/// Cleanup unused Docker images.
pub async fn cleanup_dangling_images() -> JobResult<usize> {
    // TODO: docker image prune -f
    Ok(0)
}
