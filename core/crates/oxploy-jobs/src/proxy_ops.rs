//! Operations on the proxy container of a server: the version it runs
//! (PRX-011), the routers and services Traefik holds (PRX-012) and a
//! controlled upgrade of its image (PRX-011).
//!
//! Everything here reaches the server through its `ServerContext` (D-05), so
//! the local host and a remote server take the same path. The Traefik API is
//! asked inside the container, on its own loopback, where it listens with
//! `api.insecure` whatever ports the daemon publishes for the container.

use std::time::Duration;

use bollard::models::ContainerInspectResponse;
use bollard::query_parameters::RenameContainerOptions;
use oxploy_infra::db::entities::enums::JobKind;
use oxploy_infra::docker::recreate::{
    SwapOutcome, SwapTiming, is_running, recreate_body, status_of, swap_container,
};
use oxploy_infra::error::InfraError;
use oxploy_infra::server::ServerContext;
use oxploy_traefik::TRAEFIK_CONTAINER_NAME;
use oxploy_traefik::version::{
    ProxyVersion, VersionStatus, image_version, is_official_image, split_image,
    version_from_cli_output,
};
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};
use utoipa::ToSchema;

use crate::queue::{Actor, NewJob, QueueError};
use crate::{JobError, JobResult};

/// The port the Traefik API listens on inside the proxy container.
pub const TRAEFIK_API_PORT: u16 = 8080;

/// The file, under the data dir of the server, that records the image an
/// upgrade installed. The proxy container is created from it from then on
/// (`oxploy_traefik::version::proxy_image`).
pub const IMAGE_FILE: &str = "traefik/image.env";

/// How long a new proxy container has to keep running before it counts as up.
const UPGRADE_SETTLE: Duration = Duration::from_secs(10);

/// How long a new proxy container gets to be up.
const UPGRADE_DEADLINE: Duration = Duration::from_secs(60);

/// The proxy container as the daemon sees it.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProxyContainerState {
    /// Its name.
    pub name: String,
    /// `running`, `restarting`, `exited` and so on.
    pub state: String,
    /// When its main process last started.
    pub started_at: Option<String>,
    /// How many times the daemon restarted it since it was created.
    pub restart_count: i64,
}

/// What version the proxy runs, against the recommended one.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProxyVersionReport {
    /// The container, when there is one.
    pub container: Option<ProxyContainerState>,
    /// The image reference the container was created from.
    pub image: Option<String>,
    /// The version Traefik reports, else the one its tag names.
    pub current_version: Option<ProxyVersion>,
    /// The version to upgrade to, when one is known.
    pub recommended_version: Option<ProxyVersion>,
    /// Where the running version stands against the recommended one.
    pub version_status: VersionStatus,
    /// Why something could not be read.
    pub error: Option<String>,
}

/// One HTTP router of the Traefik API.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TraefikRouter {
    /// Its name in the dynamic configuration.
    pub name: String,
    /// The rule a request has to match.
    pub rule: String,
    /// The entrypoints it listens on.
    pub entry_points: Vec<String>,
    /// The service it sends requests to.
    pub service: Option<String>,
    /// The middlewares it goes through.
    pub middlewares: Vec<String>,
    /// The provider that defined it.
    pub provider: Option<String>,
    /// `enabled` or `disabled`, with the reason appended when it is disabled.
    pub status: String,
    /// The ACME resolver the router asks a certificate from, when it names
    /// one.
    pub cert_resolver: Option<String>,
}

/// One HTTP service of the Traefik API.
#[derive(Debug, Serialize, ToSchema)]
pub struct TraefikService {
    /// Its name in the dynamic configuration.
    pub name: String,
    /// `loadbalancer`, `weighted`, `failover` or `mirroring`.
    pub kind: Option<String>,
    /// `enabled` or `disabled`.
    pub status: String,
    /// The routers that send requests to it.
    pub used_by: Vec<String>,
    /// How many servers it balances over.
    pub servers: usize,
}

/// The routers and services the proxy holds, read from the Traefik API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ProxyOverview {
    /// The proxy container.
    pub container: ProxyContainerState,
    /// The image reference the container was created from.
    pub image: Option<String>,
    /// The version Traefik reports.
    pub version: Option<ProxyVersion>,
    /// What `/api/overview` reports: the number of routers, services and
    /// middlewares of every protocol.
    #[schema(value_type = Object)]
    pub summary: serde_json::Value,
    /// Every HTTP router.
    pub routers: Vec<TraefikRouter>,
    /// Every HTTP service.
    pub services: Vec<TraefikService>,
}

fn state_of(inspect: &ContainerInspectResponse) -> ProxyContainerState {
    ProxyContainerState {
        name: inspect.name.as_deref().unwrap_or_default().trim_start_matches('/').to_owned(),
        state: status_of(inspect),
        // The daemon reports the zero time for a container that never ran.
        started_at: inspect
            .state
            .as_ref()
            .and_then(|state| state.started_at.clone())
            .filter(|started| !started.starts_with("0001-01-01")),
        restart_count: inspect.restart_count.unwrap_or(0),
    }
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_owned()
}

/// Ask the Traefik API inside the proxy container for `path`.
async fn traefik_api(
    ctx: &ServerContext,
    container: &str,
    path: &str,
) -> Result<serde_json::Value, String> {
    traefik_api_at(ctx, container, TRAEFIK_API_PORT, path).await
}

/// Ask the Traefik API of `container` for `path`, on `port` of the
/// container's own loopback. The container is any Traefik the server runs,
/// the one Oxploy made or one that was already there (PRX-021).
///
/// # Errors
///
/// When the container cannot be reached or its API does not answer.
pub async fn traefik_api_at(
    ctx: &ServerContext,
    container: &str,
    port: u16,
    path: &str,
) -> Result<serde_json::Value, String> {
    let url = format!("http://127.0.0.1:{port}{path}");
    let out = ctx
        .docker()
        .exec_output(container, &["wget", "-qO-", "-T", "5", &url], &[])
        .await
        .map_err(|e| format!("the Traefik API could not be asked inside {container}: {e}"))?;
    if out.exit_code != 0 {
        return Err(format!(
            "the Traefik API did not answer {path} inside {container}: {}",
            first_line(&out.stderr)
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| {
        format!("the Traefik API answered {path} with something that is not JSON: {e}")
    })
}

/// The version Traefik reports for itself, when its container runs.
async fn reported_version(ctx: &ServerContext, container: &str) -> Option<ProxyVersion> {
    let out = ctx.docker().exec_output(container, &["traefik", "version"], &[]).await.ok()?;
    if out.exit_code == 0 {
        version_from_cli_output(&String::from_utf8_lossy(&out.stdout))
    } else {
        None
    }
}

/// What version the proxy of the server runs, against `recommended`.
///
/// Nothing here fails: what could not be read is `None`, and `error` says
/// why.
#[instrument(skip_all, fields(container = TRAEFIK_CONTAINER_NAME))]
pub async fn version_report(
    ctx: &ServerContext,
    recommended: Option<ProxyVersion>,
) -> ProxyVersionReport {
    let mut report = ProxyVersionReport {
        container: None,
        image: None,
        current_version: None,
        recommended_version: recommended,
        version_status: VersionStatus::NotFound,
        error: None,
    };
    let inspect = match ctx.docker().inspect_container(TRAEFIK_CONTAINER_NAME).await {
        Ok(inspect) => inspect,
        Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })) => {
            return report;
        }
        Err(e) => {
            report.error = Some(format!("the proxy container could not be read: {e}"));
            return report;
        }
    };
    let image = inspect.config.as_ref().and_then(|config| config.image.clone());
    report.current_version = match &image {
        Some(image) => {
            reported_version(ctx, TRAEFIK_CONTAINER_NAME).await.or_else(|| image_version(image))
        }
        None => None,
    };
    report.version_status = VersionStatus::classify(
        report.current_version,
        recommended,
        image.as_deref().is_none_or(is_official_image),
    );
    report.container = Some(state_of(&inspect));
    report.image = image;
    report
}

fn strings(value: Option<&serde_json::Value>) -> Vec<String> {
    value.and_then(serde_json::Value::as_array).map_or_else(Vec::new, |items| {
        items
            .iter()
            .map(|item| {
                item.as_str().map_or_else(
                    || item["name"].as_str().unwrap_or_default().to_owned(),
                    str::to_owned,
                )
            })
            .filter(|text| !text.is_empty())
            .collect()
    })
}

/// `enabled` or `disabled`. Traefik v3 says it in `status`; v2 said it with
/// `enabled`.
fn api_status(value: &serde_json::Value) -> String {
    value["status"]
        .as_str()
        .or_else(|| value["enabled"].as_bool().map(|on| if on { "enabled" } else { "disabled" }))
        .unwrap_or("unknown")
        .to_owned()
}

fn router_of(value: &serde_json::Value) -> TraefikRouter {
    let status = api_status(value);
    let reason = (status == "disabled")
        .then(|| {
            value["error"]
                .as_array()
                .and_then(|errors| errors.first())
                .and_then(serde_json::Value::as_str)
        })
        .flatten();
    TraefikRouter {
        name: value["name"].as_str().unwrap_or_default().to_owned(),
        rule: value["rule"].as_str().unwrap_or_default().to_owned(),
        entry_points: strings(value.get("entryPoints")),
        service: value["service"].as_str().map(str::to_owned),
        middlewares: strings(value.get("middlewares")),
        provider: value["using"]
            .as_array()
            .and_then(|using| using.first())
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        status: reason.map_or_else(|| status.clone(), |reason| format!("{status}: {reason}")),
        cert_resolver: value["tls"]["certResolver"].as_str().map(str::to_owned),
    }
}

fn service_of(value: &serde_json::Value) -> TraefikService {
    TraefikService {
        name: value["name"].as_str().unwrap_or_default().to_owned(),
        kind: value["type"].as_str().map(str::to_owned),
        status: api_status(value),
        used_by: strings(value.get("usedBy")),
        servers: value["loadBalancer"]["servers"].as_array().map_or(0, |servers| servers.len()),
    }
}

/// The routers and services the proxy holds, from its API.
///
/// # Errors
///
/// When the container is not running, or when its API does not answer.
#[instrument(skip_all, fields(container = TRAEFIK_CONTAINER_NAME))]
pub async fn overview(ctx: &ServerContext) -> Result<ProxyOverview, String> {
    let inspect = ctx
        .docker()
        .inspect_container(TRAEFIK_CONTAINER_NAME)
        .await
        .map_err(|e| format!("the proxy container could not be read: {e}"))?;
    if !is_running(&inspect) {
        return Err(format!("the proxy container is {}", status_of(&inspect)));
    }
    Ok(ProxyOverview {
        container: state_of(&inspect),
        image: inspect.config.and_then(|config| config.image),
        version: reported_version(ctx, TRAEFIK_CONTAINER_NAME).await,
        summary: traefik_api(ctx, TRAEFIK_CONTAINER_NAME, "/api/overview").await?,
        routers: traefik_api(ctx, TRAEFIK_CONTAINER_NAME, "/api/http/routers")
            .await?
            .as_array()
            .map_or_else(Vec::new, |routers| routers.iter().map(router_of).collect()),
        services: traefik_api(ctx, TRAEFIK_CONTAINER_NAME, "/api/http/services")
            .await?
            .as_array()
            .map_or_else(Vec::new, |services| services.iter().map(service_of).collect()),
    })
}

/// The HTTP routers a Traefik on the server holds, from its API (PRX-021).
///
/// `container` is the Traefik container to ask and `port` the port of its API
/// on the container's own loopback. A router that is disabled is returned
/// like the others, with its status.
///
/// # Errors
///
/// When the container cannot be reached or its API does not answer.
#[instrument(skip_all, fields(container, port))]
pub async fn discover_routers(
    ctx: &ServerContext,
    container: &str,
    port: u16,
) -> Result<Vec<TraefikRouter>, String> {
    let routers = traefik_api_at(ctx, container, port, "/api/http/routers").await?;
    Ok(routers.as_array().map_or_else(Vec::new, |routers| routers.iter().map(router_of).collect()))
}

/// The name the swap keeps the previous proxy container under, after the job
/// that swaps it.
#[must_use]
pub fn spare_name(name: &str, job_id: &str) -> String {
    format!("{name}-previous-{job_id}")
}

/// Job payload for a controlled upgrade of the proxy image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyUpgradeJob {
    /// The server whose proxy is upgraded; `None` for the local host.
    pub server_id: Option<String>,
    /// The Traefik version the proxy is upgraded to. The image is the one the
    /// proxy runs, with this version as its tag.
    pub version: ProxyVersion,
    /// The data directory of that server, where [`IMAGE_FILE`] records the image afterwards.
    pub data_dir: String,
}

/// What an upgrade did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyUpgradeResult {
    /// The image the proxy ran before.
    pub previous_image: String,
    /// The image it runs now.
    pub image: String,
    /// The version it ran before.
    pub previous_version: Option<ProxyVersion>,
    /// The version it runs now.
    pub version: Option<ProxyVersion>,
    /// `api`: the Traefik API answered before and after. `container_running`:
    /// it did not answer before, so only the container could be checked.
    pub health_check: &'static str,
}

/// Put the upgrade of a server's proxy on the queue, started by `actor`.
///
/// # Errors
///
/// [`QueueError`] when the row cannot be written.
#[instrument(skip_all, fields(server_id = ?job.server_id, version = %job.version))]
pub async fn enqueue(
    db: &DatabaseConnection,
    job: &ProxyUpgradeJob,
    actor: Actor,
) -> Result<String, QueueError> {
    let queued = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::ProxyUpgrade, job, job.server_id.as_deref(), actor)?
            .target(format!("proxy:v{}", job.version)),
    )
    .await?;
    Ok(queued.id)
}

/// Run the upgrade: pull the image, swap the container for one made from it,
/// and go back to the old container when the new one is not up in time.
///
/// # Errors
///
/// Nothing is changed when the pull fails. When the new container does not
/// pass, the old one runs again and the error says what was wrong with the
/// new one.
/// `job_id` is the row of the job: the container set aside by the swap is
/// named after it, so a run that takes over from one that died finds it.
#[instrument(skip_all, fields(server_id = ?job.server_id, version = %job.version, job_id = %job_id))]
pub async fn run_upgrade(
    db: &DatabaseConnection,
    job_id: &str,
    job: &ProxyUpgradeJob,
) -> JobResult<ProxyUpgradeResult> {
    let ctx = ServerContext::resolve(db, job.server_id.as_deref()).await?;
    let result = Box::pin(upgrade(&ctx, job_id, job)).await;
    ctx.close().await;
    result
}

/// Bring back the container a run of this job that did not finish set aside.
///
/// The container that run started in its place was never checked, so it goes,
/// and the previous one gets its name back and is started.
async fn undo_interrupted_swap(
    ctx: &ServerContext,
    name: &str,
    spare: &str,
) -> Result<(), JobError> {
    if ctx.docker().inspect_container(spare).await.is_err() {
        return Ok(());
    }
    warn!(container = %spare, "an upgrade that did not finish left the previous proxy container aside; bringing it back before trying again");
    let _ = ctx.docker().remove_container(name, true).await;
    ctx.docker()
        .bollard()
        .rename_container(spare, RenameContainerOptions { name: name.to_owned() })
        .await?;
    ctx.docker().start_container_by_name(spare).await?;
    Ok(())
}

async fn upgrade(
    ctx: &ServerContext,
    job_id: &str,
    job: &ProxyUpgradeJob,
) -> JobResult<ProxyUpgradeResult> {
    let name = TRAEFIK_CONTAINER_NAME;
    undo_interrupted_swap(ctx, name, &spare_name(name, job_id)).await?;
    let before = ctx.docker().inspect_container(name).await?;
    if !is_running(&before) {
        return Err(JobError::Other(format!(
            "the proxy container {name} is {}: start it, then upgrade it",
            status_of(&before)
        )));
    }
    let previous_image =
        before.config.as_ref().and_then(|config| config.image.clone()).ok_or_else(|| {
            JobError::Other(format!("the daemon says nothing about the image of {name}"))
        })?;
    if !is_official_image(&previous_image) {
        return Err(JobError::Other(format!(
            "{name} runs {previous_image}, which is not the official image: upgrade it yourself"
        )));
    }
    let (repository, _) = split_image(&previous_image);
    let image = format!("{repository}:v{}", job.version);
    if previous_image == image {
        return Err(JobError::Other(format!("{name} already runs {image}")));
    }
    let api_before = traefik_api(ctx, name, "/api/version").await.is_ok();
    let previous_version = reported_version(ctx, name).await;
    let health_check = if api_before { "api" } else { "container_running" };

    ctx.docker().pull_image_blocking(&image).await?;
    info!(image = %image, previous = %previous_image, health_check, "image pulled; swapping the proxy container");

    let body = recreate_body(&before, &image, None)?;
    if let SwapOutcome::Reverted { reason } = swap_container(
        ctx.docker(),
        &before,
        name,
        &spare_name(name, job_id),
        body,
        SwapTiming { settle: UPGRADE_SETTLE, deadline: UPGRADE_DEADLINE },
        || async { !api_before || traefik_api(ctx, name, "/api/version").await.is_ok() },
    )
    .await?
    {
        return Err(JobError::Other(format!(
            "{image} did not pass the health check ({reason}), so the previous container ({previous_image}) runs again"
        )));
    }

    record_image(ctx, &job.data_dir, &image).await;
    let version = reported_version(ctx, name).await.or_else(|| image_version(&image));
    info!(image = %image, version = ?version, "the proxy was upgraded");
    Ok(ProxyUpgradeResult { previous_image, image, previous_version, version, health_check })
}

/// Record `image` in [`IMAGE_FILE`] under `data_dir`, so the container is
/// created from it from then on. A failure is logged: the upgrade stands.
async fn record_image(ctx: &ServerContext, data_dir: &str, image: &str) {
    let path = std::path::Path::new(data_dir).join(IMAGE_FILE);
    if let Err(e) = ctx
        .write_file_atomic(
            &path,
            format!("{}={image}\n", oxploy_traefik::version::IMAGE_KEY).as_bytes(),
        )
        .await
    {
        warn!(path = %path.display(), error = %e, "the upgraded proxy image could not be recorded; the next recreation falls back to the default image");
    }
}

/// Whether the daemon said it has no such container.
#[must_use]
pub fn is_no_container(error: &InfraError) -> bool {
    matches!(
        error,
        InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })
    )
}
