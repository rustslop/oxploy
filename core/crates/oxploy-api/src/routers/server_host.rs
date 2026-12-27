//! The host views of a server and its server-wide container actions
//! (SRV-025 to SRV-027).
//!
//! Start, stop, restart, pause or unpause every container of a server with
//! one request. An action that takes the containers out of service needs the
//! name of the server in the request, as the user typed it to confirm. The
//! process list of a server, and the journal of the units Oxploy allows
//! reading: the allow-list is fixed in `oxploy_infra::server::host`, and a
//! unit off it is a `422`.

use axum::Json;
use axum::extract::{Path, Query, State};
use oxploy_domain::RuntimeTarget;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::server::host::{self as views, LogUnit};
use oxploy_infra::server::{
    AllContainersAction, ContainerOutcome, ContainersError, HostError, ServerContext,
    is_local_server_id, log_unit, resolve_server_runtime_target,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::field_validation_error;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use oxploy_domain::groups::{Capability, CapabilityResource};

impl From<ContainersError> for ApiError {
    fn from(err: ContainersError) -> Self {
        match err {
            ContainersError::Refused(reason) => Self::Conflict(reason),
            ContainersError::Failed(reason) => Self::Upstream(reason),
            ContainersError::Infra(err) => Self::from(err),
        }
    }
}

impl From<HostError> for ApiError {
    fn from(err: HostError) -> Self {
        match err {
            HostError::Refused(reason) => Self::Conflict(reason),
            HostError::Failed(reason) => Self::Upstream(reason),
            HostError::Infra(err) => Self::from(err),
        }
    }
}

/// The server of a request and a context on it: the session of a remote
/// server, or the shell of the panel host for the local one (D-05).
///
/// A handler closes the context once it is done with it.
async fn context_of(state: &AppState, id: &str) -> Result<ServerContext, ApiError> {
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    state.resolve_server(Some(id)).await.map_err(Into::into)
}

/// Request body for a server-wide container action.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllContainersRequest {
    /// What to do with every container of the server.
    pub action: AllContainersAction,
    /// The name of the server as the list of servers shows it: what the user
    /// typed to confirm an action that takes the containers out of service.
    /// Left out for the others.
    #[serde(default)]
    pub confirm: Option<String>,
}

/// The answer of a server-wide container action.
#[derive(Debug, Serialize)]
pub struct AllContainersResponse {
    /// The action.
    pub action: AllContainersAction,
    /// How many containers Docker did it for.
    pub done: usize,
    /// How many containers it failed on; each says why.
    pub failed: usize,
    /// Every container it was applied to, with its state before and after.
    pub containers: Vec<ContainerOutcome>,
    /// How many containers on the node run a task of a Swarm service and
    /// were left alone; zero on a standalone server.
    pub swarm_tasks_left_alone: usize,
}

/// `POST /servers/{id}/containers/actions`: start, stop, restart, pause or
/// unpause every container of a server.
///
/// `stop_all`, `restart_all` and `pause_all` need `confirm` to be the name
/// of the server, or the answer is `422`. On a Swarm server a pause and an
/// unpause answer `422`, and the other actions leave the containers of the
/// Swarm services alone and say how many. Where every container it was
/// applied to failed, the answer is `502` naming them; where some did, the
/// answer lists each with its reason.
#[instrument(skip_all, fields(server = %id, action = body.action.as_str()))]
#[utoipa::path(
    post,
    path = "/servers/{id}/containers/actions",
    operation_id = "server_host_act_on_all_containers",
    tag = "server_host",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn act_on_all_containers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<AllContainersRequest>,
) -> Result<Json<AllContainersResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let action = body.action;
    let local = is_local_server_id(Some(id.as_str()));

    // The local host asks its database for nothing when the action takes
    // nothing out of service, so that it can be started again where the
    // database runs in a container a stop took down.
    let server = if action.destructive() || !local {
        Some(
            find_server_by_id(&state.db, &id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?,
        )
    } else {
        None
    };

    if action.destructive() {
        let name = server.as_ref().map_or("local", |server| server.name.trim());
        if body.confirm.as_deref().map(str::trim) != Some(name) {
            return Err(field_validation_error(
                "confirm",
                format!(
                    "must be the name of this server, {name}: {} takes every container on it out of service",
                    consequence(action)
                ),
            ));
        }
    }

    if matches!(action, AllContainersAction::PauseAll | AllContainersAction::UnpauseAll)
        && resolve_server_runtime_target(&state.db, Some(&id)).await? == RuntimeTarget::Swarm
    {
        return Err(field_validation_error(
            "runtime_target",
            format!(
                "{} every container is not supported on Docker Swarm: a Swarm service has no paused \
                 state; switch the target server to the standalone runtime to do it",
                if action == AllContainersAction::PauseAll { "pausing" } else { "unpausing" }
            ),
        ));
    }

    let ctx = state.resolve_server(Some(&id)).await?;
    let report = oxploy_infra::server::containers::act_on_all_containers(&ctx, action).await;
    ctx.close().await;
    let report = report?;

    let done = report.done().count();
    let failed = report.failed().count();
    if done == 0 && failed > 0 {
        let reasons = report
            .failed()
            .map(|outcome| {
                format!(
                    "{}: {}",
                    outcome.name,
                    outcome.error.as_deref().unwrap_or("Docker did not do it")
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        return Err(ApiError::Upstream(format!(
            "Docker did it for none of the {failed} containers: {reasons}"
        )));
    }
    tracing::info!(
        server = %id,
        action = action.as_str(),
        done,
        failed,
        "server-wide container action"
    );
    Ok(Json(AllContainersResponse {
        action,
        done,
        failed,
        containers: report.outcomes,
        swarm_tasks_left_alone: report.swarm_tasks_left_alone,
    }))
}

/// What a destructive action does to a server, for the message of a missing confirm.
fn consequence(action: AllContainersAction) -> &'static str {
    match action {
        AllContainersAction::StopAll => "stopping everything",
        AllContainersAction::RestartAll => "restarting everything",
        AllContainersAction::PauseAll => "pausing everything",
        _ => "the action",
    }
}

/// The most processes one request reads.
const MAX_PROCESSES: usize = 1000;

/// How many processes are read where none were asked for.
const DEFAULT_PROCESSES: usize = 200;

/// Query parameters of the process list.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ProcessesQuery {
    /// How many processes to read, the ones that used the most CPU first:
    /// 200 where left out, 1000 at most.
    pub limit: Option<usize>,
}

/// `GET /servers/{id}/processes`: the processes of a server, the ones that
/// used the most CPU in the second the list was read for first.
#[instrument(skip_all, fields(server = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/processes",
    operation_id = "server_host_processes",
    tag = "server_host",
    params(("id" = String, Path), ProcessesQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn processes(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ProcessesQuery>,
) -> Result<Json<views::ProcessList>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    auth.require_capability(CapabilityResource::Server, Capability::Processes)?;
    let limit = query.limit.unwrap_or(DEFAULT_PROCESSES).clamp(1, MAX_PROCESSES);

    let ctx = context_of(&state, &id).await?;
    let list = views::processes(&ctx, limit).await;
    ctx.close().await;
    Ok(Json(list?))
}

/// `GET /servers/{id}/logs/units`: the units whose journal Oxploy reads on a
/// server, each with what the server says of it.
#[instrument(skip_all, fields(server = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/logs/units",
    operation_id = "server_host_log_units",
    tag = "server_host",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn log_units(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<views::LogUnits>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    auth.require_capability(CapabilityResource::Server, Capability::Logs)?;
    let ctx = context_of(&state, &id).await?;
    let units = views::log_units(&ctx).await;
    ctx.close().await;
    Ok(Json(units?))
}

/// The most lines of a journal one request reads.
const MAX_LOG_LINES: usize = 1000;

/// How many lines are read where none were asked for.
const DEFAULT_LOG_LINES: usize = 200;

/// Query parameters of the journal of a unit.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct UnitLogsQuery {
    /// The unit, as `GET /servers/{id}/logs/units` names it: one of a fixed
    /// allow-list. Any other unit is a `422`.
    pub unit: String,
    /// How many lines to read, the last ones: 200 where left out, 1000 at most.
    pub lines: Option<usize>,
}

/// `GET /servers/{id}/logs`: the last lines of the journal of one unit of a
/// server, the oldest first.
///
/// Only the units of the allow-list can be read, the ones `GET
/// /servers/{id}/logs/units` names (`oxploy_infra::server::host::LOG_UNITS`).
/// A unit off it, or none given, is a `422` on `unit`; the name of a unit
/// from the request never reaches the server, only the one of the list.
#[instrument(skip_all, fields(server = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/logs",
    operation_id = "server_host_unit_logs",
    tag = "server_host",
    params(("id" = String, Path), UnitLogsQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unit_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<UnitLogsQuery>,
) -> Result<Json<views::UnitLogs>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    auth.require_capability(CapabilityResource::Server, Capability::Logs)?;
    let unit: &'static LogUnit = log_unit(&query.unit).ok_or_else(|| {
        field_validation_error(
            "unit",
            format!("must be one of the units whose journal can be read: {}", allowed_units()),
        )
    })?;
    let lines = query.lines.unwrap_or(DEFAULT_LOG_LINES).clamp(1, MAX_LOG_LINES);

    let ctx = context_of(&state, &id).await?;
    let logs = views::unit_logs(&ctx, unit, lines).await;
    ctx.close().await;
    Ok(Json(logs?))
}

/// The names of the units of the allow-list, a comma between each.
fn allowed_units() -> String {
    views::LOG_UNITS.iter().map(|unit| unit.name).collect::<Vec<_>>().join(", ")
}
