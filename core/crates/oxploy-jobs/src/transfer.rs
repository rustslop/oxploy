//! Resumable resource move and volume-copying clone worker (P05.S09).
//!
//! Covers APP-005 (move between servers with data), APP-006 (clone an
//! application), and DBS-024 (clone a database), across applications, compose
//! stacks, and the managed database engines: the six with a table of their
//! own, and the eight in `engine_database` (P07.S08, P07.S11).
//!
//! Every transfer persists checkpoints on its `resource_transfer` row:
//! - Current [`TransferPhase`]
//! - Completed [`CopiedVolumeRecord`] entries with SHA-256 tree checksums
//!
//! For a move, any failure, cancellation, or worker crash before
//! [`TransferPhase::VerifyingTarget`] passes keeps the database `server_id`
//! pointed at the source server, restarts the source workload if it was
//! running, tears down any failed target container/service, and marks the
//! transfer resumable. Only after target verification succeeds does the worker
//! atomically switch the database pointer and remove the source artifacts.
//!
//! Once a move switched an application or a compose, what needs more than the
//! database follows its rows through the [`MoveFollowup`] the server gives the
//! worker pool: the records of its domains at the DNS providers (DNS-014).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::{Duration, Instant};

use bollard::models::{ContainerStateStatusEnum, HealthStatusEnum, TaskState};
use bollard::query_parameters::ListContainersOptionsBuilder;
use oxploy_domain::RuntimeTarget;
use oxploy_domain::transfer::{
    CopiedVolumeRecord, TransferOperation, TransferPhase, TransferResourceKind, TransferStatus,
    canonical_server_id, derive_cloned_volume_name,
};
use oxploy_infra::databases::{Engine, find_database_of_kind, set_database_status};
use oxploy_infra::db::entities::enums::{
    ApplicationStatus, ComposeType, JobKind, MountType, ServiceType,
};
use oxploy_infra::db::entities::{
    application, compose, engine_database, gitea, job, libsql, mariadb, mongo, mysql, network,
    postgres, redis, resource_transfer,
};
use oxploy_infra::db::services::core::{
    create_deployment, find_application_by_id, find_compose_by_id,
};
use oxploy_infra::db::services::infra::{
    fail_resource_transfer, find_libsql_by_id, find_mariadb_by_id, find_mongo_by_id,
    find_mounts_by_service, find_mysql_by_id, find_postgres_by_id, find_redis_by_id,
    find_resource_transfer_by_id, set_resource_transfer_copied_volumes,
    set_resource_transfer_phase, set_resource_transfer_status,
};
use oxploy_infra::docker::{DockerClient, swarm_service_name};
use oxploy_infra::error::InfraError;
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::{
    CopySource, CopyTarget, DEFAULT_VOLUME_HELPER_IMAGE, ServerContext, VolumeCopyOptions,
    compute_tree_checksum, copy_volume_or_path,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set,
    TransactionTrait,
};
use tracing::{info, instrument, warn};

use crate::cancel::CancelScope;
use crate::deploy::append_log;
use crate::job::{
    ComposeDeployJob, DatabaseDeployJob, DatabaseDeployType, DeployJob, HostColumns,
    ResourceTransferJob, ResourceTransferResult,
};
use crate::{JobError, JobResult};

/// Maximum time to wait for a Swarm service's tasks to stop after scaling to 0.
const STOP_WAIT_TIMEOUT: Duration = Duration::from_secs(30);

/// Maximum time to wait for the moved target workload to verify running/healthy.
const VERIFY_TIMEOUT: Duration = Duration::from_secs(60);

/// Poll interval during stop and target verification loops.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Minimal uniform descriptor of the resource being cloned or moved.
struct ResourceDescriptor {
    kind: TransferResourceKind,
    id: String,
    app_name: String,
    is_stack: bool,
    network_id: Option<String>,
    network_ids: Option<serde_json::Value>,
}

/// The application or the compose a move switched: its row names the target
/// server from now on.
#[derive(Debug, Clone)]
pub enum MovedResource {
    /// The application, by id.
    Application(String),
    /// The compose, by id.
    Compose(String),
}

/// What the server does once a move switched an application or a compose.
///
/// The queue has the database alone, so what needs more than that follows the
/// rows through this. The records of the domains of what moved are seen to
/// here (DNS-014), as they are when the address of a server changes.
pub trait MoveFollowup: Send + Sync {
    /// See to what depends on the rows of `moved`. A move goes on once this
    /// returns, whatever it did: what could not be seen to is logged there.
    fn follow(&self, moved: MovedResource) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

/// One volume or host bind-mount pair to stream from source to target.
#[derive(Debug, Clone)]
struct CopyItem {
    kind: &'static str,
    source: String,
    target: String,
}

impl CopyItem {
    fn as_copy_source(&self) -> CopySource {
        if self.kind == "bind" {
            CopySource::HostPath { path: PathBuf::from(&self.source) }
        } else {
            CopySource::DockerVolume { name: self.source.clone() }
        }
    }

    fn as_copy_target(&self) -> CopyTarget {
        if self.kind == "bind" {
            CopyTarget::HostPath { path: PathBuf::from(&self.target) }
        } else {
            CopyTarget::DockerVolume { name: self.target.clone() }
        }
    }

    fn target_as_copy_source(&self) -> CopySource {
        if self.kind == "bind" {
            CopySource::HostPath { path: PathBuf::from(&self.target) }
        } else {
            CopySource::DockerVolume { name: self.target.clone() }
        }
    }
}

/// Execute a queued or resumed [`ResourceTransferJob`] (clone or server move).
///
/// A move of an application or a compose has `moved` see to what follows its
/// rows once they name the target server.
///
/// # Errors
///
/// Returns [`JobError::Cancelled`] when cancelled via `cancel`, or a descriptive
/// [`JobError`] when any stage fails. Before target verification passes, a move
/// always leaves the source server authoritative and restarts the source
/// workload if it had been stopped.
#[instrument(skip(db, cancel, moved), fields(transfer_id = %job.transfer_id, operation = %job.operation, resource_type = %job.resource_type))]
pub async fn run_resource_transfer(
    db: &DatabaseConnection,
    job: ResourceTransferJob,
    cancel: &CancelScope,
    moved: Option<&dyn MoveFollowup>,
) -> JobResult<ResourceTransferResult> {
    let transfer = find_resource_transfer_by_id(db, &job.transfer_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "resource_transfer".to_owned(),
            id: job.transfer_id.clone(),
        })?;

    let operation = TransferOperation::parse(&transfer.operation).map_err(JobError::Domain)?;
    let kind = TransferResourceKind::parse(&transfer.resource_type).map_err(JobError::Domain)?;
    let start_phase = TransferPhase::parse(&transfer.phase).map_err(JobError::Domain)?;

    if start_phase == TransferPhase::Completed {
        let copied = parse_copied_volumes(&transfer.copied_volumes);
        return Ok(ResourceTransferResult {
            transfer_id: transfer.transfer_id,
            operation: transfer.operation,
            target_id: transfer.target_id,
            copied_volumes: copied,
            message: "transfer already completed".to_owned(),
        });
    }

    set_resource_transfer_status(db, &transfer.transfer_id, TransferStatus::Running.as_str())
        .await
        .map_err(JobError::Database)?;

    let log_path = transfer.log_path.clone();
    append_log(
        &log_path,
        &format!(
            "--- {} {} '{}' (transfer {}, resuming from phase {}) ---",
            operation.as_str(),
            kind.as_str(),
            transfer.source_app_name,
            transfer.transfer_id,
            start_phase.as_str()
        ),
    )
    .await;

    let result = match operation {
        TransferOperation::Clone => {
            Box::pin(run_clone_transfer(db, &transfer, kind, cancel, &log_path)).await
        }
        TransferOperation::Move => {
            Box::pin(run_move_transfer(
                db,
                &transfer,
                kind,
                start_phase,
                &job.data_dir,
                cancel,
                &log_path,
                moved,
            ))
            .await
        }
    };

    if let Err(ref err) = result {
        let status = if matches!(err, JobError::Cancelled) {
            TransferStatus::Cancelled
        } else {
            TransferStatus::Failed
        };
        let _ =
            fail_resource_transfer(db, &transfer.transfer_id, status.as_str(), &err.to_string())
                .await;
        append_log(&log_path, &format!("Transfer {}: {err}", status.as_str())).await;
    }

    result
}

/// Recover transfers whose worker died unexpectedly (called from
/// [`crate::recovery::sweep`]).
///
/// Any move interrupted before verification restarts its source workload so the
/// source remains serving, and marks the `resource_transfer` row `interrupted`
/// so an operator can resume it from its last checkpoint.
#[instrument(skip_all)]
pub async fn recover_interrupted_transfers(db: &DatabaseConnection, failed_jobs: &[job::Model]) {
    for failed_job in failed_jobs {
        if failed_job.kind != JobKind::ResourceTransfer {
            continue;
        }
        let Some(transfer_id) =
            failed_job.payload.get("transfer_id").and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let Ok(Some(transfer)) = find_resource_transfer_by_id(db, transfer_id).await else {
            continue;
        };
        let phase = TransferPhase::parse(&transfer.phase).unwrap_or(TransferPhase::Pending);
        if phase == TransferPhase::Completed {
            continue;
        }
        let op = TransferOperation::parse(&transfer.operation).unwrap_or(TransferOperation::Move);

        if op == TransferOperation::Move
            && phase.is_before_verify()
            && let Ok(kind) = TransferResourceKind::parse(&transfer.resource_type)
            && let Ok(resource) = load_resource_descriptor(db, kind, &transfer.source_id).await
            && let Ok(source_ctx) =
                ServerContext::resolve(db, transfer.source_server_id.as_deref()).await
        {
            restart_source_workload(
                db,
                &source_ctx,
                &resource,
                transfer.original_replicas,
                &transfer.log_path,
            )
            .await;
            source_ctx.close().await;
        }

        let msg = if op == TransferOperation::Move && phase.is_before_verify() {
            "interrupted: the worker stopped mid-move; source kept intact — resume to continue"
        } else if op == TransferOperation::Move {
            "interrupted during source cleanup; target is live — resume to finish cleanup"
        } else {
            "interrupted: the worker stopped during volume clone — resume to continue"
        };
        let _ = fail_resource_transfer(db, transfer_id, TransferStatus::Interrupted.as_str(), msg)
            .await;
        append_log(&transfer.log_path, msg).await;
    }
}

// ---------------------------------------------------------------------------
// Clone volume-copy execution
// ---------------------------------------------------------------------------

async fn run_clone_transfer(
    db: &DatabaseConnection,
    transfer: &resource_transfer::Model,
    kind: TransferResourceKind,
    cancel: &CancelScope,
    log_path: &Option<String>,
) -> JobResult<ResourceTransferResult> {
    cancel.check()?;
    let resource = load_resource_descriptor(db, kind, &transfer.source_id).await?;
    let target_app_name = transfer.target_app_name.as_deref().ok_or_else(|| {
        JobError::Other(format!("clone transfer {} has no target_app_name", transfer.transfer_id))
    })?;

    let mut copied = parse_copied_volumes(&transfer.copied_volumes);
    if transfer.copy_volumes {
        set_resource_transfer_phase(
            db,
            &transfer.transfer_id,
            TransferPhase::CopyingVolumes.as_str(),
        )
        .await
        .map_err(JobError::Database)?;

        let source_ctx = ServerContext::resolve(db, transfer.source_server_id.as_deref())
            .await
            .map_err(JobError::Infra)?;
        let target_ctx =
            match ServerContext::resolve(db, transfer.target_server_id.as_deref()).await {
                Ok(ctx) => ctx,
                Err(e) => {
                    source_ctx.close().await;
                    return Err(JobError::Infra(e));
                }
            };

        let same_server = canonical_server_id(transfer.source_server_id.as_deref())
            == canonical_server_id(transfer.target_server_id.as_deref());
        let copy_res = async {
            let items = discover_copy_items(
                db,
                &source_ctx,
                &resource,
                Some((target_app_name, &transfer.suffix)),
                !same_server,
                log_path,
            )
            .await?;
            copy_items_resumable(
                db,
                &transfer.transfer_id,
                &source_ctx,
                &target_ctx,
                &items,
                &mut copied,
                cancel,
                log_path,
            )
            .await
        }
        .await;

        source_ctx.close().await;
        target_ctx.close().await;
        copy_res?;
    }

    set_resource_transfer_phase(db, &transfer.transfer_id, TransferPhase::Completed.as_str())
        .await
        .map_err(JobError::Database)?;
    set_resource_transfer_status(db, &transfer.transfer_id, TransferStatus::Completed.as_str())
        .await
        .map_err(JobError::Database)?;
    append_log(log_path, &format!("Clone completed ({} volume(s)/path(s) copied)", copied.len()))
        .await;

    Ok(ResourceTransferResult {
        transfer_id: transfer.transfer_id.clone(),
        operation: transfer.operation.clone(),
        target_id: transfer.target_id.clone(),
        copied_volumes: copied,
        message: format!(
            "cloned {} '{}' to '{}'",
            kind.as_str(),
            transfer.source_app_name,
            target_app_name
        ),
    })
}

// ---------------------------------------------------------------------------
// Resumable move execution
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
async fn run_move_transfer(
    db: &DatabaseConnection,
    transfer: &resource_transfer::Model,
    kind: TransferResourceKind,
    start_phase: TransferPhase,
    data_dir: &str,
    cancel: &CancelScope,
    log_path: &Option<String>,
    moved: Option<&dyn MoveFollowup>,
) -> JobResult<ResourceTransferResult> {
    let resource = load_resource_descriptor(db, kind, &transfer.source_id).await?;
    let source_ctx = ServerContext::resolve(db, transfer.source_server_id.as_deref())
        .await
        .map_err(JobError::Infra)?;
    let target_ctx = match ServerContext::resolve(db, transfer.target_server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(e) => {
            source_ctx.close().await;
            return Err(JobError::Infra(e));
        }
    };

    let mut copied = parse_copied_volumes(&transfer.copied_volumes);
    let exec_res: JobResult<()> = async {
        // Branch A: everything up to and including target verification + atomic pointer switch.
        // Any failure or cancellation here keeps the source server authoritative and intact.
        if start_phase.is_before_verify() {
            let mut stopped_source = false;
            let mut started_target = false;

            let pre_verify_res: JobResult<()> = async {
                cancel.check()?;

                // 1. Stop source workload so volumes flush cleanly.
                set_resource_transfer_phase(
                    db,
                    &transfer.transfer_id,
                    TransferPhase::StoppingSource.as_str(),
                )
                .await
                .map_err(JobError::Database)?;
                append_log(log_path, "Stopping workload on source server...").await;
                let was_running =
                    Box::pin(stop_source_workload(&source_ctx, &resource, log_path)).await?;
                stopped_source = was_running || start_phase != TransferPhase::Pending;

                // 2. Copy named volumes and bind mounts via streaming tar over SSH with checksums.
                cancel.check()?;
                set_resource_transfer_phase(
                    db,
                    &transfer.transfer_id,
                    TransferPhase::CopyingVolumes.as_str(),
                )
                .await
                .map_err(JobError::Database)?;
                if transfer.copy_volumes {
                    let items =
                        discover_copy_items(db, &source_ctx, &resource, None, true, log_path)
                            .await?;
                    append_log(
                        log_path,
                        &format!("Found {} volume(s)/bind mount(s) to transfer", items.len()),
                    )
                    .await;
                    copy_items_resumable(
                        db,
                        &transfer.transfer_id,
                        &source_ctx,
                        &target_ctx,
                        &items,
                        &mut copied,
                        cancel,
                        log_path,
                    )
                    .await?;
                }

                // 3. Start/deploy the workload on the target server without switching DB pointer yet.
                cancel.check()?;
                set_resource_transfer_phase(
                    db,
                    &transfer.transfer_id,
                    TransferPhase::StartingTarget.as_str(),
                )
                .await
                .map_err(JobError::Database)?;
                append_log(log_path, "Starting workload on target server...").await;
                started_target = true;
                start_target_workload(db, transfer, &resource, data_dir, cancel, log_path).await?;

                // 4. Verify the target workload is up, healthy, and volumes exist.
                cancel.check()?;
                set_resource_transfer_phase(
                    db,
                    &transfer.transfer_id,
                    TransferPhase::VerifyingTarget.as_str(),
                )
                .await
                .map_err(JobError::Database)?;
                append_log(log_path, "Verifying target workload and volumes...").await;
                verify_target_workload(&target_ctx, &resource, &copied, cancel, log_path).await?;

                Ok(())
            }
            .await;

            if let Err(err) = pre_verify_res {
                append_log(
                    log_path,
                    &format!("Move stopped before verification ({err}); preserving source server"),
                )
                .await;
                if started_target {
                    cleanup_failed_target(&target_ctx, &resource, data_dir, log_path).await;
                }
                if stopped_source {
                    append_log(log_path, "Restarting workload on source server...").await;
                    restart_source_workload(
                        db,
                        &source_ctx,
                        &resource,
                        transfer.original_replicas,
                        log_path,
                    )
                    .await;
                }
                return Err(err);
            }

            // 5. Verification passed: atomically switch the DB pointer to the target server.
            set_resource_transfer_phase(
                db,
                &transfer.transfer_id,
                TransferPhase::SwitchingPointer.as_str(),
            )
            .await
            .map_err(JobError::Database)?;
            switch_resource_server_pointer(db, transfer, &resource).await?;
            append_log(log_path, "Switched resource pointer to target server").await;
        }

        // The rows of an application or a compose name the target server from here
        // on, whether this run switched them or an earlier one did: the records of
        // its domains follow (DNS-014) before the source is removed.
        follow_move(moved, &resource).await;

        // Branch B: target is verified and owns the DB row; tear down source artifacts idempotently.
        set_resource_transfer_phase(
            db,
            &transfer.transfer_id,
            TransferPhase::RemovingSource.as_str(),
        )
        .await
        .map_err(JobError::Database)?;
        append_log(log_path, "Removing workload and artifacts on source server...").await;
        remove_source_workload(
            &source_ctx,
            &resource,
            &copied,
            transfer.remove_source_data,
            data_dir,
            log_path,
        )
        .await;

        set_resource_transfer_phase(db, &transfer.transfer_id, TransferPhase::Completed.as_str())
            .await
            .map_err(JobError::Database)?;
        set_resource_transfer_status(db, &transfer.transfer_id, TransferStatus::Completed.as_str())
            .await
            .map_err(JobError::Database)?;
        append_log(log_path, "Move completed successfully").await;
        Ok(())
    }
    .await;

    source_ctx.close().await;
    target_ctx.close().await;
    exec_res?;

    Ok(ResourceTransferResult {
        transfer_id: transfer.transfer_id.clone(),
        operation: transfer.operation.clone(),
        target_id: None,
        copied_volumes: copied,
        message: format!(
            "moved {} '{}' to {}",
            kind.as_str(),
            transfer.source_app_name,
            transfer.target_server_id.as_deref().unwrap_or("local")
        ),
    })
}

/// Have the server see to what follows the switch of an application or a
/// compose, when it gave something to. A database has no domains, so nothing
/// follows its switch; a server that gave nothing sees to nothing.
async fn follow_move(moved: Option<&dyn MoveFollowup>, resource: &ResourceDescriptor) {
    let Some(moved) = moved else {
        return;
    };
    match resource.kind {
        TransferResourceKind::Application => {
            moved.follow(MovedResource::Application(resource.id.clone())).await;
        }
        TransferResourceKind::Compose => {
            moved.follow(MovedResource::Compose(resource.id.clone())).await;
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Volume discovery and resumable streaming copy
// ---------------------------------------------------------------------------

async fn discover_copy_items(
    db: &DatabaseConnection,
    source_ctx: &ServerContext,
    resource: &ResourceDescriptor,
    clone_target: Option<(&str, &str)>,
    include_bind_mounts: bool,
    log_path: &Option<String>,
) -> JobResult<Vec<CopyItem>> {
    let mut items = Vec::new();
    let mut seen_volumes: HashSet<String> = HashSet::new();
    let mut seen_binds: HashSet<String> = HashSet::new();

    // 1. Default database data volume (`{app_name}-data`).
    if let Some(src_vol) = resource.kind.default_data_volume(&resource.app_name) {
        if source_ctx.docker().inspect_volume(&src_vol).await.is_ok() {
            let dst_vol = match clone_target {
                Some((clone_app_name, suffix)) => {
                    derive_cloned_volume_name(&src_vol, &resource.app_name, clone_app_name, suffix)
                }
                None => src_vol.clone(),
            };
            seen_volumes.insert(src_vol.clone());
            items.push(CopyItem { kind: "volume", source: src_vol, target: dst_vol });
        } else {
            append_log(
                log_path,
                &format!("Default volume '{src_vol}' not present on source server; skipping"),
            )
            .await;
        }
    }

    // 2. Explicit mounts from the `mount` table.
    let mounts = find_mounts_by_service(db, to_service_type(resource.kind), &resource.id)
        .await
        .map_err(JobError::Database)?;
    for mount in mounts {
        match mount.mount_type {
            MountType::Volume => {
                let Some(src_vol) = mount.volume_name.filter(|v| !v.trim().is_empty()) else {
                    continue;
                };
                if !seen_volumes.insert(src_vol.clone()) {
                    continue;
                }
                if source_ctx.docker().inspect_volume(&src_vol).await.is_err() {
                    append_log(
                        log_path,
                        &format!("Named volume '{src_vol}' not present on source; skipping"),
                    )
                    .await;
                    continue;
                }
                let dst_vol = match clone_target {
                    Some((clone_app_name, suffix)) => derive_cloned_volume_name(
                        &src_vol,
                        &resource.app_name,
                        clone_app_name,
                        suffix,
                    ),
                    None => src_vol.clone(),
                };
                items.push(CopyItem { kind: "volume", source: src_vol, target: dst_vol });
            }
            MountType::Bind if include_bind_mounts => {
                let Some(host_path) = mount.host_path.filter(|p| !p.trim().is_empty()) else {
                    continue;
                };
                if !seen_binds.insert(host_path.clone()) {
                    continue;
                }
                if directory_exists_on(source_ctx, &host_path).await {
                    items.push(CopyItem {
                        kind: "bind",
                        source: host_path.clone(),
                        target: host_path,
                    });
                } else {
                    append_log(
                        log_path,
                        &format!("Bind mount '{host_path}' not present on source; skipping"),
                    )
                    .await;
                }
            }
            MountType::Bind | MountType::File => {}
        }
    }

    // 3. Compose project / stack labeled Docker volumes.
    if resource.kind == TransferResourceKind::Compose {
        for label_key in ["com.docker.compose.project", "com.docker.stack.namespace"] {
            if let Ok(vols) =
                source_ctx.docker().list_volumes_by_label(label_key, &resource.app_name).await
            {
                for src_vol in vols {
                    if !seen_volumes.insert(src_vol.clone()) {
                        continue;
                    }
                    let dst_vol = match clone_target {
                        Some((clone_app_name, suffix)) => derive_cloned_volume_name(
                            &src_vol,
                            &resource.app_name,
                            clone_app_name,
                            suffix,
                        ),
                        None => src_vol.clone(),
                    };
                    items.push(CopyItem { kind: "volume", source: src_vol, target: dst_vol });
                }
            }
        }
    }

    Ok(items)
}

#[allow(clippy::too_many_arguments)]
async fn copy_items_resumable(
    db: &DatabaseConnection,
    transfer_id: &str,
    source_ctx: &ServerContext,
    target_ctx: &ServerContext,
    items: &[CopyItem],
    copied: &mut Vec<CopiedVolumeRecord>,
    cancel: &CancelScope,
    log_path: &Option<String>,
) -> JobResult<()> {
    let options = VolumeCopyOptions {
        helper_image: DEFAULT_VOLUME_HELPER_IMAGE.to_owned(),
        verify_checksum: true,
        compress: true,
    };

    for item in items {
        cancel.check()?;
        let from = item.as_copy_source();
        let to = item.as_copy_target();

        // Resume optimization: if this item was copied in an earlier attempt
        // and both source and target still match the recorded tree checksum,
        // skip re-streaming while still guaranteeing fresh data if source changed.
        if let Some(prev) = copied
            .iter()
            .find(|r| r.kind == item.kind && r.source == item.source && r.target == item.target)
            && let Some(prev_sum) = prev.source_checksum.as_deref()
        {
            let src_sum =
                compute_tree_checksum(source_ctx, &from, &options.helper_image).await.ok();
            let dst_sum = compute_tree_checksum(
                target_ctx,
                &item.target_as_copy_source(),
                &options.helper_image,
            )
            .await
            .ok();
            if src_sum.as_deref() == Some(prev_sum) && dst_sum.as_deref() == Some(prev_sum) {
                append_log(
                    log_path,
                    &format!(
                        "Skipping {} '{}' -> '{}' (already verified, sha256={prev_sum})",
                        item.kind, item.source, item.target
                    ),
                )
                .await;
                continue;
            }
        }

        append_log(
            log_path,
            &format!("Streaming {} '{}' -> '{}'...", item.kind, item.source, item.target),
        )
        .await;

        let report = cancel
            .until_stopped(async {
                copy_volume_or_path(source_ctx, &from, target_ctx, &to, &options)
                    .await
                    .map_err(JobError::Infra)
            })
            .await?;

        append_log(
            log_path,
            &format!(
                "Verified {} '{}' -> '{}' ({} bytes, tree sha256={})",
                item.kind,
                item.source,
                item.target,
                report.bytes_transferred,
                report.target_checksum.as_deref().unwrap_or("n/a")
            ),
        )
        .await;

        let rec = CopiedVolumeRecord {
            kind: item.kind.to_owned(),
            source: item.source.clone(),
            target: item.target.clone(),
            source_checksum: report.source_checksum,
            target_checksum: report.target_checksum,
            bytes_transferred: report.bytes_transferred,
        };
        if let Some(slot) = copied
            .iter_mut()
            .find(|r| r.kind == rec.kind && r.source == rec.source && r.target == rec.target)
        {
            *slot = rec;
        } else {
            copied.push(rec);
        }
        set_resource_transfer_copied_volumes(db, transfer_id, copied)
            .await
            .map_err(JobError::Database)?;
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Source stop / restart / cleanup helpers
// ---------------------------------------------------------------------------

async fn stop_source_workload(
    source_ctx: &ServerContext,
    resource: &ResourceDescriptor,
    log_path: &Option<String>,
) -> JobResult<bool> {
    let docker = source_ctx.docker();
    match resource.kind {
        TransferResourceKind::Application => match source_ctx.runtime_target() {
            RuntimeTarget::Swarm => {
                let svc = swarm_service_name(&resource.app_name);
                match docker.inspect_service(&svc).await {
                    Ok(info) => {
                        let replicas = info
                            .spec
                            .and_then(|s| s.mode)
                            .and_then(|m| m.replicated)
                            .and_then(|r| r.replicas)
                            .unwrap_or(0);
                        let was_running = replicas > 0;
                        if was_running {
                            docker.scale_service(&svc, 0).await.map_err(JobError::Infra)?;
                            wait_for_service_stopped(docker, &svc).await;
                        }
                        Ok(was_running)
                    }
                    Err(e) if is_docker_not_found(&e) => Ok(false),
                    Err(e) => Err(JobError::Infra(e)),
                }
            }
            RuntimeTarget::Standalone => {
                let ids = list_standalone_app_container_ids(docker, &resource.app_name).await?;
                stop_container_list(docker, &ids).await
            }
        },
        TransferResourceKind::Compose => {
            if resource.is_stack {
                let services = list_stack_services(docker, &resource.app_name).await?;
                let mut was_running = false;
                for (svc_name, replicas) in services {
                    if replicas > 0 {
                        was_running = true;
                        docker.scale_service(&svc_name, 0).await.map_err(JobError::Infra)?;
                        wait_for_service_stopped(docker, &svc_name).await;
                    }
                }
                Ok(was_running)
            } else {
                let ids = list_compose_container_ids(docker, &resource.app_name).await?;
                stop_container_list(docker, &ids).await
            }
        }
        kind if kind.is_database() => match docker.inspect_container(&resource.app_name).await {
            Ok(info) => {
                let running = info
                    .state
                    .and_then(|s| s.status)
                    .is_some_and(|st| st == ContainerStateStatusEnum::RUNNING);
                if running {
                    docker
                        .stop_container(&resource.app_name, Some(30))
                        .await
                        .map_err(JobError::Infra)?;
                } else {
                    append_log(
                        log_path,
                        &format!("Database container '{}' already stopped", resource.app_name),
                    )
                    .await;
                }
                Ok(running)
            }
            Err(e) if is_docker_not_found(&e) => Ok(false),
            Err(e) => Err(JobError::Infra(e)),
        },
        _ => Ok(false),
    }
}

async fn restart_source_workload(
    db: &DatabaseConnection,
    source_ctx: &ServerContext,
    resource: &ResourceDescriptor,
    original_replicas: i32,
    log_path: &Option<String>,
) {
    let docker = source_ctx.docker();
    let target_replicas = u64::try_from(original_replicas.max(1)).unwrap_or(1);
    let res: Result<(), String> = match resource.kind {
        TransferResourceKind::Application => match source_ctx.runtime_target() {
            RuntimeTarget::Swarm => {
                let svc = swarm_service_name(&resource.app_name);
                docker.scale_service(&svc, target_replicas).await.map_err(|e| e.to_string())
            }
            RuntimeTarget::Standalone => {
                match list_standalone_app_container_ids(docker, &resource.app_name).await {
                    Ok(ids) => {
                        for id in ids {
                            if let Err(e) = docker.start_container_by_name(&id).await {
                                warn!(container = %id, error = %e, "failed to restart source standalone container");
                            }
                        }
                        Ok(())
                    }
                    Err(e) => Err(e.to_string()),
                }
            }
        },
        TransferResourceKind::Compose => {
            if resource.is_stack {
                match list_stack_services(docker, &resource.app_name).await {
                    Ok(services) => {
                        for (svc_name, _) in services {
                            if let Err(e) = docker.scale_service(&svc_name, target_replicas).await {
                                warn!(service = %svc_name, error = %e, "failed to restart source stack service");
                            }
                        }
                        Ok(())
                    }
                    Err(e) => Err(e.to_string()),
                }
            } else {
                match list_compose_container_ids(docker, &resource.app_name).await {
                    Ok(ids) => {
                        for id in ids {
                            if let Err(e) = docker.start_container_by_name(&id).await {
                                warn!(container = %id, error = %e, "failed to restart source compose container");
                            }
                        }
                        Ok(())
                    }
                    Err(e) => Err(e.to_string()),
                }
            }
        }
        kind if kind.is_database() => {
            docker.start_container_by_name(&resource.app_name).await.map_err(|e| e.to_string())
        }
        _ => Ok(()),
    };

    if let Err(e) = res {
        warn!(app_name = %resource.app_name, error = %e, "failed to restart source workload");
        append_log(log_path, &format!("Warning: could not restart source workload: {e}")).await;
    } else {
        let _ = set_resource_status(db, resource.kind, &resource.id, ApplicationStatus::Done).await;
        append_log(log_path, "Source workload restarted and intact").await;
    }
}

async fn cleanup_failed_target(
    target_ctx: &ServerContext,
    resource: &ResourceDescriptor,
    data_dir: &str,
    log_path: &Option<String>,
) {
    append_log(
        log_path,
        "Cleaning up unverified target workload (keeping copied volumes for resume)...",
    )
    .await;
    remove_workload_containers_and_files(target_ctx, resource, data_dir).await;
}

async fn remove_source_workload(
    source_ctx: &ServerContext,
    resource: &ResourceDescriptor,
    copied: &[CopiedVolumeRecord],
    remove_source_data: bool,
    data_dir: &str,
    log_path: &Option<String>,
) {
    remove_workload_containers_and_files(source_ctx, resource, data_dir).await;

    if remove_source_data {
        let mut removed = HashSet::new();
        for rec in copied {
            if rec.kind == "volume" && removed.insert(rec.source.clone()) {
                match source_ctx.docker().remove_volume(&rec.source).await {
                    Ok(()) => {
                        append_log(log_path, &format!("Removed source volume '{}'", rec.source))
                            .await;
                    }
                    Err(e) if is_docker_not_found(&e) => {}
                    Err(e) => {
                        warn!(volume = %rec.source, error = %e, "failed to remove source volume");
                        append_log(
                            log_path,
                            &format!(
                                "Warning: could not remove source volume '{}': {e}",
                                rec.source
                            ),
                        )
                        .await;
                    }
                }
            }
        }
    }
}

async fn remove_workload_containers_and_files(
    ctx: &ServerContext,
    resource: &ResourceDescriptor,
    data_dir: &str,
) {
    let docker = ctx.docker();
    match resource.kind {
        TransferResourceKind::Application => {
            match ctx.runtime_target() {
                RuntimeTarget::Swarm => {
                    let svc = swarm_service_name(&resource.app_name);
                    if let Err(e) = docker.remove_service(&svc).await
                        && !is_docker_not_found(&e)
                    {
                        warn!(service = %svc, error = %e, "failed to remove swarm service");
                    }
                }
                RuntimeTarget::Standalone => {
                    if let Ok(ids) =
                        list_standalone_app_container_ids(docker, &resource.app_name).await
                    {
                        for id in ids {
                            let _ = docker.remove_container(&id, true).await;
                        }
                    }
                }
            }
            let traefik_cfg = PathBuf::from(data_dir)
                .join("traefik")
                .join("dynamic")
                .join(format!("{}.yml", resource.app_name));
            let _ = ctx.remove_file_if_exists(&traefik_cfg).await;
            if let Ok(base) = oxploy_domain::path::OxployPath::new(data_dir)
                && let Ok(app_dir) = base.resolve(&format!("applications/{}", resource.app_name))
            {
                let _ = ctx.remove_dir_all_if_exists(&app_dir).await;
            }
        }
        TransferResourceKind::Compose => {
            if resource.is_stack {
                let cmd = format!("docker stack rm {}", shell_quote(&resource.app_name));
                let _ = ctx.executor().exec(&cmd).await;
            } else if let Ok(ids) = list_compose_container_ids(docker, &resource.app_name).await {
                for id in ids {
                    let _ = docker.remove_container(&id, true).await;
                }
            }
            docker.disconnect_proxy_containers_from_network(&resource.app_name).await;
            if let Ok(base) = oxploy_domain::path::OxployPath::new(data_dir)
                && let Ok(compose_dir) = base.resolve(&format!(
                    "{}/{}",
                    oxploy_domain::constants::COMPOSE_PATH,
                    resource.app_name
                ))
            {
                let _ = ctx.remove_dir_all_if_exists(&compose_dir).await;
            }
        }
        kind if kind.is_database() => {
            if let Err(e) = docker.remove_container(&resource.app_name, true).await
                && !is_docker_not_found(&e)
            {
                warn!(container = %resource.app_name, error = %e, "failed to remove db container");
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Target start, verify, and atomic pointer switch
// ---------------------------------------------------------------------------

async fn start_target_workload(
    db: &DatabaseConnection,
    transfer: &resource_transfer::Model,
    resource: &ResourceDescriptor,
    data_dir: &str,
    cancel: &CancelScope,
    log_path: &Option<String>,
) -> JobResult<()> {
    // Explicit "local" sentinel prevents `job.server_id.or(resource.server_id)`
    // in deploy/db_deploy from falling back to the still-unswitched source server.
    let target_server_arg = match transfer.target_server_id.as_deref() {
        Some(id) if !id.is_empty() => Some(id.to_owned()),
        _ => Some("local".to_owned()),
    };
    let deploy_log = log_path
        .clone()
        .unwrap_or_else(|| format!("{data_dir}/transfers/{}.log", transfer.transfer_id));

    match resource.kind {
        TransferResourceKind::Application => {
            let app = find_application_by_id(db, &resource.id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(|| JobError::NotFound {
                resource_type: "application".to_owned(),
                id: resource.id.clone(),
            })?;
            let deployment = create_deployment(
                db,
                format!("Move to {}", transfer.target_server_id.as_deref().unwrap_or("local")),
                deploy_log.clone(),
                Some(app.application_id.clone()),
                None,
            )
            .await
            .map_err(JobError::Database)?;

            let mut deploy_job = build_application_deploy_job(
                db,
                &app,
                deployment.deployment_id,
                deploy_log,
                target_server_arg,
                data_dir.to_owned(),
            )
            .await?;
            // Rehydrate secrets at execution time, matching QueueDispatcher.
            deploy_job.build_secrets = app.build_secrets.clone();
            Box::pin(crate::deploy::run_application_deploy(db, deploy_job, cancel)).await?;
            Ok(())
        }
        TransferResourceKind::Compose => {
            let comp = find_compose_by_id(db, &resource.id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(|| JobError::NotFound {
                    resource_type: "compose".to_owned(),
                    id: resource.id.clone(),
                })?;
            let deployment = create_deployment(
                db,
                format!("Move to {}", transfer.target_server_id.as_deref().unwrap_or("local")),
                deploy_log.clone(),
                None,
                Some(comp.compose_id.clone()),
            )
            .await
            .map_err(JobError::Database)?;

            let compose_job = ComposeDeployJob {
                deployment_id: deployment.deployment_id,
                compose_id: comp.compose_id,
                environment_id: comp.environment_id,
                app_name: comp.app_name,
                randomize: comp.randomize,
                suffix: comp.suffix,
                compose_type: format!("{:?}", comp.compose_type).to_lowercase(),
                isolated_deployment: comp.isolated_deployment,
                isolated_deployments_volume: comp.isolated_deployments_volume,
                server_id: target_server_arg,
                log_path: deploy_log,
                fresh_volumes: false,
                fresh_volumes_confirmed: false,
                data_dir: data_dir.to_owned(),
            };
            Box::pin(crate::deploy::run_compose_deploy(db, compose_job, cancel)).await?;
            Ok(())
        }
        kind if kind.is_database() => {
            let db_type = to_database_deploy_type(kind).ok_or_else(|| {
                JobError::Other(format!("unexpected database kind: {}", kind.as_str()))
            })?;
            let deployment = create_deployment(
                db,
                format!("Move to {}", transfer.target_server_id.as_deref().unwrap_or("local")),
                deploy_log.clone(),
                None,
                None,
            )
            .await
            .map_err(JobError::Database)?;

            let db_job = DatabaseDeployJob {
                deployment_id: deployment.deployment_id,
                database_type: db_type,
                database_id: resource.id.clone(),
                server_id: target_server_arg,
                data_dir: data_dir.to_owned(),
                log_path: deploy_log,
                upgrade_to: None,
            };
            crate::db_deploy::run_database_deploy(db, db_job).await?;
            Ok(())
        }
        _ => Err(JobError::Other(format!("unsupported resource kind {}", resource.kind))),
    }
}

async fn verify_target_workload(
    target_ctx: &ServerContext,
    resource: &ResourceDescriptor,
    copied: &[CopiedVolumeRecord],
    cancel: &CancelScope,
    log_path: &Option<String>,
) -> JobResult<()> {
    let docker = target_ctx.docker();

    // 1. Confirm every copied named Docker volume exists on the target.
    for rec in copied {
        if rec.kind == "volume" {
            docker.inspect_volume(&rec.target).await.map_err(|e| {
                JobError::DeployFailed(format!(
                    "target volume '{}' missing during verification: {e}",
                    rec.target
                ))
            })?;
        }
    }

    // 2. Poll until the target workload reports running and healthy (up to VERIFY_TIMEOUT).
    let deadline = Instant::now() + VERIFY_TIMEOUT;
    let mut last_reason = "workload not yet running".to_owned();
    let mut db_confirmed_once = false;

    loop {
        cancel.check()?;
        match check_target_ready(target_ctx, resource).await {
            Ok(true) => {
                if resource.kind.is_database() && !db_confirmed_once {
                    // Brief stability check so an engine that crashes on first start is caught.
                    db_confirmed_once = true;
                    cancel
                        .until_stopped(async {
                            tokio::time::sleep(POLL_INTERVAL).await;
                            Ok(())
                        })
                        .await?;
                    continue;
                }
                append_log(
                    log_path,
                    &format!("Verified '{}' is running on target server", resource.app_name),
                )
                .await;
                return Ok(());
            }
            Ok(false) => {
                db_confirmed_once = false;
            }
            Err(reason) => {
                db_confirmed_once = false;
                last_reason = reason;
            }
        }

        if Instant::now() >= deadline {
            return Err(JobError::DeployFailed(format!(
                "target verification timed out for '{}': {last_reason}",
                resource.app_name
            )));
        }

        cancel
            .until_stopped(async {
                tokio::time::sleep(POLL_INTERVAL).await;
                Ok(())
            })
            .await?;
    }
}

/// Returns `Ok(true)` when the workload is running (and healthy if a healthcheck
/// is configured), `Ok(false)` while still starting, or `Err(reason)` when
/// definitely unhealthy or failed.
async fn check_target_ready(
    target_ctx: &ServerContext,
    resource: &ResourceDescriptor,
) -> Result<bool, String> {
    let docker = target_ctx.docker();
    match resource.kind {
        TransferResourceKind::Application => match target_ctx.runtime_target() {
            RuntimeTarget::Swarm => {
                let svc = swarm_service_name(&resource.app_name);
                docker.inspect_service(&svc).await.map_err(|e| format!("service missing: {e}"))?;
                let tasks = docker
                    .list_tasks(Some(service_task_filter(&svc)))
                    .await
                    .map_err(|e| format!("failed to list tasks: {e}"))?;
                let running = tasks
                    .iter()
                    .any(|t| t.status.as_ref().and_then(|s| s.state) == Some(TaskState::RUNNING));
                Ok(running)
            }
            RuntimeTarget::Standalone => {
                let ids = list_standalone_app_container_ids(docker, &resource.app_name)
                    .await
                    .map_err(|e| e.to_string())?;
                check_containers_ready(docker, &ids).await
            }
        },
        TransferResourceKind::Compose => {
            if resource.is_stack {
                let services = list_stack_services(docker, &resource.app_name)
                    .await
                    .map_err(|e| e.to_string())?;
                if services.is_empty() {
                    return Err("no stack services found on target".to_owned());
                }
                for (svc_name, desired) in services {
                    if desired == 0 {
                        continue;
                    }
                    let tasks = docker
                        .list_tasks(Some(service_task_filter(&svc_name)))
                        .await
                        .map_err(|e| format!("failed to list stack tasks: {e}"))?;
                    if !tasks.iter().any(|t| {
                        t.status.as_ref().and_then(|s| s.state) == Some(TaskState::RUNNING)
                    }) {
                        return Ok(false);
                    }
                }
                Ok(true)
            } else {
                let ids = list_compose_container_ids(docker, &resource.app_name)
                    .await
                    .map_err(|e| e.to_string())?;
                check_containers_ready(docker, &ids).await
            }
        }
        kind if kind.is_database() => {
            check_containers_ready(docker, std::slice::from_ref(&resource.app_name)).await
        }
        _ => Err(format!("unsupported resource kind {}", resource.kind)),
    }
}

async fn check_containers_ready(docker: &DockerClient, ids: &[String]) -> Result<bool, String> {
    if ids.is_empty() {
        return Err("no containers found on target".to_owned());
    }
    let mut running_count = 0_usize;
    for id in ids {
        let info = docker
            .inspect_container(id)
            .await
            .map_err(|e| format!("container '{id}' inspect failed: {e}"))?;
        let Some(state) = info.state else {
            return Ok(false);
        };
        match state.status {
            Some(ContainerStateStatusEnum::RUNNING) => {
                match state.health.as_ref().and_then(|h| h.status) {
                    Some(HealthStatusEnum::UNHEALTHY) => {
                        return Err(format!("container '{id}' reported unhealthy"));
                    }
                    Some(HealthStatusEnum::STARTING) => return Ok(false),
                    _ => running_count += 1,
                }
            }
            Some(ContainerStateStatusEnum::RESTARTING) => {
                return Err(format!("container '{id}' is crash-looping (restarting)"));
            }
            Some(ContainerStateStatusEnum::EXITED | ContainerStateStatusEnum::DEAD) => {
                let code = state.exit_code.unwrap_or(-1);
                if code != 0 {
                    return Err(format!("container '{id}' exited with code {code}"));
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(running_count > 0)
}

async fn switch_resource_server_pointer(
    db: &DatabaseConnection,
    transfer: &resource_transfer::Model,
    resource: &ResourceDescriptor,
) -> JobResult<()> {
    let target_server_id = canonical_server_id(transfer.target_server_id.as_deref());
    let kept_network_id = filter_network_id_for_server(
        db,
        resource.network_id.as_deref(),
        target_server_id.as_deref(),
    )
    .await?;
    let kept_network_ids =
        filter_network_ids_for_server(db, &resource.network_ids, target_server_id.as_deref())
            .await?;

    let tx = db.begin().await.map_err(JobError::Database)?;

    match resource.kind {
        TransferResourceKind::Application => {
            if let Some(row) = application::Entity::find_by_id(resource.id.clone())
                .one(&tx)
                .await
                .map_err(JobError::Database)?
            {
                let mut active: application::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.network_ids = Set(kept_network_ids);
                active.application_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
        TransferResourceKind::Compose => {
            if let Some(row) = compose::Entity::find_by_id(resource.id.clone())
                .one(&tx)
                .await
                .map_err(JobError::Database)?
            {
                let mut active: compose::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.compose_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
        TransferResourceKind::Postgres => {
            if let Some(row) = postgres::Entity::find_by_id(resource.id.clone())
                .one(&tx)
                .await
                .map_err(JobError::Database)?
            {
                let mut active: postgres::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.network_ids = Set(kept_network_ids);
                active.application_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
        TransferResourceKind::Mysql => {
            if let Some(row) = mysql::Entity::find_by_id(resource.id.clone())
                .one(&tx)
                .await
                .map_err(JobError::Database)?
            {
                let mut active: mysql::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.network_ids = Set(kept_network_ids);
                active.application_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
        TransferResourceKind::Mariadb => {
            if let Some(row) = mariadb::Entity::find_by_id(resource.id.clone())
                .one(&tx)
                .await
                .map_err(JobError::Database)?
            {
                let mut active: mariadb::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.network_ids = Set(kept_network_ids);
                active.application_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
        TransferResourceKind::Mongo => {
            if let Some(row) = mongo::Entity::find_by_id(resource.id.clone())
                .one(&tx)
                .await
                .map_err(JobError::Database)?
            {
                let mut active: mongo::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.network_ids = Set(kept_network_ids);
                active.application_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
        TransferResourceKind::Redis => {
            if let Some(row) = redis::Entity::find_by_id(resource.id.clone())
                .one(&tx)
                .await
                .map_err(JobError::Database)?
            {
                let mut active: redis::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.network_ids = Set(kept_network_ids);
                active.application_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
        TransferResourceKind::Libsql => {
            if let Some(row) = libsql::Entity::find_by_id(resource.id.clone())
                .one(&tx)
                .await
                .map_err(JobError::Database)?
            {
                let mut active: libsql::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.network_ids = Set(kept_network_ids);
                active.application_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
        // The eight engines in `engine_database` (P07.S08, P07.S11): the table has no column for
        // more networks than the one, so the one that is kept is all.
        _ => {
            if let Some(engine) = Engine::of_transfer_kind(resource.kind)
                && let Some(row) = engine_database::Entity::find_by_id(resource.id.clone())
                    .filter(engine_database::Column::Engine.eq(engine.slug()))
                    .one(&tx)
                    .await
                    .map_err(JobError::Database)?
            {
                let mut active: engine_database::ActiveModel = row.into();
                active.server_id = Set(target_server_id.clone());
                active.network_id = Set(kept_network_id);
                active.application_status = Set(ApplicationStatus::Done);
                active.update(&tx).await.map_err(JobError::Database)?;
            }
        }
    }

    resource_transfer::Entity::update_many()
        .col_expr(
            resource_transfer::Column::Phase,
            sea_orm::sea_query::Expr::value(TransferPhase::RemovingSource.as_str()),
        )
        .col_expr(
            resource_transfer::Column::UpdatedAt,
            sea_orm::sea_query::Expr::current_timestamp().into(),
        )
        .filter(resource_transfer::Column::TransferId.eq(&transfer.transfer_id))
        .exec(&tx)
        .await
        .map_err(JobError::Database)?;

    tx.commit().await.map_err(JobError::Database)?;
    info!(
        transfer_id = %transfer.transfer_id,
        resource_type = resource.kind.as_str(),
        resource_id = %resource.id,
        target_server_id = ?target_server_id,
        "switched resource server pointer after verification"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Internal DB & Docker helpers
// ---------------------------------------------------------------------------

async fn load_resource_descriptor(
    db: &DatabaseConnection,
    kind: TransferResourceKind,
    id: &str,
) -> JobResult<ResourceDescriptor> {
    let not_found =
        || JobError::NotFound { resource_type: kind.as_str().to_owned(), id: id.to_owned() };
    match kind {
        TransferResourceKind::Application => {
            let row = find_application_by_id(db, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.application_id,
                app_name: row.app_name,
                is_stack: false,
                network_id: row.network_id,
                network_ids: row.network_ids,
            })
        }
        TransferResourceKind::Compose => {
            let row = find_compose_by_id(db, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.compose_id,
                app_name: row.app_name,
                is_stack: matches!(row.compose_type, ComposeType::Stack),
                network_id: row.network_id,
                network_ids: None,
            })
        }
        TransferResourceKind::Postgres => {
            let row = find_postgres_by_id(db, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.postgres_id,
                app_name: row.app_name,
                is_stack: false,
                network_id: row.network_id,
                network_ids: row.network_ids,
            })
        }
        TransferResourceKind::Mysql => {
            let row = find_mysql_by_id(db, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.mysql_id,
                app_name: row.app_name,
                is_stack: false,
                network_id: row.network_id,
                network_ids: row.network_ids,
            })
        }
        TransferResourceKind::Mariadb => {
            let row = find_mariadb_by_id(db, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.mariadb_id,
                app_name: row.app_name,
                is_stack: false,
                network_id: row.network_id,
                network_ids: row.network_ids,
            })
        }
        TransferResourceKind::Mongo => {
            let row = find_mongo_by_id(db, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.mongo_id,
                app_name: row.app_name,
                is_stack: false,
                network_id: row.network_id,
                network_ids: row.network_ids,
            })
        }
        TransferResourceKind::Redis => {
            let row = find_redis_by_id(db, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.redis_id,
                app_name: row.app_name,
                is_stack: false,
                network_id: row.network_id,
                network_ids: row.network_ids,
            })
        }
        TransferResourceKind::Libsql => {
            let row = find_libsql_by_id(db, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.libsql_id,
                app_name: row.app_name,
                is_stack: false,
                network_id: row.network_id,
                network_ids: row.network_ids,
            })
        }
        // The eight engines in `engine_database` (P07.S08, P07.S11).
        _ => {
            let row = find_database_of_kind(db, kind, id)
                .await
                .map_err(JobError::Database)?
                .ok_or_else(not_found)?;
            Ok(ResourceDescriptor {
                kind,
                id: row.id,
                app_name: row.app_name,
                is_stack: false,
                network_id: row.network_id,
                network_ids: None,
            })
        }
    }
}

async fn set_resource_status(
    db: &DatabaseConnection,
    kind: TransferResourceKind,
    id: &str,
    status: ApplicationStatus,
) -> Result<(), sea_orm::DbErr> {
    use oxploy_infra::db::services::infra::{
        update_libsql_status, update_mariadb_status, update_mongo_status, update_mysql_status,
        update_postgres_status, update_redis_status,
    };
    match kind {
        TransferResourceKind::Application => {
            if let Some(row) = find_application_by_id(db, id).await? {
                let mut active: application::ActiveModel = row.into();
                active.application_status = Set(status);
                active.update(db).await?;
            }
        }
        TransferResourceKind::Compose => {
            if let Some(row) = find_compose_by_id(db, id).await? {
                let mut active: compose::ActiveModel = row.into();
                active.compose_status = Set(status);
                active.update(db).await?;
            }
        }
        TransferResourceKind::Postgres => {
            let _ = update_postgres_status(db, id, status).await?;
        }
        TransferResourceKind::Mysql => {
            let _ = update_mysql_status(db, id, status).await?;
        }
        TransferResourceKind::Mariadb => {
            let _ = update_mariadb_status(db, id, status).await?;
        }
        TransferResourceKind::Mongo => {
            let _ = update_mongo_status(db, id, status).await?;
        }
        TransferResourceKind::Redis => {
            let _ = update_redis_status(db, id, status).await?;
        }
        TransferResourceKind::Libsql => {
            let _ = update_libsql_status(db, id, status).await?;
        }
        // The eight engines in `engine_database` (P07.S08, P07.S11).
        _ => {
            if let Some(engine) = Engine::of_transfer_kind(kind) {
                set_database_status(db, engine, id, status).await?;
            }
        }
    }
    Ok(())
}

/// The job of a deploy of `app`, as a cascade queues it and as a move to
/// another server runs it.
///
/// It carries what the job of a deploy the API queues does: the four shared
/// columns of a `github`, `gitlab`, `bitbucket` or `gitea` source, and the
/// columns of the host of the last three ([`HostColumns`]), which its clone
/// reads before them (GIT-030). Of a `git` source it carries the shared
/// `repository`, `branch` and `build_path`, over which the deploy puts its
/// `custom_git_url`, `custom_git_branch` and `custom_git_build_path` where
/// those hold something (`apply_custom_git`), so that its clone falls back on
/// the shared two where they are empty (GIT-049) and it builds from the shared
/// path where the custom one is empty (GIT-058).
///
/// # Errors
///
/// [`JobError::Database`] when the GitHub account of a `github` application
/// cannot be read, as its clone would not know which GitHub to go to.
pub(crate) async fn build_application_deploy_job(
    db: &DatabaseConnection,
    app: &application::Model,
    deployment_id: String,
    log_path: String,
    target_server_arg: Option<String>,
    data_dir: String,
) -> JobResult<DeployJob> {
    use oxploy_infra::db::entities::enums::SourceType;

    let source_type = match app.source_type {
        SourceType::Github => "github",
        SourceType::Gitlab => "gitlab",
        SourceType::Bitbucket => "bitbucket",
        SourceType::Azure => "azure",
        SourceType::Gitea => "gitea",
        SourceType::Git => "git",
        SourceType::Docker => "docker",
        SourceType::Drop => "drop",
        SourceType::Dockerfile => "dockerfile",
    };
    let (repository, owner, branch, build_path) = match app.source_type {
        // The shared `repository`, `branch` and `build_path`, as the API's job
        // carries them: the deploy puts the `custom_git_url`, the
        // `custom_git_branch` and the `custom_git_build_path` over them where
        // those hold something (GIT-049, GIT-058).
        SourceType::Git => {
            (app.repository.clone(), None, app.branch.clone(), app.build_path.clone())
        }
        SourceType::Docker => (None, None, None, None),
        SourceType::Drop => (None, None, None, app.drop_build_path.clone()),
        SourceType::Dockerfile => (None, None, None, app.build_path.clone()),
        // The four shared columns, as the API's job carries them.
        SourceType::Github
        | SourceType::Gitlab
        | SourceType::Bitbucket
        | SourceType::Azure
        | SourceType::Gitea => {
            (app.repository.clone(), app.owner.clone(), app.branch.clone(), app.build_path.clone())
        }
    };

    let gitea_url = if source_type == "gitea"
        && let Some(ref gitea_id) = app.gitea_id
        && let Ok(Some(g)) = gitea::Entity::find_by_id(gitea_id).one(db).await
    {
        Some(g.gitea_url)
    } else {
        None
    };

    // Where a `github` source is cloned from: the pages of the GitHub its
    // account is on, github.com when it names no account or its account is
    // on GitHub's own (GIT-029).
    let github_host = if source_type == "github" {
        crate::deploy::github_clone_host(db, app.github_id.as_deref()).await?
    } else {
        None
    };

    Ok(DeployJob {
        deployment_id,
        application_id: app.application_id.clone(),
        environment_id: app.environment_id.clone(),
        build_type: app.build_type.into(),
        source_type: source_type.to_owned(),
        docker_image: app.docker_image.clone(),
        registry_url: app.registry_url.clone(),
        registry_id: app.registry_id.clone(),
        repository,
        owner,
        branch,
        build_path,
        dockerfile: app.dockerfile.clone(),
        docker_build_stage: app.docker_build_stage.clone(),
        build_args: app.build_args.clone(),
        build_secrets: None,
        command: app.command.clone(),
        args: app.args.as_ref().map(ToString::to_string),
        replicas: app.replicas,
        enable_submodules: app.enable_submodules,
        clean_cache: app.clean_cache,
        git_lfs_enabled: app.git_lfs_enabled,
        git_shallow_clone_enabled: app.git_shallow_clone_enabled,
        git_commit_sha: app.git_commit_sha.clone(),
        app_name: app.app_name.clone(),
        server_id: target_server_arg,
        network_id: None,
        group_log_path: None,
        internal_port: None,
        is_preview: false,
        preview_deployment_id: None,
        log_path,
        ssh_key_path: None,
        git_token: None,
        gitea_url,
        data_dir,
        rollback_id: None,
        pull_request_head: None,
        is_public_pull_request: false,
        github_id: None,
        github_host,
        host_columns: HostColumns::of(app),
    })
}

async fn filter_network_id_for_server(
    db: &DatabaseConnection,
    network_id: Option<&str>,
    target_server_id: Option<&str>,
) -> JobResult<Option<String>> {
    let Some(id) = network_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let Some(row) =
        network::Entity::find_by_id(id.to_owned()).one(db).await.map_err(JobError::Database)?
    else {
        return Ok(None);
    };
    if canonical_server_id(row.server_id.as_deref()) == canonical_server_id(target_server_id) {
        Ok(Some(id.to_owned()))
    } else {
        Ok(None)
    }
}

async fn filter_network_ids_for_server(
    db: &DatabaseConnection,
    network_ids: &Option<serde_json::Value>,
    target_server_id: Option<&str>,
) -> JobResult<Option<serde_json::Value>> {
    let Some(serde_json::Value::Array(items)) = network_ids else {
        return Ok(network_ids.clone());
    };
    let raw: Vec<String> = items
        .iter()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if raw.is_empty() {
        return Ok(Some(serde_json::Value::Array(Vec::new())));
    }
    let rows = network::Entity::find()
        .filter(network::Column::NetworkId.is_in(raw.clone()))
        .all(db)
        .await
        .map_err(JobError::Database)?;
    let target_canon = canonical_server_id(target_server_id);
    let kept: Vec<serde_json::Value> = raw
        .into_iter()
        .filter(|entry| {
            rows.iter()
                .find(|r| r.network_id == *entry)
                .is_none_or(|r| canonical_server_id(r.server_id.as_deref()) == target_canon)
        })
        .map(serde_json::Value::String)
        .collect();
    Ok(Some(serde_json::Value::Array(kept)))
}

fn service_task_filter(service_name: &str) -> HashMap<String, Vec<String>> {
    let mut filters = HashMap::new();
    filters.insert("service".to_owned(), vec![service_name.to_owned()]);
    filters
}

async fn wait_for_service_stopped(docker: &DockerClient, service_name: &str) {
    let deadline = Instant::now() + STOP_WAIT_TIMEOUT;
    loop {
        match docker.list_tasks(Some(service_task_filter(service_name))).await {
            Ok(tasks) => {
                let any_running = tasks.iter().any(|t| {
                    matches!(
                        t.status.as_ref().and_then(|s| s.state),
                        Some(TaskState::RUNNING | TaskState::STARTING | TaskState::PREPARING)
                    )
                });
                if !any_running {
                    return;
                }
            }
            Err(_) => return,
        }
        if Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

async fn stop_container_list(docker: &DockerClient, ids: &[String]) -> JobResult<bool> {
    let mut was_running = false;
    for id in ids {
        if let Ok(info) = docker.inspect_container(id).await
            && info
                .state
                .and_then(|s| s.status)
                .is_some_and(|st| st == ContainerStateStatusEnum::RUNNING)
        {
            was_running = true;
            docker.stop_container(id, Some(30)).await.map_err(JobError::Infra)?;
        }
    }
    Ok(was_running)
}

async fn list_standalone_app_container_ids(
    docker: &DockerClient,
    app_name: &str,
) -> JobResult<Vec<String>> {
    let containers = docker.list_containers().await.map_err(JobError::Infra)?;
    Ok(containers
        .into_iter()
        .filter(|c| {
            let labels = c.labels.as_ref();
            labels.and_then(|l| l.get("com.oxploy.app-name")).is_some_and(|v| v == app_name)
                && labels
                    .and_then(|l| l.get("com.oxploy.runtime"))
                    .is_some_and(|v| v == RuntimeTarget::Standalone.as_str())
        })
        .filter_map(|c| c.id)
        .collect())
}

async fn list_compose_container_ids(
    docker: &DockerClient,
    app_name: &str,
) -> JobResult<Vec<String>> {
    let mut filters = HashMap::new();
    filters.insert("label".to_owned(), vec![format!("com.docker.compose.project={app_name}")]);
    let options = ListContainersOptionsBuilder::default().all(true).filters(&filters).build();
    let containers =
        docker.bollard().list_containers(Some(options)).await.map_err(JobError::Docker)?;
    Ok(containers
        .into_iter()
        .filter(|c| {
            c.labels
                .as_ref()
                .is_none_or(|l| l.get("com.docker.compose.oneoff").is_none_or(|v| v != "True"))
        })
        .filter_map(|c| c.id)
        .collect())
}

async fn list_stack_services(
    docker: &DockerClient,
    app_name: &str,
) -> JobResult<Vec<(String, i64)>> {
    let mut filters = HashMap::new();
    filters.insert("label".to_owned(), vec![format!("com.docker.stack.namespace={app_name}")]);
    let services = docker.list_services(Some(filters)).await.map_err(JobError::Infra)?;
    Ok(services
        .into_iter()
        .filter_map(|s| {
            let spec = s.spec?;
            let name = spec.name?;
            let replicas =
                spec.mode.and_then(|m| m.replicated).and_then(|r| r.replicas).unwrap_or(1);
            Some((name, replicas))
        })
        .collect())
}

async fn directory_exists_on(ctx: &ServerContext, path: &str) -> bool {
    if ctx.is_local() {
        return tokio::fs::metadata(Path::new(path)).await.is_ok_and(|m| m.is_dir());
    }
    let cmd = format!("[ -d {} ] && echo yes || echo no", shell_quote(path));
    ctx.executor().exec(&cmd).await.is_ok_and(|out| out.success() && out.stdout.trim() == "yes")
}

fn parse_copied_volumes(raw: &Option<serde_json::Value>) -> Vec<CopiedVolumeRecord> {
    raw.as_ref()
        .and_then(|v| serde_json::from_value::<Vec<CopiedVolumeRecord>>(v.clone()).ok())
        .unwrap_or_default()
}

fn is_docker_not_found(err: &InfraError) -> bool {
    matches!(
        err,
        InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404 | 503,
            ..
        })
    )
}

const fn to_service_type(kind: TransferResourceKind) -> ServiceType {
    match kind {
        TransferResourceKind::Application => ServiceType::Application,
        TransferResourceKind::Compose => ServiceType::Compose,
        TransferResourceKind::Postgres => ServiceType::Postgres,
        TransferResourceKind::Mysql => ServiceType::Mysql,
        TransferResourceKind::Mariadb => ServiceType::Mariadb,
        TransferResourceKind::Mongo => ServiceType::Mongo,
        TransferResourceKind::Redis => ServiceType::Redis,
        TransferResourceKind::Libsql => ServiceType::Libsql,
        // The row names its engine, so one service type serves the eight.
        TransferResourceKind::Keydb
        | TransferResourceKind::Dragonfly
        | TransferResourceKind::Clickhouse
        | TransferResourceKind::Sqlite
        | TransferResourceKind::Valkey
        | TransferResourceKind::Postgis
        | TransferResourceKind::Timescaledb
        | TransferResourceKind::Rustfs => ServiceType::EngineDatabase,
    }
}

pub(crate) const fn to_database_deploy_type(
    kind: TransferResourceKind,
) -> Option<DatabaseDeployType> {
    match kind {
        TransferResourceKind::Postgres => Some(DatabaseDeployType::Postgres),
        TransferResourceKind::Mysql => Some(DatabaseDeployType::Mysql),
        TransferResourceKind::Mariadb => Some(DatabaseDeployType::Mariadb),
        TransferResourceKind::Mongo => Some(DatabaseDeployType::Mongo),
        TransferResourceKind::Redis => Some(DatabaseDeployType::Redis),
        TransferResourceKind::Libsql => Some(DatabaseDeployType::Libsql),
        TransferResourceKind::Keydb
        | TransferResourceKind::Dragonfly
        | TransferResourceKind::Clickhouse
        | TransferResourceKind::Sqlite
        | TransferResourceKind::Valkey
        | TransferResourceKind::Postgis
        | TransferResourceKind::Timescaledb
        | TransferResourceKind::Rustfs => Engine::of_transfer_kind(kind),
        TransferResourceKind::Application | TransferResourceKind::Compose => None,
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
