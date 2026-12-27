//! The history of containers and the fleet (OBS-009, OBS-010; P12.S02).
//!
//! Every reading of a container the panel takes goes to one history on its
//! disk ([`oxploy_monitoring::history`]): what the agents push, and what the
//! sampler reads of the panel's own host. Two routes answer from it: the
//! containers a server keeps, and the readings of one of them.
//!
//! `GET /monitoring/fleet` is the fleet: the latest values of every server,
//! and totals over the servers that report. A remote server reports while
//! its agent pushes ([`oxploy_monitoring::agent`]); the panel's own host is
//! read when asked.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use bollard::query_parameters::ListContainersOptionsBuilder;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::server;
use oxploy_infra::db::services::core::{find_all_servers, find_server_by_id};
use oxploy_infra::server::is_local_server_id;
use oxploy_monitoring::agent::ServerReadings;
use oxploy_monitoring::history::{
    HistoryError, LOCAL_SERVER_ID, RETENTION_SECS, SeriesHistory, SeriesSummary,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use crate::tenancy;

/// The shortest time without a push after which the readings of a server
/// are not current, in seconds: three intervals of its agent at the default
/// of ten seconds.
const MIN_STALE_SECS: u64 = 30;

/// The query of `GET /servers/{id}/containers/{container}/metrics`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct HistoryQuery {
    /// The first reading answered, in milliseconds since the epoch.
    pub from: Option<i64>,
    /// The last reading answered, in milliseconds since the epoch.
    pub to: Option<i64>,
}

/// What `GET /servers/{id}/containers/metrics` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ContainerHistoryResponse {
    /// The server.
    pub server_id: String,
    /// How long a reading is answered, in seconds.
    pub retention_secs: i64,
    /// The containers read within that time, by name.
    pub containers: Vec<SeriesSummary>,
    /// Why there are none, where there are none.
    pub message: Option<String>,
}

/// What `GET /servers/{id}/containers/{container}/metrics` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ContainerHistoryOfResponse {
    /// The server.
    pub server_id: String,
    /// How long a reading is answered, in seconds.
    pub retention_secs: i64,
    /// The container and its readings, oldest first.
    pub history: SeriesHistory,
}

/// One server of the fleet.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct FleetServer {
    /// The server; `local` is the host the panel runs on.
    pub server_id: String,
    /// Its name.
    pub name: String,
    /// `agent`: a server its agent reads. `local`: the host of the panel.
    pub source: &'static str,
    /// Whether the values are current. They are `None` where it is not.
    pub reporting: bool,
    /// When the agent last pushed a batch the panel took, in seconds since
    /// the epoch.
    pub last_push_at: Option<i64>,
    /// The version the agent named in its last batch.
    pub agent_version: Option<String>,
    /// CPU in use, in percent of every core taken together.
    pub cpu_percent: Option<f64>,
    /// Memory in use.
    pub memory_used_bytes: Option<u64>,
    /// Memory the server has.
    pub memory_total_bytes: Option<u64>,
    /// Memory in use, in percent of what the server has.
    pub memory_percent: Option<f64>,
    /// Space in use on the filesystem holding `/`.
    pub disk_used_bytes: Option<u64>,
    /// The space it has.
    pub disk_total_bytes: Option<u64>,
    /// Space in use, in percent of what it has.
    pub disk_percent: Option<f64>,
    /// Load average over one minute.
    pub load_1: Option<f64>,
    /// How many containers were running at the last reading.
    pub containers: Option<usize>,
    /// Why the server does not report, where it does not.
    pub message: Option<String>,
}

/// The fleet taken together, over the servers that report.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct FleetTotals {
    /// Every server of the fleet, the local one included.
    pub servers: usize,
    /// Those with current values.
    pub servers_reporting: usize,
    /// CPU in use, in percent of every core taken together, averaged over
    /// the servers that report.
    pub cpu_avg_percent: f64,
    /// Memory in use.
    pub memory_used_bytes: u64,
    /// Memory the servers have.
    pub memory_total_bytes: u64,
    /// Memory in use, in percent of what they have.
    pub memory_percent: f64,
    /// Space in use.
    pub disk_used_bytes: u64,
    /// The space the servers have.
    pub disk_total_bytes: u64,
    /// Space in use, in percent of what they have.
    pub disk_percent: f64,
    /// Containers running on the servers that report.
    pub containers: usize,
}

/// What `GET /monitoring/fleet` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct FleetResponse {
    /// Every server, the local one first and the rest by name.
    pub servers: Vec<FleetServer>,
    /// Taken together, over the servers that report.
    pub totals: FleetTotals,
}

/// The server a history route names: the local host, or one that exists.
/// Nothing is answered for a server that is neither.
async fn history_server<'a>(state: &AppState, id: &'a str) -> Result<&'a str, ApiError> {
    if is_local_server_id(Some(id)) {
        return Ok(LOCAL_SERVER_ID);
    }
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    Ok(id)
}

/// Why the history could not be read.
fn unreadable(error: HistoryError) -> ApiError {
    ApiError::Internal(format!("the history of the containers could not be read: {error}"))
}

/// Why a server keeps no container, where it keeps none.
fn no_history_message(server_id: &str) -> String {
    if server_id == LOCAL_SERVER_ID {
        "the panel reads the containers of its own host every five minutes; none was read \
         yet"
        .to_owned()
    } else {
        format!(
            "no agent pushed a reading of a container of this server: install one with POST \
             /servers/{server_id}/agent/install"
        )
    }
}

/// `GET /servers/{id}/containers/metrics`: the containers of the server
/// the panel keeps readings of, with how many each holds.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/containers/metrics",
    operation_id = "metrics_container_histories",
    tag = "metrics",
    params(("id" = String, Path)),
    responses((status = OK, body = ContainerHistoryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn container_histories(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ContainerHistoryResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let server_id = history_server(&state, &id).await?;
    let containers = state.container_history.series(server_id).map_err(unreadable)?;
    let message = containers.is_empty().then(|| no_history_message(server_id));
    Ok(Json(ContainerHistoryResponse {
        server_id: server_id.to_owned(),
        retention_secs: RETENTION_SECS,
        containers,
        message,
    }))
}

/// `GET /servers/{id}/containers/{container}/metrics`: the readings of one
/// container of the server, by its short id or by its name, oldest first.
/// `from` and `to` bound them in milliseconds since the epoch.
#[instrument(skip_all, fields(server_id = %id, container = %container))]
#[utoipa::path(
    get,
    path = "/servers/{id}/containers/{container}/metrics",
    operation_id = "metrics_container_history",
    tag = "metrics",
    params(("id" = String, Path), ("container" = String, Path), HistoryQuery),
    responses((status = OK, body = ContainerHistoryOfResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn container_history(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, container)): Path<(String, String)>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<ContainerHistoryOfResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let server_id = history_server(&state, &id).await?;
    let history = state
        .container_history
        .read(server_id, &container, query.from, query.to)
        .map_err(unreadable)?
        .ok_or_else(|| {
            ApiError::NotFound(format!("server {server_id} keeps no container {container}"))
        })?;
    Ok(Json(ContainerHistoryOfResponse {
        server_id: server_id.to_owned(),
        retention_secs: RETENTION_SECS,
        history,
    }))
}

/// `GET /monitoring/fleet`: the latest values of every server, and the
/// totals of the servers that report.
///
/// A remote server reports while its agent pushed within three of its
/// intervals, and never less than [`MIN_STALE_SECS`]. The local host is read
/// now: its containers from its daemon, the rest as `GET /monitoring/host`
/// reads it.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/monitoring/fleet",
    operation_id = "metrics_fleet",
    tag = "metrics",
    responses((status = OK, body = FleetResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn fleet(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<FleetResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let now = chrono::Utc::now().timestamp_millis();
    let mut servers: Vec<FleetServer> = find_all_servers(&state.db)
        .await?
        .iter()
        .filter(|server| !is_local_server_id(Some(&server.server_id)))
        .filter(|server| {
            tenancy::sees_org(&auth, Some(&server.organization_id))
                && auth.can_access_server(&server.server_id)
        })
        .map(|server| agent_server(server, state.agent_metrics.server(&server.server_id), now))
        .collect();
    servers.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.server_id.cmp(&b.server_id)));
    if tenancy::is_operator(&auth, &state.db).await? {
        servers.insert(0, local_server(&state).await);
    }
    let totals = totals_of(&servers);
    Ok(Json(FleetResponse { servers, totals }))
}

/// The row of a remote server: what its agent last pushed, where that is
/// current, and otherwise why it is not.
fn agent_server(server: &server::Model, kept: Option<ServerReadings>, now: i64) -> FleetServer {
    let interval = u64::try_from(server.agent_interval_secs).unwrap_or(0);
    let stale_after_ms =
        i64::try_from((interval * 3).max(MIN_STALE_SECS) * 1000).unwrap_or(i64::MAX);
    let current =
        kept.as_ref().filter(|kept| now.saturating_sub(kept.last_push_at) <= stale_after_ms);
    let host = current.and_then(ServerReadings::latest_host);
    let mut row = FleetServer {
        server_id: server.server_id.clone(),
        name: server.name.clone(),
        source: "agent",
        reporting: current.is_some(),
        last_push_at: server.agent_last_push_at,
        agent_version: server.agent_version.clone(),
        cpu_percent: host.and_then(|host| finite(host.cpu_percent)),
        memory_used_bytes: host.map(|host| host.memory_used_bytes),
        memory_total_bytes: host.map(|host| host.memory_total_bytes),
        memory_percent: host
            .and_then(|host| percent(host.memory_used_bytes, host.memory_total_bytes)),
        disk_used_bytes: host.map(|host| host.disk_used_bytes),
        disk_total_bytes: host.map(|host| host.disk_total_bytes),
        disk_percent: host.and_then(|host| percent(host.disk_used_bytes, host.disk_total_bytes)),
        load_1: host.and_then(|host| finite(host.load_1)),
        containers: current.map(|current| current.containers.len()),
        message: None,
    };
    if !row.reporting {
        row.message = Some(if kept.is_none() {
            format!(
                "no metrics agent pushed for this server since the panel started: install one \
                 with POST /servers/{}/agent/install",
                server.server_id
            )
        } else {
            "the agent of this server has not pushed for a while: it is off, cannot reach the \
             panel, or pushes with a token that was revoked"
                .to_owned()
        });
    }
    row
}

/// The row of the host the panel runs on, read now.
async fn local_server(state: &AppState) -> FleetServer {
    let mut row = FleetServer {
        server_id: LOCAL_SERVER_ID.to_owned(),
        name: "Local".to_owned(),
        source: "local",
        reporting: false,
        last_push_at: None,
        agent_version: None,
        cpu_percent: None,
        memory_used_bytes: None,
        memory_total_bytes: None,
        memory_percent: None,
        disk_used_bytes: None,
        disk_total_bytes: None,
        disk_percent: None,
        load_1: None,
        containers: None,
        message: None,
    };
    let ctx = match state.resolve_server(Some(LOCAL_SERVER_ID)).await {
        Ok(ctx) => ctx,
        Err(e) => {
            row.message = Some(format!("the Docker daemon of this host could not be reached: {e}"));
            return row;
        }
    };
    let running = running_containers(&ctx).await;
    ctx.close().await;
    match running {
        Ok(running) => row.containers = Some(running),
        Err(e) => {
            row.message = Some(format!("the containers of this host could not be listed: {e}"));
            return row;
        }
    }
    let host = match oxploy_monitoring::metrics::collect_host().await {
        Ok(host) => host,
        Err(e) => {
            row.message = Some(format!("this host could not be read: {e}"));
            return row;
        }
    };
    row.cpu_percent = finite(host.cpu_percent);
    row.memory_used_bytes = Some(host.memory_used_bytes);
    row.memory_total_bytes = Some(host.memory_total_bytes);
    row.memory_percent = percent(host.memory_used_bytes, host.memory_total_bytes);
    row.disk_used_bytes = Some(host.disk_used_bytes);
    row.disk_total_bytes = Some(host.disk_total_bytes);
    row.disk_percent = percent(host.disk_used_bytes, host.disk_total_bytes);
    row.reporting = true;
    row
}

/// How many containers run on the daemon of `ctx`, as an agent counts them.
async fn running_containers(ctx: &oxploy_infra::server::ServerContext) -> Result<usize, String> {
    let mut filters = HashMap::new();
    filters.insert("status".to_owned(), vec!["running".to_owned()]);
    let options = ListContainersOptionsBuilder::default().filters(&filters).build();
    ctx.docker()
        .bollard()
        .list_containers(Some(options))
        .await
        .map(|containers| containers.len())
        .map_err(|e| e.to_string())
}

/// The fleet of `servers` taken together, over those that report.
fn totals_of(servers: &[FleetServer]) -> FleetTotals {
    let reporting: Vec<&FleetServer> = servers.iter().filter(|server| server.reporting).collect();
    let sum = |value: fn(&FleetServer) -> Option<u64>| {
        reporting.iter().filter_map(|server| value(server)).fold(0u64, u64::saturating_add)
    };
    let cpu: Vec<f64> = reporting
        .iter()
        .filter_map(|server| server.cpu_percent)
        .filter(|cpu| cpu.is_finite())
        .collect();
    let memory_used_bytes = sum(|server| server.memory_used_bytes);
    let memory_total_bytes = sum(|server| server.memory_total_bytes);
    let disk_used_bytes = sum(|server| server.disk_used_bytes);
    let disk_total_bytes = sum(|server| server.disk_total_bytes);
    FleetTotals {
        servers: servers.len(),
        servers_reporting: reporting.len(),
        cpu_avg_percent: cpu.iter().sum::<f64>() / f64::from(mean_count(cpu.len())),
        memory_used_bytes,
        memory_total_bytes,
        memory_percent: percent(memory_used_bytes, memory_total_bytes).unwrap_or_default(),
        disk_used_bytes,
        disk_total_bytes,
        disk_percent: percent(disk_used_bytes, disk_total_bytes).unwrap_or_default(),
        containers: reporting
            .iter()
            .filter_map(|server| server.containers)
            .fold(0usize, usize::saturating_add),
    }
}

/// `used` of `total`, in percent to two decimals; `None` where there is no
/// total. The division is one of whole numbers, so that no byte count is
/// rounded on its way to a float.
fn percent(used: u64, total: u64) -> Option<f64> {
    (total > 0).then(|| {
        let hundredths = u128::from(used) * 10_000 / u128::from(total);
        f64::from(u32::try_from(hundredths).unwrap_or(u32::MAX)) / 100.0
    })
}

/// By how many values a mean is divided: never fewer than one.
fn mean_count(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX).max(1)
}

/// A value JSON can carry: a reading that is not a number is `None`.
fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}
