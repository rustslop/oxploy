//! The update of the panel (PLT-003, PLT-020, BAK-018, P16.S04).
//!
//! The panel cannot make again the container it runs in, so an update runs
//! in a container of its own, started by the panel from its own image and
//! detached from it ([`start_updater`]). That container runs `oxploy update`
//! ([`run_update`]): the database is dumped, the image is pulled and
//! pinned by its digest, the migrations of the new image run, and the
//! panel's container is made again from the pinned image. The new panel has
//! to answer its health check; when it does not, the previous container is
//! put back and the dump is restored. Migrations only move forward, so the
//! dump is the rollback (`docs/decisions.md`).
//!
//! What came of an update is kept in `update/status.json` under the data
//! dir, which the panel and the updater share when the data dir is a volume.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bollard::models::{
    ContainerInspectResponse, ContainerSummaryStateEnum, MountTypeEnum, RestartPolicy,
};
use bollard::service::RestartPolicyNameEnum;
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::docker::recreate::{SwapOutcome, SwapTiming, recreate_body, swap_container};
use crate::docker::{DockerClient, ExecChunk};
use crate::error::InfraError;

/// Where the image of the panel is published, unless
/// `OXPLOY_UPDATE_IMAGE_REPOSITORY` names a mirror (a fork's image).
pub const IMAGE_REPOSITORY: &str = "ghcr.io/hmziqrs/oxploy";

/// Where the releases are read, for the version to update to and the changelog.
///
/// Unless `OXPLOY_RELEASES_URL` names a mirror (a fork's releases API): a fork
/// deployment that publishes its own releases and image sets both, so its
/// update checks follow the fork instead of the default upstream (recorded for
/// the fork-mirror proof, P16.S04).
pub const RELEASES_URL: &str = "https://api.github.com/repos/hmziqrs/oxploy/releases";

/// The value `value` names, trimmed and without a trailing slash, or
/// `default` when it names none.
fn from_env(value: Option<String>, default: &str) -> String {
    value
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_owned())
}

/// The releases API the panel reads, honoring `OXPLOY_RELEASES_URL`.
#[must_use]
pub fn releases_url() -> String {
    from_env(std::env::var("OXPLOY_RELEASES_URL").ok(), RELEASES_URL)
}

/// The token `value` names for the releases API, trimmed, or `None` when
/// it names none: unauthenticated GitHub API calls share the host IP's
/// hourly allowance, which a busy NAT exhausts.
fn token_from(value: Option<String>) -> Option<String> {
    value.map(|value| value.trim().to_owned()).filter(|value| !value.is_empty())
}

/// The GitHub token for the releases API, when `OXPLOY_GITHUB_TOKEN` names one.
#[must_use]
pub fn auth_token() -> Option<String> {
    token_from(std::env::var("OXPLOY_GITHUB_TOKEN").ok())
}

/// The image repository panel updates pull from, honoring
/// `OXPLOY_UPDATE_IMAGE_REPOSITORY`.
#[must_use]
pub fn image_repository() -> String {
    from_env(std::env::var("OXPLOY_UPDATE_IMAGE_REPOSITORY").ok(), IMAGE_REPOSITORY)
}

/// The window an update may start in when none is saved.
pub const DEFAULT_AUTO_UPDATE_WINDOW: &str = "04:00-05:00";

/// The label that marks the container an update runs in.
pub const UPDATER_LABEL: &str = "com.oxploy.purpose";

/// What [`UPDATER_LABEL`] says of the container an update runs in.
pub const UPDATER_PURPOSE: &str = "updater";

/// The port the panel listens on inside its container.
pub const PANEL_PORT: u16 = 3000;

/// The directory under the data dir that keeps the status and the dump.
const UPDATE_DIR: &str = "update";
const STATUS_FILE: &str = "status.json";
const BACKUP_FILE: &str = "before-update.dump";

/// How long the new panel has to keep answering its health check.
const SETTLE: Duration = Duration::from_secs(10);

/// How long the new panel has from its start to answer.
const DEADLINE: Duration = Duration::from_secs(240);

/// How long the migrations of the new image may take.
const MIGRATE_DEADLINE: Duration = Duration::from_secs(600);

/// The step an update is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The database is being dumped.
    BackingUp,
    /// The image is being pulled.
    Pulling,
    /// The migrations of the new image are running.
    Migrating,
    /// The panel made again has to answer its health check.
    HealthCheck,
    /// The dump is being put back.
    Restoring,
}

/// How an update ended. `None` while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The new panel answered its health check.
    Done,
    /// It did not: the previous panel runs again and the dump is back.
    RolledBack,
    /// The update did not get as far as replacing the panel.
    Failed,
}

/// What came of an update, as the panel reads it back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// The id of this update.
    pub id: String,
    /// When it started, as a Unix timestamp.
    pub started_at: i64,
    /// When it ended, as a Unix timestamp, when it ended.
    pub finished_at: Option<i64>,
    /// The image the panel ran.
    pub from_image: String,
    /// The image asked for.
    pub to_image: String,
    /// That image by its digest, once it was pulled.
    pub to_image_pinned: Option<String>,
    /// The step it is at, or the last one it reached.
    pub stage: Stage,
    /// How it ended, when it ended.
    pub outcome: Option<Outcome>,
    /// What went wrong, when something did.
    pub error: Option<String>,
    /// The dump taken before the update, when one was taken.
    pub backup: Option<String>,
    /// Whether the panel started it on its own.
    pub automatic: bool,
}

/// An error of an update, as the updater reports it.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    /// The daemon refused something.
    #[error(transparent)]
    Docker(Box<InfraError>),
    /// A file under the data dir could not be read or written.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The releases could not be read.
    #[error("the releases could not be read: {0}")]
    Releases(#[from] reqwest::Error),
    /// The update stopped, with the reason.
    #[error("{0}")]
    Failed(String),
}

impl From<InfraError> for UpdateError {
    fn from(error: InfraError) -> Self {
        Self::Docker(Box::new(error))
    }
}

/// What an update is to do, as `oxploy update` is told.
#[derive(Debug, Clone)]
pub struct UpdatePlan {
    /// The container of the panel, by its id.
    pub panel: String,
    /// The image to update to.
    pub image: String,
    /// Whether the database is dumped first and put back on failure.
    pub backup: bool,
    /// The data dir of the panel, shared with the updater; empty when it
    /// is not shared.
    pub data_dir: String,
    /// Whether the panel started it on its own.
    pub automatic: bool,
}

/// A release, as GitHub names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// The tag of the release, such as `v0.2.0`.
    pub tag_name: String,
    /// Its title, when it has one.
    pub name: Option<String>,
    /// Its notes.
    pub body: Option<String>,
    /// When it was published.
    pub published_at: Option<String>,
    /// Where it is read.
    pub html_url: Option<String>,
    /// Whether it is a pre-release.
    pub prerelease: bool,
    /// Whether it is a draft (only an authenticated read sees drafts).
    #[serde(default)]
    pub draft: bool,
}

/// A clock window, `HH:MM-HH:MM`, by the minutes since local midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// The first minute that is in it.
    pub from: u32,
    /// The first minute after it.
    pub to: u32,
}

/// The parts of a database URL the updater needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseUrl {
    /// The user the panel connects as.
    pub user: String,
    /// Its password, when the URL has one.
    pub password: Option<String>,
    /// The host the panel connects to.
    pub host: String,
    /// The port it connects to.
    pub port: u16,
    /// The database.
    pub name: String,
}

/// The directory of the updates under `data_dir`.
#[must_use]
pub fn updates_dir(data_dir: &str) -> PathBuf {
    Path::new(data_dir).join(UPDATE_DIR)
}

fn status_path(data_dir: &str) -> PathBuf {
    updates_dir(data_dir).join(STATUS_FILE)
}

fn backup_path(data_dir: &str) -> PathBuf {
    updates_dir(data_dir).join(BACKUP_FILE)
}

/// What came of the last update, when the data dir keeps one.
#[must_use]
pub fn read_status(data_dir: &str) -> Option<UpdateStatus> {
    let bytes = std::fs::read(status_path(data_dir)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Keep what came of an update, whole or not, under `data_dir`.
///
/// # Errors
///
/// When the file cannot be written.
pub fn write_status(data_dir: &str, status: &UpdateStatus) -> std::io::Result<()> {
    let dir = updates_dir(data_dir);
    std::fs::create_dir_all(&dir)?;
    let spare = dir.join(format!("{STATUS_FILE}.{}.tmp", status.id));
    std::fs::write(&spare, serde_json::to_vec_pretty(status).unwrap_or_default())?;
    std::fs::rename(spare, status_path(data_dir))
}

/// The clock window `text` names, `HH:MM-HH:MM`. `None` when it names none.
#[must_use]
pub fn parse_window(text: &str) -> Option<Window> {
    let (from, to) = text.trim().split_once('-')?;
    Some(Window { from: minutes_of_day(from.trim())?, to: minutes_of_day(to.trim())? })
}

fn minutes_of_day(text: &str) -> Option<u32> {
    let (hours, minutes) = text.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours = hours.parse::<u32>().ok()?;
    let minutes = minutes.parse::<u32>().ok()?;
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

fn clock(minute: u32) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

impl Window {
    /// The window saved in the settings, or the default one.
    #[must_use]
    pub fn saved(text: Option<&str>) -> Self {
        text.and_then(parse_window).unwrap_or_else(|| {
            parse_window(DEFAULT_AUTO_UPDATE_WINDOW).unwrap_or(Self { from: 0, to: 0 })
        })
    }

    /// Whether `minute`, the minutes since local midnight, is in it. A
    /// window that ends before it begins runs over midnight.
    #[must_use]
    pub fn contains(&self, minute: u32) -> bool {
        if self.from <= self.to {
            self.from <= minute && minute < self.to
        } else {
            minute >= self.from || minute < self.to
        }
    }

    /// The window as it is written, `HH:MM-HH:MM`.
    #[must_use]
    pub fn display(&self) -> String {
        format!("{}-{}", clock(self.from), clock(self.to))
    }
}

/// The version a release tag names: `v0.2.0` is `0.2.0`.
#[must_use]
pub fn version_of(tag: &str) -> &str {
    tag.trim().trim_start_matches(['v', 'V'])
}

/// Whether `candidate` is a later release than `current`, by the numbers
/// of their versions.
#[must_use]
pub fn is_newer(candidate: &str, current: &str) -> bool {
    fn numbers(version: &str) -> Vec<u64> {
        version_of(version)
            .split(['.', '-', '+'])
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    }
    numbers(candidate) > numbers(current)
}

/// The image of a release tag.
#[must_use]
pub fn image_for(tag: &str) -> String {
    format!("{}:{}", image_repository(), tag.trim())
}

/// The releases, the newest first, as far as GitHub lists them.
///
/// # Errors
///
/// When they cannot be read.
pub async fn releases(per_page: u8) -> Result<Vec<Release>, UpdateError> {
    get_json(&format!("{}?per_page={per_page}", releases_url())).await
}

/// The newest release, as the list states it: the first that is neither a draft
/// nor a pre-release. `None` when the list holds none.
fn newest_release(releases: Vec<Release>) -> Option<Release> {
    releases.into_iter().find(|release| !release.prerelease && !release.draft)
}

/// The release GitHub marks as the latest.
///
/// When `/latest` cannot be read, the head of the list is the answer instead:
/// for a repository that was transferred, GitHub redirects the named URL to
/// the numeric one, under which `/latest` answers 404 while the named list
/// still answers (found against the fork mirror, P16.S04).
///
/// # Errors
///
/// When neither read succeeds, or the list holds no release.
pub async fn latest_release() -> Result<Release, UpdateError> {
    match get_json(&format!("{}/latest", releases_url())).await {
        Ok(release) => Ok(release),
        Err(latest_error) => match releases(1).await {
            Ok(list) => newest_release(list).ok_or_else(|| {
                UpdateError::Failed(format!("the releases list holds no release: {latest_error}"))
            }),
            Err(_) => Err(latest_error),
        },
    }
}

async fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, UpdateError> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| UpdateError::Failed(format!("no HTTP client: {e}")))?;
    let mut request = http
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(reqwest::header::USER_AGENT, concat!("oxploy/", env!("CARGO_PKG_VERSION")));
    if let Some(token) = auth_token() {
        request = request.bearer_auth(token);
    }
    request.send().await?.error_for_status()?.json::<T>().await.map_err(UpdateError::Releases)
}

/// The parts of a database URL, `postgres://user:password@host:port/database`.
#[must_use]
pub fn parse_database_url(url: &str) -> Option<DatabaseUrl> {
    let (_, rest) = url.split_once("://")?;
    let (credentials, address) = rest.rsplit_once('@')?;
    let (user, password) = credentials
        .split_once(':')
        .map_or((credentials, None), |(user, password)| (user, Some(password)));
    let authority = address.split(['/', '?']).next().unwrap_or_default();
    let name = address
        .split_once('/')
        .map_or("postgres", |(_, rest)| rest.split(['?', '#']).next().unwrap_or_default());
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok()?),
        None => (authority, 5432),
    };
    let host = host.trim_matches(['[', ']']).to_owned();
    if host.is_empty() || user.is_empty() {
        return None;
    }
    Some(DatabaseUrl {
        user: percent_decode(user),
        password: password.map(percent_decode),
        host,
        port,
        name: percent_decode(name),
    })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        let escaped = (byte == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        if let Some(value) = escaped {
            out.push(value);
            index += 3;
        } else {
            out.push(byte);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether an updater container is running.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn updater_running(docker: &DockerClient) -> Result<bool, InfraError> {
    Ok(!running_updaters(docker).await?.is_empty())
}

async fn running_updaters(docker: &DockerClient) -> Result<Vec<String>, InfraError> {
    let mut running = Vec::new();
    for summary in
        docker.list_containers_by_label(&format!("{UPDATER_LABEL}={UPDATER_PURPOSE}")).await?
    {
        if live(summary.state)
            && let Some(id) = summary.id
        {
            running.push(id);
        }
    }
    Ok(running)
}

/// Whether the daemon says a container is up, or coming up again.
fn live(state: Option<ContainerSummaryStateEnum>) -> bool {
    matches!(
        state,
        Some(ContainerSummaryStateEnum::RUNNING | ContainerSummaryStateEnum::RESTARTING)
    )
}

/// Remove the updater containers that ended, so the next one starts clean.
async fn remove_finished_updaters(docker: &DockerClient) {
    let ended = docker
        .list_containers_by_label(&format!("{UPDATER_LABEL}={UPDATER_PURPOSE}"))
        .await
        .map_or_default(|list| {
            list.into_iter()
                .filter(|summary| !live(summary.state))
                .filter_map(|summary| summary.id)
                .collect::<Vec<_>>()
        });
    for id in ended {
        if let Err(e) = docker.remove_container(&id, true).await {
            warn!(container = %id, error = %e, "an updater that ended could not be removed");
        }
    }
}

/// What the last updater container wrote, when there is one.
///
/// # Errors
///
/// When the daemon cannot be asked.
pub async fn updater_log(docker: &DockerClient, tail: u64) -> Result<String, InfraError> {
    let newest = docker
        .list_containers_by_label(&format!("{UPDATER_LABEL}={UPDATER_PURPOSE}"))
        .await?
        .into_iter()
        .max_by_key(|summary| summary.created.unwrap_or(i64::MIN));
    match newest {
        Some(summary) => {
            docker.container_log_tail(summary.id.as_deref().unwrap_or_default(), tail).await
        }
        None => Ok(String::new()),
    }
}

/// Start the container an update runs in, from the image the panel runs.
///
/// The container is detached: it goes on when the panel's container is
/// replaced. It gets the daemon's socket, and the volume of the panel's data
/// dir when the data dir is one, so the two share the status of the update.
///
/// # Errors
///
/// When the daemon said nothing about the panel, or refused the container.
pub async fn start_updater(
    docker: &DockerClient,
    panel: &ContainerInspectResponse,
    image: &str,
    backup: bool,
    data_dir: Option<&str>,
    automatic: bool,
) -> Result<String, InfraError> {
    let silent =
        || InfraError::OperationFailed("the daemon said nothing about the panel".to_owned());
    let id = panel.id.clone().ok_or_else(silent)?;
    let image_id = panel
        .image
        .clone()
        .or_else(|| panel.config.as_ref().and_then(|config| config.image.clone()))
        .ok_or_else(silent)?;
    let socket = panel
        .host_config
        .as_ref()
        .and_then(|host| host.binds.as_ref())
        .and_then(|binds| {
            binds.iter().find(|bind| {
                bind.split_once(':')
                    .is_some_and(|(_, target)| target.starts_with("/var/run/docker.sock"))
            })
        })
        .cloned()
        .unwrap_or_else(|| "/var/run/docker.sock:/var/run/docker.sock".to_owned());
    let mut binds = vec![socket];
    let mut cmd = vec![
        "update".to_owned(),
        "--container".to_owned(),
        id,
        "--image".to_owned(),
        image.to_owned(),
    ];
    if let Some(dir) = data_dir.filter(|dir| !dir.is_empty())
        && let Some(bind) = mount_of(panel, dir)
    {
        binds.push(bind);
        cmd.push("--data-dir".to_owned());
        cmd.push(dir.to_owned());
    }
    if !backup {
        cmd.push("--no-backup".to_owned());
    }
    if automatic {
        cmd.push("--automatic".to_owned());
    }
    remove_finished_updaters(docker).await;
    // Made like the panel's container and on its networks alone, with no alias
    // of its own: from any other network the address of the panel made again
    // cannot be reached for its health check.
    let mut body = recreate_body(panel, &image_id, None)?;
    body.entrypoint = Some(vec!["/usr/local/bin/oxploy".to_owned()]);
    body.cmd = Some(cmd);
    body.env = std::env::var("DOCKER_HOST").ok().map(|host| vec![format!("DOCKER_HOST={host}")]);
    body.labels = Some(HashMap::from([(UPDATER_LABEL.to_owned(), UPDATER_PURPOSE.to_owned())]));
    body.exposed_ports = None;
    if let Some(host) = body.host_config.as_mut() {
        host.port_bindings = None;
        host.binds = Some(binds);
        host.restart_policy = Some(RestartPolicy::default());
    }
    for endpoint in body
        .networking_config
        .iter_mut()
        .filter_map(|config| config.endpoints_config.as_mut())
        .flat_map(|endpoints| endpoints.values_mut())
    {
        endpoint.aliases = None;
    }
    docker
        .create_and_start_container_body(&format!("oxploy-updater-{}", ulid::Ulid::new()), body)
        .await
}

/// The bind that mounts the panel's `dir` from the host, as a container is
/// given it. `None` when the dir is not mounted: it lives in the container
/// then, and nothing can share it.
fn mount_of(panel: &ContainerInspectResponse, dir: &str) -> Option<String> {
    let host = panel.host_config.as_ref()?;
    let target = |bind: &str| bind.split(':').nth(1).is_some_and(|target| target == dir);
    if let Some(found) =
        host.binds.as_ref().and_then(|binds| binds.iter().find(|bind| target(bind)))
    {
        return Some(found.clone());
    }
    host.mounts.as_ref()?.iter().find_map(|mount| {
        let source = mount.source.clone()?;
        (mount.target.as_deref() == Some(dir)
            && matches!(mount.typ, Some(MountTypeEnum::BIND | MountTypeEnum::VOLUME)))
        .then(|| format!("{source}:{dir}"))
    })
}

/// Run an update: the whole of it, in the container an update runs in.
///
/// Every step keeps [`UpdateStatus`] under the data dir, when the updater
/// was given one. A dump that fails stops the update before anything
/// changes. Whatever fails after the migrations started puts the dump back.
#[instrument(skip_all, fields(panel = %plan.panel, image = %plan.image))]
pub async fn run_update(docker: &DockerClient, plan: UpdatePlan) -> UpdateStatus {
    let mut status = UpdateStatus {
        id: ulid::Ulid::new().to_string(),
        started_at: chrono::Utc::now().timestamp(),
        finished_at: None,
        from_image: String::new(),
        to_image: plan.image.clone(),
        to_image_pinned: None,
        stage: if plan.backup { Stage::BackingUp } else { Stage::Pulling },
        outcome: None,
        error: None,
        backup: None,
        automatic: plan.automatic,
    };
    let keep = |status: &UpdateStatus| {
        if !plan.data_dir.is_empty()
            && let Err(e) = write_status(&plan.data_dir, status)
        {
            warn!(error = %e, "the update could not be recorded");
        }
    };
    let panel = match docker.inspect_container(&plan.panel).await {
        Ok(panel) => panel,
        Err(e) => {
            return finish(
                &mut status,
                Outcome::Failed,
                Some(format!("the container of the panel could not be read: {e}")),
                &keep,
            );
        }
    };
    status.from_image =
        panel.config.as_ref().and_then(|config| config.image.clone()).unwrap_or_default();
    let name = panel.name.clone().unwrap_or_default().trim_start_matches('/').to_owned();
    let spare = format!("{name}-before-update");
    keep(&status);

    let database = database_url_of(&panel);
    let mut dump: Option<(ContainerInspectResponse, DatabaseUrl, PathBuf)> = None;
    if plan.backup {
        status.stage = Stage::BackingUp;
        keep(&status);
        match database.as_ref() {
            None => {
                return finish(
                    &mut status,
                    Outcome::Failed,
                    Some(
                        "the panel's DATABASE_URL could not be read; the update was not started"
                            .to_owned(),
                    ),
                    &keep,
                );
            }
            Some(database) => {
                match dump_database(docker, &panel, database, &backup_path(&plan.data_dir)).await {
                    Ok(container) => {
                        status.backup = Some(backup_path(&plan.data_dir).display().to_string());
                        dump = Some((container, database.clone(), backup_path(&plan.data_dir)));
                    }
                    Err(e) => {
                        return finish(&mut status, Outcome::Failed, Some(e.to_string()), &keep);
                    }
                }
            }
        }
    }

    status.stage = Stage::Pulling;
    keep(&status);
    if let Err(e) = docker.pull_image_blocking(&plan.image).await {
        return finish(
            &mut status,
            Outcome::Failed,
            Some(format!("the image {} could not be pulled: {e}", plan.image)),
            &keep,
        );
    }
    let pinned = match pin_image(docker, &plan.image).await {
        Ok(pinned) => pinned,
        Err(e) => return finish(&mut status, Outcome::Failed, Some(e.to_string()), &keep),
    };
    status.to_image_pinned = Some(pinned.clone());

    status.stage = Stage::Migrating;
    keep(&status);
    if let Err(e) = run_migrations(docker, &panel, &pinned, &name).await {
        restore(docker, dump.as_ref()).await;
        return finish(&mut status, Outcome::Failed, Some(e.to_string()), &keep);
    }

    status.stage = Stage::HealthCheck;
    keep(&status);
    let body = match recreate_body(&panel, &pinned, None) {
        Ok(body) => body,
        Err(e) => {
            restore(docker, dump.as_ref()).await;
            return finish(
                &mut status,
                Outcome::Failed,
                Some(format!("the panel could not be made again: {e}")),
                &keep,
            );
        }
    };
    let health = || async {
        match docker.inspect_container(&name).await {
            Ok(current) => match address_of(&current) {
                Some(ip) => healthy(&ip).await,
                None => false,
            },
            Err(_) => false,
        }
    };
    let timing = SwapTiming { settle: SETTLE, deadline: DEADLINE };
    let outcome = swap_container(docker, &panel, &name, &spare, body, timing, health).await;
    match outcome {
        Ok(SwapOutcome::Done) => finish(&mut status, Outcome::Done, None, &keep),
        Ok(SwapOutcome::Reverted { reason }) => {
            rollback(docker, &mut status, dump.as_ref(), reason, &keep).await
        }
        Err(e) => {
            rollback(
                docker,
                &mut status,
                dump.as_ref(),
                format!("the panel could not be replaced: {e}"),
                &keep,
            )
            .await
        }
    }
}

fn finish(
    status: &mut UpdateStatus,
    outcome: Outcome,
    error: Option<String>,
    keep: &(impl Fn(&UpdateStatus) + Sync),
) -> UpdateStatus {
    status.outcome = Some(outcome);
    status.error = error;
    status.finished_at = Some(chrono::Utc::now().timestamp());
    keep(status);
    info!(update = %status.id, ?outcome, error = ?status.error, "the update ended");
    status.clone()
}

async fn rollback(
    docker: &DockerClient,
    status: &mut UpdateStatus,
    dump: Option<&(ContainerInspectResponse, DatabaseUrl, PathBuf)>,
    reason: String,
    keep: &(impl Fn(&UpdateStatus) + Sync),
) -> UpdateStatus {
    status.stage = Stage::Restoring;
    keep(status);
    restore(docker, dump).await;
    finish(status, Outcome::RolledBack, Some(reason), keep)
}

/// Put the dump back, when one was taken.
async fn restore(
    docker: &DockerClient,
    dump: Option<&(ContainerInspectResponse, DatabaseUrl, PathBuf)>,
) {
    let Some((container, database, path)) = dump else { return };
    if let Err(e) = restore_database(docker, container, database, path).await {
        warn!(error = %e, "the dump could not be put back");
    }
}

fn database_url_of(panel: &ContainerInspectResponse) -> Option<DatabaseUrl> {
    let entry = panel
        .config
        .as_ref()?
        .env
        .as_ref()?
        .iter()
        .find(|entry| entry.starts_with("DATABASE_URL="))?;
    parse_database_url(entry.trim_start_matches("DATABASE_URL="))
}

fn id_of(container: &ContainerInspectResponse) -> Result<String, UpdateError> {
    container
        .id
        .clone()
        .ok_or_else(|| UpdateError::Failed("the daemon said nothing about a container".to_owned()))
}

pub(crate) async fn database_container(
    docker: &DockerClient,
    panel: &ContainerInspectResponse,
    host: &str,
) -> Result<ContainerInspectResponse, UpdateError> {
    let panel_networks: Vec<String> = panel
        .network_settings
        .as_ref()
        .and_then(|networks| networks.networks.as_ref())
        .map_or_default(|networks| networks.keys().cloned().collect());
    let mut found: Option<ContainerInspectResponse> = None;
    for summary in docker.list_containers().await? {
        if !live(summary.state) {
            continue;
        }
        let Some(id) = summary.id.as_deref() else { continue };
        let Ok(inspect) = docker.inspect_container(id).await else { continue };
        if inspect.id == panel.id || !names_database(&inspect, host, &panel_networks) {
            continue;
        }
        if found.is_some() {
            return Err(UpdateError::Failed(format!(
                "more than one running container answers to the database host {host}; the update was not started"
            )));
        }
        found = Some(inspect);
    }
    found.ok_or_else(|| {
        UpdateError::Failed(format!(
            "no running container on the panel's networks answers to the database host {host}; the update was not started"
        ))
    })
}

fn names_database(
    inspect: &ContainerInspectResponse,
    host: &str,
    panel_networks: &[String],
) -> bool {
    let Some(networks) =
        inspect.network_settings.as_ref().and_then(|networks| networks.networks.as_ref())
    else {
        return false;
    };
    let aliased = networks.iter().any(|(network, endpoint)| {
        panel_networks.iter().any(|mine| mine == network)
            && endpoint
                .aliases
                .as_ref()
                .is_some_and(|aliases| aliases.iter().any(|alias| alias == host))
    });
    if aliased {
        return true;
    }
    let name = inspect.name.as_deref().unwrap_or_default().trim_start_matches('/');
    name == host || name.strip_prefix(host).is_some_and(|rest| rest.starts_with('.'))
}

/// The address of a container on the first network it is on.
fn address_of(container: &ContainerInspectResponse) -> Option<String> {
    let (_, endpoint) = container.network_settings.as_ref()?.networks.as_ref()?.iter().next()?;
    let ip = endpoint.ip_address.as_deref()?.trim();
    (!ip.is_empty()).then(|| ip.to_owned())
}

async fn healthy(ip: &str) -> bool {
    let Ok(http) = reqwest::Client::builder().timeout(Duration::from_secs(3)).build() else {
        return false;
    };
    http.get(format!("http://{ip}:{PANEL_PORT}/api/v1/health"))
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
}

/// Dump the panel's database into `path`, with the `pg_dump` of the
/// container the database runs in, and say which container that is.
async fn dump_database(
    docker: &DockerClient,
    panel: &ContainerInspectResponse,
    database: &DatabaseUrl,
    path: &Path,
) -> Result<ContainerInspectResponse, UpdateError> {
    let container = database_container(docker, panel, &database.host).await?;
    let id = id_of(&container)?;
    if let Some(parent) = path.parent() {
        crate::private_fs::create_dir_all(parent)?;
        crate::private_fs::restrict_dir(parent)?;
    }
    let mut exec = docker
        .start_exec_output(
            &id,
            &["pg_dump", "-U", &database.user, "-d", &database.name, "--format=custom"],
            &[("PGPASSWORD", database.password.as_deref().unwrap_or(""))],
        )
        .await?;
    let mut file = tokio::fs::File::from_std(crate::private_fs::create_file(path)?);
    while let Some(chunk) = exec.next_chunk().await? {
        if let ExecChunk::Stdout(bytes) = chunk {
            tokio::io::AsyncWriteExt::write_all(&mut file, &bytes).await?;
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut file).await?;
    drop(file);
    let code = exec.finish().await?;
    let mut head = [0u8; 5];
    let starts_like_a_dump = match tokio::fs::File::open(path).await {
        Ok(mut file) => {
            use tokio::io::AsyncReadExt;
            file.read_exact(&mut head).await.is_ok() && head == *b"PGDMP"
        }
        Err(_) => false,
    };
    if code != 0 || !starts_like_a_dump {
        let _ = std::fs::remove_file(path);
        return Err(UpdateError::Failed(format!(
            "the database could not be dumped (pg_dump ended with code {code}); the update was not started"
        )));
    }
    Ok(container)
}

fn quoted(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

/// Put `path` back into the database: the database is dropped and made
/// again, and the dump is read into it.
async fn restore_database(
    docker: &DockerClient,
    container: &ContainerInspectResponse,
    database: &DatabaseUrl,
    path: &Path,
) -> Result<(), UpdateError> {
    let id = id_of(container)?;
    for statement in [
        format!("DROP DATABASE {} WITH (FORCE)", quoted(&database.name)),
        format!("CREATE DATABASE {} OWNER {}", quoted(&database.name), quoted(&database.user)),
    ] {
        let out = docker
            .exec_output(
                &id,
                &[
                    "psql",
                    "-U",
                    &database.user,
                    "-d",
                    "postgres",
                    "-v",
                    "ON_ERROR_STOP=1",
                    "-c",
                    &statement,
                ],
                &[],
            )
            .await?;
        if out.exit_code != 0 {
            return Err(UpdateError::Failed(format!(
                "the database could not be made empty again: {}",
                out.stderr.trim()
            )));
        }
    }
    let dump = tokio::fs::File::open(path).await?;
    let (result, _bytes) = docker
        .exec_with_stdin_stream(
            &id,
            &["pg_restore", "-U", &database.user, "-d", &database.name, "--exit-on-error"],
            &[],
            dump,
        )
        .await?;
    if result.exit_code != 0 {
        return Err(UpdateError::Failed(format!(
            "the dump could not be read back: {}",
            result.stderr.trim()
        )));
    }
    Ok(())
}

/// The image `image` by its digest, so that what runs is what was pulled.
async fn pin_image(docker: &DockerClient, image: &str) -> Result<String, UpdateError> {
    let inspect = docker.inspect_image(image).await?;
    inspect
        .repo_digests
        .as_ref()
        .and_then(|digests| digests.first().cloned())
        .or(inspect.id)
        .ok_or_else(|| {
            UpdateError::Failed(format!("the daemon said nothing about the image {image}"))
        })
}

/// Run the migrations of the new image, in a container of that image made
/// like the panel's and gone when they ended.
async fn run_migrations(
    docker: &DockerClient,
    panel: &ContainerInspectResponse,
    image: &str,
    name: &str,
) -> Result<(), UpdateError> {
    let mut body = recreate_body(panel, image, None)?;
    body.entrypoint = Some(vec!["/usr/local/bin/oxploy".to_owned()]);
    body.cmd = Some(vec!["migrate".to_owned()]);
    body.exposed_ports = None;
    body.labels = Some(HashMap::from([(UPDATER_LABEL.to_owned(), UPDATER_PURPOSE.to_owned())]));
    if let Some(host) = body.host_config.as_mut() {
        host.port_bindings = None;
        host.binds = None;
        host.restart_policy = Some(RestartPolicy {
            name: Some(RestartPolicyNameEnum::NO),
            maximum_retry_count: Some(0),
        });
    }
    if let Some(endpoints) =
        body.networking_config.as_mut().and_then(|config| config.endpoints_config.as_mut())
    {
        for endpoint in endpoints.values_mut() {
            endpoint.aliases = None;
        }
    }
    let id =
        docker.create_and_start_container_body(&format!("{name}-update-migrate"), body).await?;
    let deadline = Instant::now() + MIGRATE_DEADLINE;
    loop {
        let state = docker.inspect_container(&id).await?;
        let running = state.state.as_ref().and_then(|state| state.running).unwrap_or(false);
        let code = state.state.and_then(|state| state.exit_code).unwrap_or(-1);
        if !running {
            if code == 0 {
                let _ = docker.remove_container(&id, true).await;
                return Ok(());
            }
            // The container is gone in a moment; its log tail is the only
            // record of why the migrations ended (P18.S07).
            let tail = docker.container_log_tail(&id, 30).await.unwrap_or_default();
            let last_lines = tail
                .lines()
                .filter(|line| !line.trim().is_empty())
                .rev()
                .take(5)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" | ");
            let _ = docker.remove_container(&id, true).await;
            return Err(UpdateError::Failed(format!(
                "the migrations of the new image ended with code {code}: {last_lines}"
            )));
        }
        if Instant::now() >= deadline {
            let _ = docker.remove_container(&id, true).await;
            return Err(UpdateError::Failed(
                "the migrations of the new image did not end in time".to_owned(),
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_parses_the_default_and_over_midnight() {
        let day = parse_window("04:00-05:00").expect("default window parses");
        assert!(day.contains(4 * 60));
        assert!(day.contains(4 * 60 + 59));
        assert!(!day.contains(5 * 60));
        let night = parse_window("23:30-00:30").expect("over-midnight window parses");
        assert!(night.contains(23 * 60 + 45));
        assert!(night.contains(15));
        assert!(!night.contains(12 * 60));
        assert_eq!(Window::saved(None).display(), "04:00-05:00");
        assert_eq!(Window::saved(Some("garbage")).display(), "04:00-05:00");
        assert!(parse_window("soon").is_none());
        assert!(parse_window("24:00-25:00").is_none());
        assert!(parse_window("4:00-05:00").is_none());
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert_eq!(version_of("v0.2.0"), "0.2.0");
        assert!(is_newer("v0.3.0", "0.2.9"));
        assert!(is_newer("1.0.0", "v0.99.99"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
    }

    fn release(tag: &str, prerelease: bool, draft: bool) -> Release {
        Release {
            tag_name: tag.to_string(),
            name: None,
            body: None,
            published_at: None,
            html_url: None,
            prerelease,
            draft,
        }
    }

    #[test]
    fn newest_release_skips_drafts_and_pre_releases() {
        let picked = newest_release(vec![
            release("v9.9.9-draft", false, true),
            release("v9.9.9-rc", true, false),
            release("v1.2.3", false, false),
        ])
        .expect("a release is picked");
        assert_eq!(picked.tag_name, "v1.2.3");
        assert!(newest_release(Vec::new()).is_none());
        assert!(newest_release(vec![release("v1-rc", true, false)]).is_none());
    }

    #[test]
    fn env_token_is_trimmed_and_empty_means_none() {
        assert_eq!(token_from(None), None);
        assert_eq!(token_from(Some(String::new())), None);
        assert_eq!(token_from(Some("  ".to_string())), None);
        assert_eq!(token_from(Some(" ghp_example ".to_string())), Some("ghp_example".to_string()));
    }

    #[test]
    fn env_overrides_fall_back_to_the_defaults() {
        assert_eq!(
            from_env(None, "https://example.test/releases"),
            "https://example.test/releases"
        );
        assert_eq!(from_env(Some(String::new()), "d"), "d");
        assert_eq!(from_env(Some("  ".to_string()), "d"), "d");
        assert_eq!(
            from_env(Some("https://fork.test/releases/".to_string()), "d"),
            "https://fork.test/releases"
        );
        assert_eq!(from_env(Some(" ghcr.io/fork/oxploy ".to_string()), "d"), "ghcr.io/fork/oxploy");
    }

    #[test]
    fn the_image_of_a_tag_is_pinned_to_that_tag() {
        assert_eq!(image_for("v1.2.3"), "ghcr.io/hmziqrs/oxploy:v1.2.3");
        assert_eq!(image_for("  v1.2.3 "), "ghcr.io/hmziqrs/oxploy:v1.2.3");
    }

    #[test]
    fn status_round_trips_through_the_data_dir() {
        let dir = std::env::temp_dir().join(format!("oxploy-update-unit-{}", ulid::Ulid::new()));
        let data_dir = dir.to_string_lossy().into_owned();
        let status = UpdateStatus {
            id: "u1".to_string(),
            started_at: 10,
            finished_at: Some(20),
            from_image: "a:v1".to_string(),
            to_image: "a:v2".to_string(),
            to_image_pinned: None,
            stage: Stage::HealthCheck,
            outcome: Some(Outcome::RolledBack),
            error: Some("no answer".to_string()),
            backup: Some("b.dump".to_string()),
            automatic: true,
        };
        write_status(&data_dir, &status).expect("status writes");
        let read = read_status(&data_dir).expect("status reads back");
        assert_eq!(read.id, "u1");
        assert_eq!(read.stage, Stage::HealthCheck);
        assert_eq!(read.outcome, Some(Outcome::RolledBack));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
