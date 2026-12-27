//! The update of the panel, from the panel (PLT-003, PLT-004, PLT-020,
//! BAK-018, P16.S04).
//!
//! An update runs in a container of its own, which [`update_server`] starts
//! from the panel's own image once this request is answered
//! (`oxploy_infra::update`). So the panel's container can be replaced while
//! the update goes on, and what came of it is read back from the data dir by
//! [`get_update_status`]. The changelog is the list of the releases of the
//! project, and the panel updates itself inside a window of the day
//! ([`spawn_auto_update`]).

use std::time::Duration;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use chrono::Timelike;
use oxploy_infra::db::entities::web_server_settings;
use oxploy_infra::db::services::core::find_web_server_settings;
use oxploy_infra::update::{self as updater, Release, Window};
use sea_orm::ActiveModelTrait;
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::proxy_ops::own_container;
use crate::state::AppState;

/// How often the panel looks whether it may update itself.
const CHECK_INTERVAL: Duration = Duration::from_mins(15);

/// How long after the server starts the first look runs.
const FIRST_CHECK_DELAY: Duration = Duration::from_mins(5);

/// The file, under the update dir, that keeps which release the panel last
/// tried to update to, and on what day: one try per release per day.
const TRIED_FILE: &str = "auto-update.json";

fn upstream(e: updater::UpdateError) -> ApiError {
    ApiError::Upstream(format!("the releases could not be read: {e}"))
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(e.to_string())
}

/// An enum as its JSON names it, `backing_up` for `Stage::BackingUp`.
fn word<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn timezone_of(settings: Option<&web_server_settings::Model>) -> String {
    settings
        .and_then(|settings| settings.instance_timezone.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(oxploy_jobs::timezone::DEFAULT_INSTANCE_TIMEZONE)
        .to_owned()
}

/// What a check for updates found.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateData {
    /// The version the panel runs.
    pub current_version: String,
    /// The version of the latest release.
    pub latest_version: String,
    /// Whether that release is later than the one running.
    pub update_available: bool,
    /// The image an update would pull.
    pub image: String,
}

async fn update_data() -> Result<UpdateData, ApiError> {
    let release = updater::latest_release().await.map_err(upstream)?;
    let current = updater::version_of(env!("CARGO_PKG_VERSION")).to_owned();
    let latest = updater::version_of(&release.tag_name).to_owned();
    Ok(UpdateData {
        update_available: updater::is_newer(&latest, &current),
        image: updater::image_for(&release.tag_name),
        latest_version: latest,
        current_version: current,
    })
}

/// `POST /settings/update-data`: whether a release is newer than the one
/// running.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/update-data",
    operation_id = "update_get_update_data",
    tag = "settings",
    responses((status = OK, body = UpdateData), (status = BAD_GATEWAY, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_update_data(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<UpdateData>, ApiError> {
    auth.require_admin()?;
    Ok(Json(update_data().await?))
}

/// Request body for starting an update.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PanelUpdateRequest {
    /// The image to update to. Left out: the latest release.
    pub image: Option<String>,
}

/// What starting an update answered.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStarted {
    /// `started`.
    pub status: &'static str,
    /// The image the panel is updated to.
    pub image: String,
    /// Whether the database is dumped first.
    pub backup: bool,
    /// The id of the container the update runs in.
    pub updater_id: String,
    /// Where to read what comes of it.
    pub status_url: &'static str,
}

/// `POST /settings/update-server`: update the panel.
///
/// The update runs in a container of its own, detached from the panel: the
/// database is dumped, the image is pulled and pinned, its migrations run,
/// and the panel's container is made again from it. A panel that does not
/// answer its health check is replaced by the previous one, and the dump is
/// put back. Answered once that container is started.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/update-server",
    operation_id = "update_update_server",
    tag = "settings",
    request_body = PanelUpdateRequest,
    responses(
        (status = ACCEPTED, body = UpdateStarted),
        (status = CONFLICT, body = Object),
        (status = BAD_GATEWAY, body = Object),
    ),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_server(
    auth: AuthUser,
    State(state): State<AppState>,
    body: Option<Json<PanelUpdateRequest>>,
) -> Result<(StatusCode, Json<UpdateStarted>), ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let named = body.and_then(|Json(body)| body.image).filter(|image| !image.trim().is_empty());
    let Some(image) = named else {
        let data = update_data().await?;
        if !data.update_available {
            return Err(ApiError::Conflict(format!(
                "the panel already runs the latest release ({})",
                data.current_version
            )));
        }
        return start(&state, &data.image, false).await;
    };
    start(&state, &image, false).await
}

/// Start the container an update runs in.
async fn start(
    state: &AppState,
    image: &str,
    automatic: bool,
) -> Result<(StatusCode, Json<UpdateStarted>), ApiError> {
    let panel = own_container(state).await?;
    let settings = find_web_server_settings(&state.db, "default").await?;
    let backup = settings.as_ref().is_none_or(|settings| settings.is_backup_before_update_enabled);
    let ctx = state.resolve_server(None).await?;
    let started = async {
        if updater::updater_running(ctx.docker()).await.map_err(internal)? {
            return Err(ApiError::Conflict("an update of the panel is already running".to_owned()));
        }
        updater::start_updater(
            ctx.docker(),
            &panel,
            image,
            backup,
            Some(&state.config.data_dir),
            automatic,
        )
        .await
        .map_err(internal)
    }
    .await;
    ctx.close().await;
    let updater_id = started?;
    warn!(image, automatic, "an update of the panel was started");
    Ok((
        StatusCode::ACCEPTED,
        Json(UpdateStarted {
            status: "started",
            image: image.to_owned(),
            backup,
            updater_id,
            status_url: "/settings/update-status",
        }),
    ))
}

/// What came of an update.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    /// The id of the update.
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
    /// The step it is at, or the last one it reached: `backing_up`, `pulling`,
    /// `migrating`, `health_check` or `restoring`.
    pub stage: String,
    /// How it ended, when it ended: `done`, `rolled_back` or `failed`.
    pub outcome: Option<String>,
    /// What went wrong, when something did.
    pub error: Option<String>,
    /// The dump taken before the update, when one was taken.
    pub backup: Option<String>,
    /// Whether the panel started it on its own.
    pub automatic: bool,
}

impl From<&updater::UpdateStatus> for UpdateView {
    fn from(status: &updater::UpdateStatus) -> Self {
        Self {
            id: status.id.clone(),
            started_at: status.started_at,
            finished_at: status.finished_at,
            from_image: status.from_image.clone(),
            to_image: status.to_image.clone(),
            to_image_pinned: status.to_image_pinned.clone(),
            stage: word(&status.stage),
            outcome: status.outcome.map(|outcome| word(&outcome)),
            error: status.error.clone(),
            backup: status.backup.clone(),
            automatic: status.automatic,
        }
    }
}

/// The state of the update of the panel.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatusResponse {
    /// Whether the container an update runs in is up.
    pub running: bool,
    /// What came of the last update, when the data dir keeps one.
    pub last: Option<UpdateView>,
    /// The last lines the updater wrote.
    pub log: String,
    /// Why the daemon could not be asked, when it could not.
    pub error: Option<String>,
}

/// `GET /settings/update-status`: what became of the update.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/update-status",
    operation_id = "update_get_update_status",
    tag = "settings",
    responses((status = OK, body = UpdateStatusResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_update_status(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<UpdateStatusResponse>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let last = updater::read_status(&state.config.data_dir).as_ref().map(UpdateView::from);
    let ctx = state.resolve_server(None).await?;
    let asked = async {
        let running = updater::updater_running(ctx.docker()).await.map_err(internal)?;
        let log = updater::updater_log(ctx.docker(), 200).await.map_err(internal)?;
        Ok::<_, ApiError>((running, log))
    }
    .await;
    ctx.close().await;
    let (running, log, error) = match asked {
        Ok((running, log)) => (running, log, None),
        Err(e) => (false, String::new(), Some(format!("{e:?}"))),
    };
    Ok(Json(UpdateStatusResponse { running, last, log, error }))
}

/// One release, for the changelog.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ReleaseView {
    /// The tag of the release.
    pub tag_name: String,
    /// Its title.
    pub name: Option<String>,
    /// Its notes, as Markdown.
    pub body: Option<String>,
    /// When it was published.
    pub published_at: Option<String>,
    /// Whether it is a pre-release.
    pub prerelease: bool,
}

impl From<Release> for ReleaseView {
    fn from(release: Release) -> Self {
        Self {
            tag_name: release.tag_name,
            name: release.name,
            body: release.body,
            published_at: release.published_at,
            prerelease: release.prerelease,
        }
    }
}

/// Query of the changelog.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ChangelogQuery {
    /// How many releases to list, at most 50. 20 when left out.
    pub limit: Option<u8>,
}

/// The changelog.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Changelog {
    /// The version the panel runs.
    pub current_version: String,
    /// The releases, the newest first.
    pub entries: Vec<ReleaseView>,
}

/// `GET /settings/changelog`: the releases of the project, the newest first,
/// for the changelog view.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/changelog",
    operation_id = "update_get_changelog",
    tag = "settings",
    params(ChangelogQuery),
    responses((status = OK, body = Changelog), (status = BAD_GATEWAY, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_changelog(
    auth: AuthUser,
    State(_state): State<AppState>,
    Query(query): Query<ChangelogQuery>,
) -> Result<Json<Changelog>, ApiError> {
    auth.require_admin()?;
    let limit = query.limit.unwrap_or(20).clamp(1, 50);
    let entries = updater::releases(limit).await.map_err(upstream)?;
    Ok(Json(Changelog {
        current_version: updater::version_of(env!("CARGO_PKG_VERSION")).to_owned(),
        entries: entries.into_iter().map(ReleaseView::from).take(limit.into()).collect(),
    }))
}

/// The schedule of the automatic update.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AutoUpdateSettings {
    /// Whether the panel updates itself inside the window.
    pub enabled: bool,
    /// The window, `HH:MM-HH:MM`, in the instance timezone.
    pub window: String,
    /// The timezone the window is read in.
    pub timezone: String,
    /// Whether the database is dumped before an update.
    pub backup_before_update: bool,
}

/// Request body for the schedule of the automatic update. Every field left
/// out keeps its value.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AutoUpdateRequest {
    /// Whether the panel updates itself inside the window.
    pub enabled: Option<bool>,
    /// The window, `HH:MM-HH:MM`, in the instance timezone. An empty string
    /// is the default window.
    pub window: Option<String>,
    /// Whether the database is dumped before an update.
    pub backup_before_update: Option<bool>,
}

fn view(settings: Option<&web_server_settings::Model>) -> AutoUpdateSettings {
    AutoUpdateSettings {
        enabled: settings.is_some_and(|settings| settings.is_auto_update_enabled),
        window: Window::saved(settings.and_then(|settings| settings.auto_update_window.as_deref()))
            .display(),
        timezone: timezone_of(settings),
        backup_before_update: settings
            .is_none_or(|settings| settings.is_backup_before_update_enabled),
    }
}

/// `GET /settings/auto-update`: whether and when the panel updates itself.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/auto-update",
    operation_id = "update_get_auto_update",
    tag = "settings",
    responses((status = OK, body = AutoUpdateSettings)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_auto_update(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<AutoUpdateSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let settings = find_web_server_settings(&state.db, "default").await?;
    Ok(Json(view(settings.as_ref())))
}

/// `PUT /settings/auto-update`: whether and when the panel updates itself.
///
/// Inside the window the panel looks for a release newer than the one it
/// runs and starts the same update [`update_server`] does, once per release
/// per day. A window that is not `HH:MM-HH:MM` is refused.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/settings/auto-update",
    operation_id = "update_update_auto_update",
    tag = "settings",
    request_body = AutoUpdateRequest,
    responses((status = OK, body = AutoUpdateSettings), (status = UNPROCESSABLE_ENTITY, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_auto_update(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AutoUpdateRequest>,
) -> Result<Json<AutoUpdateSettings>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let window = body.window.as_deref().map(str::trim);
    if window.is_some_and(|window| !window.is_empty() && updater::parse_window(window).is_none()) {
        return Err(ApiError::Validation {
            fields: std::collections::HashMap::from([(
                "window".to_owned(),
                vec![format!(
                    "'{}' is not a window such as 04:00-05:00",
                    window.unwrap_or_default()
                )],
            )]),
        });
    }
    let existing = find_web_server_settings(&state.db, "default").await?;
    let creating = existing.is_none();
    let mut active: web_server_settings::ActiveModel = match existing {
        Some(model) => model.into(),
        None => web_server_settings::ActiveModel {
            id: sea_orm::Set("default".to_owned()),
            ..Default::default()
        },
    };
    if let Some(enabled) = body.enabled {
        active.is_auto_update_enabled = sea_orm::Set(enabled);
    }
    if let Some(window) = window {
        let saved = (!window.is_empty()).then(|| Window::saved(Some(window)).display());
        active.auto_update_window = sea_orm::Set(saved);
    }
    if let Some(backup) = body.backup_before_update {
        active.is_backup_before_update_enabled = sea_orm::Set(backup);
    }
    let saved =
        if creating { active.insert(&state.db).await? } else { active.update(&state.db).await? };
    Ok(Json(view(Some(&saved))))
}

#[derive(Debug, Serialize, Deserialize)]
struct Tried {
    tag: String,
    day: String,
}

/// Whether the panel already tried to update to `tag` on `day`.
fn already_tried(data_dir: &str, tag: &str, day: &str) -> bool {
    std::fs::read(updater::updates_dir(data_dir).join(TRIED_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Tried>(&bytes).ok())
        .is_some_and(|tried| tried.tag == tag && tried.day == day)
}

/// Keep that the panel tried to update to `tag` on `day`.
fn record_try(data_dir: &str, tag: &str, day: &str) {
    let dir = updater::updates_dir(data_dir);
    let path = dir.join(TRIED_FILE);
    let record = Tried { tag: tag.to_owned(), day: day.to_owned() };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(&record)
        && let Err(e) = std::fs::write(&path, bytes)
    {
        warn!(path = %path.display(), error = %e, "the release the panel tried to update to could not be kept");
    }
}

/// Look whether the panel may update itself, and start it when it may.
///
/// It may when the toggle is on, the instance time is inside the window, a
/// release is newer than the one running, and it has not tried that release
/// today.
async fn auto_update_pass(state: &AppState) -> Result<(), ApiError> {
    let settings = find_web_server_settings(&state.db, "default").await?;
    let Some(settings) = settings.filter(|settings| settings.is_auto_update_enabled) else {
        return Ok(());
    };
    let zone = settings
        .instance_timezone
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .and_then(|name| name.parse::<chrono_tz::Tz>().ok())
        .unwrap_or(chrono_tz::UTC);
    let now = chrono::Utc::now().with_timezone(&zone);
    let minute = u32::try_from(now.time().num_seconds_from_midnight()).unwrap_or(0) / 60;
    if !Window::saved(settings.auto_update_window.as_deref()).contains(minute) {
        return Ok(());
    }
    let release = updater::latest_release().await.map_err(upstream)?;
    if !updater::is_newer(&release.tag_name, env!("CARGO_PKG_VERSION")) {
        return Ok(());
    }
    let day = now.date_naive().to_string();
    if already_tried(&state.config.data_dir, &release.tag_name, &day) {
        return Ok(());
    }
    record_try(&state.config.data_dir, &release.tag_name, &day);
    let (_, started) = start(state, &updater::image_for(&release.tag_name), true).await?;
    warn!(image = %started.image, "the panel started an update of itself");
    Ok(())
}

/// Every [`CHECK_INTERVAL`], look whether the panel may update itself
/// (PLT-004). A look that fails is logged, and the next one looks again.
pub fn spawn_auto_update(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        loop {
            if let Err(e) = auto_update_pass(&state).await {
                warn!(error = ?e, "the panel could not look whether to update itself");
            }
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    })
}
