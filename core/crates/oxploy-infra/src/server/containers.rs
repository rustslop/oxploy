//! Server-wide container actions (SRV-025): start, stop, restart, pause or
//! unpause every container of a server, through its [`ServerContext`].
//!
//! The containers a Swarm service runs are left alone on a Swarm server:
//! Swarm replaces a task container it finds stopped, so stopping them would
//! not stop the services, only churn them. The report says how many were
//! left. A paused container is stopped only after it was let go, so that a
//! start brings it back running. The container Oxploy itself runs in is
//! never stopped, restarted or paused: nothing would be left to answer the
//! request, or to start it again.

use bollard::models::ContainerSummaryStateEnum as State;
use futures_util::{StreamExt, stream};
use oxploy_domain::RuntimeTarget;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::docker::client::DockerClient;
use crate::error::InfraError;
use crate::server::ServerContext;

/// The label Docker puts on every container that runs a task of a Swarm service.
const SWARM_SERVICE_LABEL: &str = "com.docker.swarm.service.id";

/// Seconds Docker waits for a container to end by itself before it kills it.
const STOP_TIMEOUT_SECONDS: i64 = 10;

/// How many containers Docker is asked about at once.
const CONCURRENCY: usize = 16;

/// What to do with every container of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllContainersAction {
    /// Start every container that is stopped.
    StartAll,
    /// Stop every container that runs.
    StopAll,
    /// Restart every container that runs.
    RestartAll,
    /// Freeze every container that runs.
    PauseAll,
    /// Let every paused container go on.
    UnpauseAll,
}

impl AllContainersAction {
    /// The action as the API writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StartAll => "start_all",
            Self::StopAll => "stop_all",
            Self::RestartAll => "restart_all",
            Self::PauseAll => "pause_all",
            Self::UnpauseAll => "unpause_all",
        }
    }

    /// Returns `true` for an action that takes running containers out of
    /// service: every site of the server is down, or bounced, by it.
    #[must_use]
    pub const fn destructive(self) -> bool {
        matches!(self, Self::StopAll | Self::RestartAll | Self::PauseAll)
    }

    /// Returns `true` where the action changes a container Docker reports in
    /// `state`: one the action has something to do for.
    fn applies_to(self, state: Option<State>) -> bool {
        matches!(
            (self, state),
            (Self::StartAll, Some(State::CREATED | State::EXITED | State::DEAD))
                | (Self::StopAll, Some(State::RUNNING | State::PAUSED | State::RESTARTING))
                | (Self::RestartAll | Self::PauseAll, Some(State::RUNNING))
                | (Self::UnpauseAll, Some(State::PAUSED))
        )
    }
}

/// One container the action was applied to, and what came of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerOutcome {
    /// The id of the container.
    pub id: String,
    /// Its first name without the slash, or its id where Docker gives none.
    pub name: String,
    /// Its state before the action, as Docker wrote it; empty where Docker gave none.
    pub before: String,
    /// Its state read again after the action; `None` where it is gone.
    pub after: Option<String>,
    /// Why Docker did not do it; `None` where it did.
    pub error: Option<String>,
}

/// What a server-wide action did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllContainersReport {
    /// The action.
    pub action: AllContainersAction,
    /// Every container it was applied to, with what came of it.
    pub outcomes: Vec<ContainerOutcome>,
    /// How many containers on the node run a task of a Swarm service and
    /// were left alone; zero on a standalone server.
    pub swarm_tasks_left_alone: usize,
}

impl AllContainersReport {
    /// The containers Docker did it for.
    pub fn done(&self) -> impl Iterator<Item = &ContainerOutcome> {
        self.outcomes.iter().filter(|outcome| outcome.error.is_none())
    }

    /// The containers it failed on.
    pub fn failed(&self) -> impl Iterator<Item = &ContainerOutcome> {
        self.outcomes.iter().filter(|outcome| outcome.error.is_some())
    }
}

/// Why a server-wide container action was not carried out, or could not be.
#[derive(Debug, thiserror::Error)]
#[allow(clippy::large_enum_variant)]
pub enum ContainersError {
    /// Nothing was done: the request cannot be carried out on this server,
    /// and the message says why.
    #[error("{0}")]
    Refused(String),
    /// Docker could not be asked, and the message says what it answered.
    #[error("{0}")]
    Failed(String),
    /// The server could not be reached.
    #[error(transparent)]
    Infra(#[from] InfraError),
}

/// The state of a container as Docker writes it.
fn state_name(state: Option<State>) -> Option<&'static str> {
    match state {
        None => None,
        Some(State::EMPTY) => Some(""),
        Some(State::CREATED) => Some("created"),
        Some(State::RUNNING) => Some("running"),
        Some(State::PAUSED) => Some("paused"),
        Some(State::RESTARTING) => Some("restarting"),
        Some(State::EXITED) => Some("exited"),
        Some(State::REMOVING) => Some("removing"),
        Some(State::DEAD) => Some("dead"),
    }
}

/// Whether `action` would stop the container Oxploy itself runs in, where
/// that is a container of this daemon.
///
/// Docker names a container after the first twelve characters of its id
/// unless a name is given, and makes that its hostname. So the hostname of
/// the panel is the beginning of the id of its container where the panel
/// runs in one, as it does under the compose file of Oxploy. A hostname
/// that is not twelve hexadecimal characters names no container.
fn own_container(
    containers: &[bollard::models::ContainerSummary],
    action: AllContainersAction,
) -> Option<String> {
    if !action.destructive() {
        return None;
    }
    let hostname = hostname()?;
    if hostname.len() != 12 || !hostname.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    containers
        .iter()
        .filter(|container| action.applies_to(container.state))
        .filter_map(|container| container.id.as_deref())
        .find(|id| id.starts_with(&hostname))
        .map(ToOwned::to_owned)
}

/// The hostname of the machine this process runs on, as the kernel has it.
fn hostname() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

/// Do `action` to one container.
async fn apply(
    docker: &DockerClient,
    id: &str,
    action: AllContainersAction,
    before: Option<State>,
) -> Result<(), InfraError> {
    match action {
        AllContainersAction::StartAll => docker.start_container_by_name(id).await,
        // A paused container cannot act on the signal that ends it: let it go first.
        AllContainersAction::StopAll => {
            if before == Some(State::PAUSED) {
                docker.unpause_container(id).await?;
            }
            docker.stop_container(id, Some(STOP_TIMEOUT_SECONDS)).await
        }
        AllContainersAction::RestartAll => {
            docker.restart_container(id, Some(STOP_TIMEOUT_SECONDS)).await
        }
        AllContainersAction::PauseAll => docker.pause_container(id).await,
        AllContainersAction::UnpauseAll => docker.unpause_container(id).await,
    }
}

/// Apply `action` to every container of the server of `ctx` the action has
/// something to do for, and read the state of each again afterwards.
///
/// A Swarm server answers an error for a pause or an unpause, as a Swarm
/// service has no paused state, and leaves the containers of its services
/// alone otherwise. The local host answers an error where the action would
/// stop the container Oxploy itself runs in.
#[instrument(skip_all, fields(action = action.as_str(), local = ctx.is_local()))]
pub async fn act_on_all_containers(
    ctx: &ServerContext,
    action: AllContainersAction,
) -> Result<AllContainersReport, ContainersError> {
    if matches!(action, AllContainersAction::PauseAll | AllContainersAction::UnpauseAll)
        && ctx.runtime_target() == RuntimeTarget::Swarm
    {
        return Err(ContainersError::Refused(format!(
            "{} is not supported on Docker Swarm: a Swarm service has no paused state",
            gerund(action)
        )));
    }

    let docker = ctx.docker();
    let containers = docker.list_containers().await?;
    if ctx.is_local()
        && let Some(own) = own_container(&containers, action)
    {
        return Err(ContainersError::Refused(format!(
            "Oxploy itself runs in container {own} on this daemon: {} would stop the panel with \
             every other container, and nothing would be left to answer or to start them again",
            gerund(action)
        )));
    }

    let mut swarm_tasks_left_alone = 0;
    let targets: Vec<(String, String, Option<State>)> = containers
        .iter()
        .filter(|container| {
            let is_task = container
                .labels
                .as_ref()
                .is_some_and(|labels| labels.contains_key(SWARM_SERVICE_LABEL));
            if is_task {
                swarm_tasks_left_alone += 1;
            }
            !is_task
        })
        .filter(|container| action.applies_to(container.state))
        .filter_map(|container| {
            let id = container.id.clone()?;
            let name = container
                .names
                .as_ref()
                .and_then(|names| names.first())
                .map_or_else(|| id.clone(), |name| name.trim_start_matches('/').to_owned());
            Some((id, name, container.state))
        })
        .collect();

    let outcomes: Vec<ContainerOutcome> = stream::iter(targets)
        .map(|(id, name, before)| async move {
            let error = apply(docker, &id, action, before).await.err().map(|e| e.to_string());
            ContainerOutcome {
                id,
                name,
                before: state_name(before).unwrap_or_default().to_owned(),
                after: None,
                error,
            }
        })
        .buffer_unordered(CONCURRENCY)
        .collect()
        .await;

    let after: std::collections::HashMap<String, String> = docker
        .list_containers()
        .await?
        .into_iter()
        .filter_map(|container| {
            let id = container.id?;
            let state = state_name(container.state)?.to_owned();
            Some((id, state))
        })
        .collect();

    Ok(AllContainersReport {
        action,
        outcomes: outcomes
            .into_iter()
            .map(|outcome| ContainerOutcome { after: after.get(&outcome.id).cloned(), ..outcome })
            .collect(),
        swarm_tasks_left_alone,
    })
}

/// The action as something being done, for a message: `stopping every container`.
fn gerund(action: AllContainersAction) -> &'static str {
    match action {
        AllContainersAction::StartAll => "starting every container",
        AllContainersAction::StopAll => "stopping every container",
        AllContainersAction::RestartAll => "restarting every container",
        AllContainersAction::PauseAll => "pausing every container",
        AllContainersAction::UnpauseAll => "letting every container go on",
    }
}
