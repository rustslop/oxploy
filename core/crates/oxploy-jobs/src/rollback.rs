//! Rollback snapshot capture, retention pruning, and config restoration
//! (APP-008, APP-009, P05.S07).

use std::collections::{HashMap, HashSet};

use bollard::models::{
    EndpointPortConfig, EndpointPortConfigProtocolEnum, EndpointPortConfigPublishModeEnum, Mount,
    MountTypeEnum,
};
use oxploy_domain::rollback::{
    DEFAULT_ROLLBACK_RETENTION_COUNT, ROLLBACK_LOCAL_REPO_PREFIX, RollbackContext,
    RollbackMountSnapshot, RollbackPortSnapshot, split_image_repo_tag,
};
use oxploy_infra::db::entities::enums::{
    HealthCheckType, MountType, ProtocolType, PublishModeType,
};
use oxploy_infra::db::entities::{application, rollback};
use oxploy_infra::db::services::core::find_web_server_settings;
use oxploy_infra::db::services::infra::{
    clear_deployment_rollback_ref, create_rollback_in, delete_rollback_in,
    find_all_rollback_images, find_mounts_by_application, find_ports_by_application,
    find_rollbacks_by_application, set_deployment_rollback_ref,
};
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::{FileApi, ServerContext};
use sea_orm::{DatabaseConnection, TransactionTrait};
use tracing::{debug, info, instrument, warn};

use crate::build::generate_image_tag_with_prefix;
use crate::cancel::CancelScope;
use crate::deploy::{
    append_log, file_mount_host_path, push_image_on_server, resolve_registry_auth, shell_quote,
};
use crate::job::DeployJob;
use crate::{JobError, JobResult};

/// Capture the full runtime configuration of an application for a rollback
/// snapshot. Registry credentials are never embedded; only registry IDs are
/// recorded.
// Crate-internal helper; every caller passes a std-hashed HashMap.
#[allow(clippy::implicit_hasher)]
#[instrument(skip(db, app, env_vars), fields(application_id = %app.application_id, app_name = %app.app_name))]
pub async fn capture_rollback_context(
    db: &DatabaseConnection,
    app: &application::Model,
    env_vars: &HashMap<String, String>,
    vault_references: &HashMap<String, String>,
    internal_port: Option<i32>,
) -> JobResult<RollbackContext> {
    // A variable that read a secret of a vault provider is recorded by what
    // `vault_references` holds for it, with the secret back as its reference:
    // no secret is ever stored (P15.S05).
    let recorded_env: HashMap<String, String> = env_vars
        .iter()
        .map(|(key, value)| {
            (key.clone(), vault_references.get(key).cloned().unwrap_or_else(|| value.clone()))
        })
        .collect();
    let port_rows =
        find_ports_by_application(db, &app.application_id).await.map_err(JobError::Database)?;
    let ports = port_rows
        .into_iter()
        .map(|p| RollbackPortSnapshot {
            target_port: p.target_port,
            published_port: p.published_port,
            protocol: match p.protocol {
                ProtocolType::Tcp => "tcp".to_owned(),
                ProtocolType::Udp => "udp".to_owned(),
            },
            publish_mode: match p.publish_mode {
                PublishModeType::Ingress => "ingress".to_owned(),
                PublishModeType::Host => "host".to_owned(),
            },
        })
        .collect();

    let mount_rows =
        find_mounts_by_application(db, &app.application_id).await.map_err(JobError::Database)?;
    let mounts = mount_rows
        .into_iter()
        .map(|m| RollbackMountSnapshot {
            mount_type: match m.mount_type {
                MountType::Bind => "bind".to_owned(),
                MountType::Volume => "volume".to_owned(),
                MountType::File => "file".to_owned(),
            },
            host_path: m.host_path,
            volume_name: m.volume_name,
            file_path: m.file_path,
            content: m.content,
            mount_path: m.mount_path,
        })
        .collect();

    Ok(RollbackContext {
        application_id: app.application_id.clone(),
        app_name: app.app_name.clone(),
        environment_id: app.environment_id.clone(),
        server_id: app.server_id.clone(),
        network_id: app.network_id.clone(),
        network_ids: app.network_ids.clone(),
        detach_default_network: app.detach_default_network,
        rollback_registry_id: app.rollback_registry_id.clone(),
        registry_id: app.registry_id.clone(),
        build_registry_id: app.build_registry_id.clone(),
        registry_url: app.registry_url.clone(),
        env: app.env.clone(),
        env_vars: recorded_env,
        command: app.command.clone(),
        args: app.args.clone(),
        replicas: app.replicas,
        memory_limit: app.memory_limit.clone(),
        memory_reservation: app.memory_reservation.clone(),
        cpu_limit: app.cpu_limit.clone(),
        cpu_reservation: app.cpu_reservation.clone(),
        health_check_swarm: app.health_check_swarm.clone(),
        restart_policy_swarm: app.restart_policy_swarm.clone(),
        placement_swarm: app.placement_swarm.clone(),
        update_config_swarm: app.update_config_swarm.clone(),
        rollback_config_swarm: app.rollback_config_swarm.clone(),
        mode_swarm: app.mode_swarm.clone(),
        labels_swarm: app.labels_swarm.clone(),
        network_swarm: app.network_swarm.clone(),
        stop_grace_period_swarm: app.stop_grace_period_swarm,
        endpoint_spec_swarm: app.endpoint_spec_swarm.clone(),
        ulimits_swarm: app.ulimits_swarm.clone(),
        health_check_enabled: app.health_check_enabled,
        health_check_type: match app.health_check_type {
            HealthCheckType::Http => "http".to_owned(),
            HealthCheckType::Cmd => "cmd".to_owned(),
        },
        health_check_command: app.health_check_command.clone(),
        health_check_method: app.health_check_method.clone(),
        health_check_scheme: app.health_check_scheme.clone(),
        health_check_host: app.health_check_host.clone(),
        health_check_port: app.health_check_port,
        health_check_path: app.health_check_path.clone(),
        health_check_return_code: app.health_check_return_code,
        health_check_response_text: app.health_check_response_text.clone(),
        health_check_interval: app.health_check_interval,
        health_check_timeout: app.health_check_timeout,
        health_check_retries: app.health_check_retries,
        health_check_start_period: app.health_check_start_period,
        limits_memory_swap: app.limits_memory_swap.clone(),
        limits_memory_swappiness: app.limits_memory_swappiness,
        limits_cpuset: app.limits_cpuset.clone(),
        limits_cpu_shares: app.limits_cpu_shares,
        custom_docker_run_options: app.custom_docker_run_options.clone(),
        custom_labels: app.custom_labels.clone(),
        custom_network_aliases: app.custom_network_aliases.clone(),
        gpu_enabled: app.gpu_enabled,
        gpu_driver: app.gpu_driver.clone(),
        gpu_count: app.gpu_count.clone(),
        gpu_device_ids: app.gpu_device_ids.clone(),
        gpu_options: app.gpu_options.clone(),
        container_runtime: app.container_runtime.clone(),
        is_consistent_container_name_enabled: app.is_consistent_container_name_enabled,
        custom_container_name: app.custom_container_name.clone(),
        internal_port,
        ports,
        mounts,
    })
}

/// Overlay a recorded [`RollbackContext`] onto an [`application::Model`] for
/// redeploying without rebuilding.
#[must_use]
pub fn apply_rollback_context_to_app(
    base: &application::Model,
    ctx: &RollbackContext,
) -> application::Model {
    let mut restored = base.clone();
    restored.network_id.clone_from(&ctx.network_id);
    restored.network_ids.clone_from(&ctx.network_ids);
    restored.detach_default_network = ctx.detach_default_network;
    restored.rollback_registry_id.clone_from(&ctx.rollback_registry_id);
    restored.registry_id.clone_from(&ctx.registry_id);
    restored.build_registry_id.clone_from(&ctx.build_registry_id);
    restored.registry_url.clone_from(&ctx.registry_url);
    restored.env.clone_from(&ctx.env);
    restored.command.clone_from(&ctx.command);
    restored.args.clone_from(&ctx.args);
    restored.replicas = ctx.replicas;
    restored.memory_limit.clone_from(&ctx.memory_limit);
    restored.memory_reservation.clone_from(&ctx.memory_reservation);
    restored.cpu_limit.clone_from(&ctx.cpu_limit);
    restored.cpu_reservation.clone_from(&ctx.cpu_reservation);
    restored.health_check_swarm.clone_from(&ctx.health_check_swarm);
    restored.restart_policy_swarm.clone_from(&ctx.restart_policy_swarm);
    restored.placement_swarm.clone_from(&ctx.placement_swarm);
    restored.update_config_swarm.clone_from(&ctx.update_config_swarm);
    restored.rollback_config_swarm.clone_from(&ctx.rollback_config_swarm);
    restored.mode_swarm.clone_from(&ctx.mode_swarm);
    restored.labels_swarm.clone_from(&ctx.labels_swarm);
    restored.network_swarm.clone_from(&ctx.network_swarm);
    restored.stop_grace_period_swarm = ctx.stop_grace_period_swarm;
    restored.endpoint_spec_swarm.clone_from(&ctx.endpoint_spec_swarm);
    restored.ulimits_swarm.clone_from(&ctx.ulimits_swarm);
    restored.health_check_enabled = ctx.health_check_enabled;
    restored.health_check_type = match ctx.health_check_type.as_str() {
        "cmd" => HealthCheckType::Cmd,
        _ => HealthCheckType::Http,
    };
    restored.health_check_command.clone_from(&ctx.health_check_command);
    restored.health_check_method.clone_from(&ctx.health_check_method);
    restored.health_check_scheme.clone_from(&ctx.health_check_scheme);
    restored.health_check_host.clone_from(&ctx.health_check_host);
    restored.health_check_port = ctx.health_check_port;
    restored.health_check_path.clone_from(&ctx.health_check_path);
    restored.health_check_return_code = ctx.health_check_return_code;
    restored.health_check_response_text.clone_from(&ctx.health_check_response_text);
    restored.health_check_interval = ctx.health_check_interval;
    restored.health_check_timeout = ctx.health_check_timeout;
    restored.health_check_retries = ctx.health_check_retries;
    restored.health_check_start_period = ctx.health_check_start_period;
    restored.limits_memory_swap.clone_from(&ctx.limits_memory_swap);
    restored.limits_memory_swappiness = ctx.limits_memory_swappiness;
    restored.limits_cpuset.clone_from(&ctx.limits_cpuset);
    restored.limits_cpu_shares = ctx.limits_cpu_shares;
    restored.custom_docker_run_options.clone_from(&ctx.custom_docker_run_options);
    restored.custom_labels.clone_from(&ctx.custom_labels);
    restored.custom_network_aliases.clone_from(&ctx.custom_network_aliases);
    restored.gpu_enabled = ctx.gpu_enabled;
    restored.gpu_driver.clone_from(&ctx.gpu_driver);
    restored.gpu_count.clone_from(&ctx.gpu_count);
    restored.gpu_device_ids.clone_from(&ctx.gpu_device_ids);
    restored.gpu_options.clone_from(&ctx.gpu_options);
    restored.container_runtime.clone_from(&ctx.container_runtime);
    restored.is_consistent_container_name_enabled = ctx.is_consistent_container_name_enabled;
    restored.custom_container_name.clone_from(&ctx.custom_container_name);
    restored
}

/// Reconstruct Docker Swarm / Standalone port configs from a rollback snapshot.
#[must_use]
pub fn endpoint_ports_from_snapshot(ports: &[RollbackPortSnapshot]) -> Vec<EndpointPortConfig> {
    ports
        .iter()
        .map(|p| EndpointPortConfig {
            name: None,
            protocol: Some(match p.protocol.as_str() {
                "udp" => EndpointPortConfigProtocolEnum::UDP,
                _ => EndpointPortConfigProtocolEnum::TCP,
            }),
            target_port: Some(i64::from(p.target_port)),
            published_port: Some(i64::from(p.published_port)),
            publish_mode: Some(match p.publish_mode.as_str() {
                "host" => EndpointPortConfigPublishModeEnum::HOST,
                _ => EndpointPortConfigPublishModeEnum::INGRESS,
            }),
        })
        .collect()
}

/// Reconstruct and materialize Docker mounts from a rollback snapshot.
#[instrument(skip(server_ctx, mounts), fields(app_name = %app_name))]
pub async fn mounts_from_snapshot(
    app_name: &str,
    data_dir: &str,
    server_ctx: &ServerContext,
    mounts: &[RollbackMountSnapshot],
) -> JobResult<Vec<Mount>> {
    let mut resolved = Vec::with_capacity(mounts.len());
    for entry in mounts {
        let (mount_type, source) = match entry.mount_type.as_str() {
            "volume" => {
                let Some(vol) = entry.volume_name.as_deref().filter(|s| !s.is_empty()) else {
                    continue;
                };
                (MountTypeEnum::VOLUME, vol.to_owned())
            }
            "file" => {
                let Some(rel) = entry.file_path.as_deref().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let host_path = match file_mount_host_path(data_dir, app_name, rel) {
                    Ok(path) => path,
                    Err(e) => {
                        warn!(
                            app_name = %app_name,
                            file_path = %rel,
                            error = %e,
                            "rollback file mount path rejected, skipping"
                        );
                        continue;
                    }
                };
                if let Some(parent) = host_path.parent() {
                    if server_ctx.is_local() {
                        tokio::fs::create_dir_all(parent).await.map_err(JobError::Io)?;
                    } else {
                        let cmd = format!("mkdir -p {}", shell_quote(&parent.to_string_lossy()));
                        let out =
                            server_ctx.executor().exec(&cmd).await.map_err(JobError::Infra)?;
                        if !out.success() {
                            return Err(JobError::DeployFailed(format!(
                                "failed to create remote mount directory {}: {}",
                                parent.display(),
                                out.stderr
                            )));
                        }
                    }
                }
                server_ctx
                    .files()
                    .write(&host_path, entry.content.as_deref().unwrap_or_default().as_bytes())
                    .await
                    .map_err(JobError::Infra)?;
                (MountTypeEnum::BIND, host_path.to_string_lossy().into_owned())
            }
            _ => {
                let Some(host) = entry.host_path.as_deref().filter(|s| !s.is_empty()) else {
                    continue;
                };
                (MountTypeEnum::BIND, host.to_owned())
            }
        };

        resolved.push(Mount {
            target: Some(entry.mount_path.clone()),
            source: Some(source),
            typ: Some(mount_type),
            read_only: Some(false),
            ..Default::default()
        });
    }
    Ok(resolved)
}

/// Record a rollback snapshot after a successful application deploy, pushing
/// the image to `rollback_registry_id` when configured and pruning snapshots
/// beyond the `rollback_retention_count` setting.
// Crate-internal helper; every caller passes a std-hashed HashMap.
#[allow(clippy::implicit_hasher, clippy::too_many_arguments)]
#[instrument(skip(db, app, job, env_vars, vault_references, server_ctx, cancel), fields(
    application_id = %app.application_id,
    deployment_id = %job.deployment_id,
    deployed_image = %deployed_image,
))]
pub async fn record_rollback_snapshot(
    db: &DatabaseConnection,
    app: &application::Model,
    job: &DeployJob,
    deployed_image: &str,
    env_vars: &HashMap<String, String>,
    vault_references: &HashMap<String, String>,
    internal_port: Option<i32>,
    server_ctx: &ServerContext,
    cancel: &CancelScope,
) -> JobResult<rollback::Model> {
    let existing =
        find_rollbacks_by_application(db, &app.application_id).await.map_err(JobError::Database)?;
    let next_version = existing.iter().filter_map(|r| r.version).max().unwrap_or(0) + 1;

    let rollback_image =
        prepare_rollback_image(db, app, job, deployed_image, next_version, server_ctx, cancel)
            .await?;

    let context =
        capture_rollback_context(db, app, env_vars, vault_references, internal_port).await?;
    let context_json = serde_json::to_value(&context).map_err(|e| {
        JobError::DeployFailed(format!("failed to serialize rollback context: {e}"))
    })?;

    let tx = db.begin().await.map_err(JobError::Database)?;
    let created = create_rollback_in(
        &tx,
        job.deployment_id.clone(),
        Some(next_version),
        Some(rollback_image.clone()),
        Some(context_json),
    )
    .await
    .map_err(JobError::Database)?;
    set_deployment_rollback_ref(&tx, &job.deployment_id, &created.rollback_id)
        .await
        .map_err(JobError::Database)?;
    tx.commit().await.map_err(JobError::Database)?;

    append_log(
        &Some(job.log_path.clone()),
        &format!(
            "Recorded rollback snapshot v{next_version} (id: {}, image: {rollback_image})",
            created.rollback_id
        ),
    )
    .await;
    info!(
        rollback_id = %created.rollback_id,
        version = next_version,
        image = %rollback_image,
        "recorded rollback snapshot"
    );

    prune_excess_rollbacks(db, &app.application_id, server_ctx, &job.log_path).await?;

    Ok(created)
}

/// Tag and (when `rollback_registry_id` is configured) push the deployed image
/// so that it remains immutable and retrievable for rollback.
async fn prepare_rollback_image(
    db: &DatabaseConnection,
    app: &application::Model,
    job: &DeployJob,
    deployed_image: &str,
    version: i32,
    server_ctx: &ServerContext,
    cancel: &CancelScope,
) -> JobResult<String> {
    if let Some(rb_reg_id) = app.rollback_registry_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let rb_auth = resolve_registry_auth(db, Some(rb_reg_id), true).await?.ok_or_else(|| {
            JobError::NotFound { resource_type: "registry".to_owned(), id: rb_reg_id.to_owned() }
        })?;
        let rb_image = generate_image_tag_with_prefix(
            &job.app_name,
            &rb_auth.registry_url,
            rb_auth.image_prefix.as_deref(),
            &format!("v{version}"),
        );
        let (repo, tag) = split_image_repo_tag(&rb_image);
        server_ctx.docker().tag_image(deployed_image, repo, tag).await.map_err(JobError::Infra)?;
        append_log(
            &Some(job.log_path.clone()),
            &format!("Tagged rollback image {rb_image} for rollback registry"),
        )
        .await;
        push_image_on_server(server_ctx, &rb_image, Some(&rb_auth), &job.log_path, cancel).await?;
        return Ok(rb_image);
    }

    // For docker-source apps whose image tag may be mutable (e.g. `:latest`),
    // create an immutable local rollback tag pinned to the exact pulled image.
    if job.source_type == "docker" && !deployed_image.contains('@') {
        let repo = format!("{ROLLBACK_LOCAL_REPO_PREFIX}{}", job.app_name);
        let tag = format!("v{version}");
        let rb_image = format!("{repo}:{tag}");
        server_ctx
            .docker()
            .tag_image(deployed_image, &repo, Some(&tag))
            .await
            .map_err(JobError::Infra)?;
        return Ok(rb_image);
    }

    Ok(deployed_image.to_owned())
}

/// Enforce the `rollback_retention_count` platform setting for `application_id`:
/// delete the oldest rows beyond the last N and best-effort remove their local
/// Docker images if no other rollback row still references them.
#[instrument(skip(db, server_ctx), fields(application_id = %application_id))]
async fn prune_excess_rollbacks(
    db: &DatabaseConnection,
    application_id: &str,
    server_ctx: &ServerContext,
    log_path: &str,
) -> JobResult<usize> {
    let retention = match find_web_server_settings(db, "default").await {
        Ok(Some(settings)) => usize::try_from(settings.rollback_retention_count.max(1))
            .unwrap_or(DEFAULT_ROLLBACK_RETENTION_COUNT as usize),
        Ok(None) => DEFAULT_ROLLBACK_RETENTION_COUNT as usize,
        Err(e) => {
            warn!(error = %e, "failed to load rollback_retention_count, using default");
            DEFAULT_ROLLBACK_RETENTION_COUNT as usize
        }
    };

    let all =
        find_rollbacks_by_application(db, application_id).await.map_err(JobError::Database)?;
    if all.len() <= retention {
        return Ok(0);
    }

    let evicted = &all[retention..];
    let tx = db.begin().await.map_err(JobError::Database)?;
    for row in evicted {
        clear_deployment_rollback_ref(&tx, &row.rollback_id).await.map_err(JobError::Database)?;
        delete_rollback_in(&tx, &row.rollback_id).await.map_err(JobError::Database)?;
    }
    tx.commit().await.map_err(JobError::Database)?;

    let still_retained: HashSet<String> =
        find_all_rollback_images(db).await.map_err(JobError::Database)?.into_iter().collect();

    for row in evicted {
        if let Some(ref img) = row.image
            && !still_retained.contains(img)
        {
            match server_ctx.docker().remove_image(img).await {
                Ok(_) => debug!(image = %img, "removed evicted rollback image"),
                Err(e) => {
                    debug!(image = %img, error = %e, "could not remove evicted rollback image (may still be in use)");
                }
            }
        }
    }

    let pruned = evicted.len();
    append_log(
        &Some(log_path.to_owned()),
        &format!("Pruned {pruned} old rollback snapshot(s) (retention limit: {retention})"),
    )
    .await;
    info!(application_id = %application_id, pruned, retention, "pruned excess rollback snapshots");

    Ok(pruned)
}
