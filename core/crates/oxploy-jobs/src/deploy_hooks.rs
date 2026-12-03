use std::collections::HashMap;
use std::fmt::Display;
use std::future::Future;
use std::time::Duration;

use bollard::models::TaskState;
use oxploy_domain::deploy_hooks::{
    DeployHook, HookContainer, HookTargetError, select_hook_container,
};
use oxploy_domain::types::RuntimeTarget;
use oxploy_infra::docker::{DockerClient, ExecChunk, swarm_service_name};
use oxploy_infra::error::InfraError;
use tracing::instrument;

use crate::cancel::CancelScope;
use crate::deploy::{append_log, task_belongs_to_deployment};
use crate::{JobError, JobResult};

const HOOK_TIMEOUT: Duration = Duration::from_secs(3600);

const MAX_PENDING_LINE_BYTES: usize = 16 * 1024;

const APP_NAME_LABEL: &str = "com.oxploy.app-name";
const DEPLOYMENT_ID_LABEL: &str = "com.oxploy.deployment-id";

struct HookTargets {
    reachable: Vec<HookContainer>,
    elsewhere: usize,
}

pub async fn run_pre_deploy_hook(
    docker: &DockerClient,
    runtime: RuntimeTarget,
    app_name: &str,
    deployment_id: &str,
    hook: &DeployHook,
    log_path: &Option<String>,
    cancel: &CancelScope,
) -> JobResult<()> {
    let run = run_hook(docker, runtime, app_name, deployment_id, hook, log_path);
    bounded(cancel.until_stopped(run), hook).await
}

pub async fn run_post_deploy_hook(
    docker: &DockerClient,
    runtime: RuntimeTarget,
    app_name: &str,
    deployment_id: &str,
    hook: &DeployHook,
    log_path: &Option<String>,
) -> JobResult<()> {
    let run = run_hook(docker, runtime, app_name, deployment_id, hook, log_path);
    bounded(run, hook).await
}

async fn bounded<T>(run: impl Future<Output = JobResult<T>>, hook: &DeployHook) -> JobResult<T> {
    tokio::time::timeout(HOOK_TIMEOUT, run).await.unwrap_or_else(|_| {
        Err(failed(
            hook.kind.title(),
            format!(
                "failed: it did not finish within {} seconds and may still be running in its \
                 container",
                HOOK_TIMEOUT.as_secs()
            ),
        ))
    })
}

#[instrument(
    skip_all,
    fields(hook = hook.kind.title(), app_name = %app_name, deployment_id = %deployment_id)
)]
async fn run_hook(
    docker: &DockerClient,
    runtime: RuntimeTarget,
    app_name: &str,
    deployment_id: &str,
    hook: &DeployHook,
    log_path: &Option<String>,
) -> JobResult<()> {
    let title = hook.kind.title();
    let targets =
        hook_targets(docker, runtime, app_name, deployment_id, hook.kind.runs_in_old_container())
            .await
            .map_err(|e| {
                failed(
                    title,
                    format!(
                        "did not run: the containers of this application could not be listed: {e}"
                    ),
                )
            })?;
    let container = match select_hook_container(&targets.reachable, hook.container.as_deref()) {
        Ok(container) => container,
        Err(HookTargetError::NoneRunning) if targets.elsewhere == 0 => {
            append_log(
                log_path,
                &format!("{title} command: skipped, no container of this application is running"),
            )
            .await;
            return Ok(());
        }
        Err(HookTargetError::NoneRunning) => {
            return Err(failed(
                title,
                format!(
                    "did not run: {} container(s) of this application run on another Swarm node, \
                     where this server cannot run a command in them",
                    targets.elsewhere
                ),
            ));
        }
        Err(e) => return Err(failed(title, format!("did not run: {e}"))),
    };
    append_log(log_path, &format!("{title} command: running in container {}", container.name))
        .await;
    let exit_code = exec_hook(docker, container, hook.command.as_str(), title, log_path).await?;
    if exit_code != 0 {
        return Err(failed(
            title,
            format!("failed: it ended with exit code {exit_code} in container {}", container.name),
        ));
    }
    append_log(log_path, &format!("{title} command: finished (exit code 0)")).await;
    Ok(())
}

fn failed(title: &str, what: impl Display) -> JobError {
    JobError::DeployFailed(format!("{title} command {what}"))
}

async fn hook_targets(
    docker: &DockerClient,
    runtime: RuntimeTarget,
    app_name: &str,
    deployment_id: &str,
    old: bool,
) -> Result<HookTargets, InfraError> {
    let (mut reachable, elsewhere) = match runtime {
        RuntimeTarget::Swarm => {
            swarm_targets(docker, &swarm_service_name(app_name), deployment_id, old).await?
        }
        RuntimeTarget::Standalone => {
            (standalone_targets(docker, app_name, deployment_id, old).await?, 0)
        }
    };
    reachable.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(HookTargets { reachable, elsewhere })
}

async fn swarm_targets(
    docker: &DockerClient,
    service_name: &str,
    deployment_id: &str,
    old: bool,
) -> Result<(Vec<HookContainer>, usize), InfraError> {
    let mut filter = HashMap::new();
    filter.insert("service".to_owned(), vec![service_name.to_owned()]);
    let tasks = docker.list_tasks(Some(filter)).await?;
    let mut reachable = Vec::new();
    let mut elsewhere = 0;
    for task in &tasks {
        let status = task.status.as_ref();
        let Some(container_id) = status
            .and_then(|status| status.container_status.as_ref())
            .and_then(|container| container.container_id.as_deref())
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if status.and_then(|status| status.state) != Some(TaskState::RUNNING) {
            continue;
        }
        if task_belongs_to_deployment(task, deployment_id) == old {
            continue;
        }
        match docker.inspect_container(container_id).await {
            Ok(inspect) => reachable.push(HookContainer {
                id: container_id.to_owned(),
                name: container_name(inspect.name.as_deref(), container_id),
            }),
            Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
                status_code: 404,
                ..
            })) => elsewhere += 1,
            Err(e) => return Err(e),
        }
    }
    Ok((reachable, elsewhere))
}

async fn standalone_targets(
    docker: &DockerClient,
    app_name: &str,
    deployment_id: &str,
    old: bool,
) -> Result<Vec<HookContainer>, InfraError> {
    let containers = docker.list_running_containers_by_label(APP_NAME_LABEL, app_name).await?;
    Ok(containers
        .into_iter()
        .filter_map(|container| {
            let id = container.id?;
            let of_this_deploy = container
                .labels
                .as_ref()
                .and_then(|labels| labels.get(DEPLOYMENT_ID_LABEL))
                .is_some_and(|value| value == deployment_id);
            let name = container_name(
                container.names.as_ref().and_then(|names| names.first()).map(String::as_str),
                &id,
            );
            (of_this_deploy != old).then_some(HookContainer { id, name })
        })
        .collect())
}

fn container_name(name: Option<&str>, id: &str) -> String {
    match name.unwrap_or_default().trim_start_matches('/') {
        "" => id.to_owned(),
        name => name.to_owned(),
    }
}

async fn exec_hook(
    docker: &DockerClient,
    container: &HookContainer,
    command: &str,
    title: &str,
    log_path: &Option<String>,
) -> JobResult<i64> {
    let mut exec = docker
        .start_exec_output(&container.id, &["sh", "-c", command], &[])
        .await
        .map_err(|e| {
            failed(
                title,
                format!("did not run: it could not start in container {}: {e}", container.name),
            )
        })?;
    let mut pending: Vec<u8> = Vec::new();
    loop {
        match exec.next_chunk().await {
            Ok(Some(ExecChunk::Stdout(bytes))) => pending.extend_from_slice(&bytes),
            Ok(Some(ExecChunk::Stderr(text))) => pending.extend_from_slice(text.as_bytes()),
            Ok(None) => break,
            Err(e) => {
                write_output(&pending, log_path).await;
                return Err(failed(
                    title,
                    format!(
                        "failed: its output from container {} was cut off: {e}",
                        container.name
                    ),
                ));
            }
        }
        write_complete_lines(&mut pending, log_path).await;
    }
    write_output(&pending, log_path).await;
    exec.finish().await.map_err(|e| {
        failed(
            title,
            format!("failed: how it ended in container {} is not known: {e}", container.name),
        )
    })
}

async fn write_complete_lines(pending: &mut Vec<u8>, log_path: &Option<String>) {
    let Some(newline) = pending.iter().rposition(|&byte| byte == b'\n') else {
        if pending.len() < MAX_PENDING_LINE_BYTES {
            return;
        }
        let whole = std::mem::take(pending);
        write_output(&whole, log_path).await;
        return;
    };
    let complete = pending.drain(..=newline).collect::<Vec<u8>>();
    write_output(&complete, log_path).await;
}

async fn write_output(bytes: &[u8], log_path: &Option<String>) {
    if bytes.is_empty() {
        return;
    }
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    if !text.is_empty() {
        append_log(log_path, text).await;
    }
}
