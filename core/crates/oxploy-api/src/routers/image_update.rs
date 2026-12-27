//! Image update checks (APP-020, P05.S11).
//!
//! The check asks the registry of every image-based application whether the
//! tag it runs points at a new digest.
//!
//! The server checks every [`POLL_INTERVAL`] and `POST
//! /applications/image-update/run` checks now. One check at a time runs in a
//! process, so the two never both find the same new digest and deploy twice.
//!
//! The check is pure registry and daemon reading until it finds something: an
//! application in `notify` mode only tells the channels subscribed to the
//! image-update event, and one in `redeploy` mode also puts a deploy of itself
//! on the queue, as the server itself would start it.

#![allow(missing_docs)]

use std::time::Duration;

use axum::{Json, extract::State};
use futures::stream::{self, StreamExt};
use oxploy_domain::image_update::{
    ImageReference, ImageReferenceParse, local_image_digest, split_image_reference, update_found,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::application;
use oxploy_infra::db::entities::enums::{ApplicationStatus, SourceType};
use oxploy_infra::db::services::{core, infra};
use oxploy_infra::server::ServerContext;
use oxploy_jobs::queue::Actor;
use oxploy_notifications::NotificationEvent;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::Serialize;
use tracing::{instrument, warn};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::application::{DeployStart, enqueue_application_deploy_titled};
use crate::state::AppState;

/// How often the server checks every application that has a mode other than
/// `off`.
pub const POLL_INTERVAL: Duration = Duration::from_mins(5);

/// How many applications are checked at once.
const CONCURRENCY: usize = 4;

/// Held by the one check running in this process.
static CHECK_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What one check made of one application.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApplicationUpdateCheck {
    /// The application.
    pub application_id: String,
    /// Its slug.
    pub app_name: String,
    /// The image it runs.
    pub image: String,
    /// `notify` or `redeploy`.
    pub mode: String,
    /// `update_found`, `up_to_date`, `baseline_recorded`, `skipped` or `error`.
    pub status: &'static str,
    /// The digest the registry has for the tag now.
    pub remote_digest: Option<String>,
    /// `redeployed`, `notified` or `none`.
    pub action: &'static str,
    /// The deployment an automatic redeploy was queued under.
    pub deployment_id: Option<String>,
    /// What went wrong, when the status is `error` or a deploy was not queued.
    pub error: Option<String>,
}

/// What one run of the check found.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ImageUpdateReport {
    /// Applications checked.
    pub checked: usize,
    /// Applications whose tag points at a digest they did not know.
    pub updates_found: usize,
    /// Applications a deploy was queued for.
    pub redeployed: usize,
    /// Applications the check could not answer for.
    pub failed: usize,
    /// One entry per application checked.
    pub applications: Vec<ApplicationUpdateCheck>,
}

/// `POST /applications/image-update/run`: check every application that has a
/// mode other than `off` now, and say what became of each.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/image-update/run",
    operation_id = "image_update_run_now",
    tag = "image_update",
    responses((status = OK, body = ImageUpdateReport)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_now(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<ImageUpdateReport>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    Ok(Json(run_check(&state).await?))
}

/// Check every application that asks for it, at most [`CONCURRENCY`] at a
/// time, and wait for the one check running before, if there is one.
#[instrument(skip_all)]
pub async fn run_check(state: &AppState) -> Result<ImageUpdateReport, ApiError> {
    let _one_at_a_time = CHECK_LOCK.lock().await;
    let apps = application::Entity::find()
        .filter(application::Column::SourceType.eq(SourceType::Docker))
        .filter(application::Column::ImageUpdateMode.ne("off"))
        .all(&state.db)
        .await?;
    let checks: Vec<ApplicationUpdateCheck> = stream::iter(apps)
        .map(|app| async move { check_application(state, &app).await })
        .buffer_unordered(CONCURRENCY)
        .collect()
        .await;

    let count = |status: &str| checks.iter().filter(|check| check.status == status).count();
    Ok(ImageUpdateReport {
        checked: checks.len(),
        updates_found: count("update_found"),
        redeployed: checks.iter().filter(|check| check.action == "redeployed").count(),
        failed: count("error"),
        applications: checks,
    })
}

/// Check the server every [`POLL_INTERVAL`]. The first check is one interval
/// after the server starts, so that a server that keeps restarting does not
/// keep asking every registry at once.
pub fn spawn_poller(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(POLL_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            if let Err(e) = run_check(&state).await {
                warn!(error = %describe(&e), "the periodic image update check failed");
            }
        }
    })
}

/// Check one application and do what its mode says about a new digest.
async fn check_application(state: &AppState, app: &application::Model) -> ApplicationUpdateCheck {
    let mut check = ApplicationUpdateCheck {
        application_id: app.application_id.clone(),
        app_name: app.app_name.clone(),
        image: app.docker_image.clone().unwrap_or_default(),
        mode: app.image_update_mode.clone(),
        status: "error",
        remote_digest: None,
        action: "none",
        deployment_id: None,
        error: None,
    };
    let reference = match split_image_reference(&check.image) {
        Ok(ImageReferenceParse::Tagged(reference)) => reference,
        Ok(ImageReferenceParse::Pinned) => {
            check.status = "skipped";
            check.error = Some("the image names a digest, which cannot change".to_owned());
            return check;
        }
        Err(e) => {
            check.error = Some(e.to_string());
            return check;
        }
    };
    let Ok(Some(mode)) =
        oxploy_domain::image_update::parse_image_update_mode(&app.image_update_mode)
    else {
        check.status = "skipped";
        check.error = Some(format!("image_update_mode is not a mode: '{}'", app.image_update_mode));
        return check;
    };

    let client = match registry_client(state, app, &reference).await {
        Ok(client) => client,
        Err(e) => {
            check.error = Some(e);
            return check;
        }
    };
    let remote_digest = match client.tag_digest(&reference.repository, &reference.tag).await {
        Ok(digest) => digest,
        Err(e) => {
            check.error = Some(format!("the registry did not answer: {e}"));
            return check;
        }
    };
    check.remote_digest = Some(remote_digest.clone());

    let local_digest = local_digest(state, app, &reference).await;
    let found = update_found(&remote_digest, app.image_digest.as_deref(), local_digest.as_deref());
    if app.image_digest.as_deref() != Some(remote_digest.as_str()) {
        let mut active: application::ActiveModel = app.clone().into();
        active.image_digest = Set(Some(remote_digest.clone()));
        if let Err(e) = core::update_application(&state.db, active).await {
            check.error = Some(format!("the digest could not be recorded: {e}"));
            return check;
        }
    }
    if !found {
        check.status = if app.image_digest.is_none() { "baseline_recorded" } else { "up_to_date" };
        return check;
    }

    check.status = "update_found";
    oxploy_jobs::notify_event(
        &state.db,
        NotificationEvent::ImageUpdateAvailable,
        oxploy_notifications::image_update_message(
            &app.app_name,
            &check.image,
            &remote_digest,
            mode.redeploys(),
        )
        .service(&app.application_id),
    )
    .await;
    check.action = "notified";
    if !mode.redeploys() {
        return check;
    }
    // A deploy starts whatever it deploys, so an application that is not
    // running is told of and left alone.
    if !matches!(app.application_status, ApplicationStatus::Running | ApplicationStatus::Degraded) {
        check.error =
            Some(format!("not redeployed: the application is {:?}", app.application_status));
        return check;
    }
    let start = DeployStart {
        title: format!("image-update-{}", app.app_name),
        log_path: format!(
            "{}/deployments/{}/log",
            state.config.data_dir.trim_end_matches('/'),
            app.application_id
        ),
        actor: Actor::System,
        mark_running: true,
        rollback_id: None,
    };
    match enqueue_application_deploy_titled(state, app, start).await {
        Ok(enqueued) => {
            check.action = "redeployed";
            check.deployment_id = Some(enqueued.deployment_id);
        }
        Err(e) => check.error = Some(format!("the deploy could not be queued: {}", describe(&e))),
    }
    check
}

/// What an error says on the wire, without the detail a 500 keeps off it.
fn describe(error: &ApiError) -> String {
    match error {
        ApiError::BadRequest(detail)
        | ApiError::NotFound(detail)
        | ApiError::Conflict(detail)
        | ApiError::TooManyRequests(detail)
        | ApiError::Upstream(detail)
        | ApiError::Unavailable(detail) => detail.clone(),
        _ => "an unexpected error".to_owned(),
    }
}

/// A client for the registry the image comes from: the one the application
/// names when it names one, with its credentials, and otherwise the host of
/// the image, anonymously.
async fn registry_client(
    state: &AppState,
    app: &application::Model,
    reference: &ImageReference,
) -> Result<oxploy_providers::registry::RegistryClient, String> {
    let anonymous = oxploy_providers::registry::RegistryClient::new(&reference.registry_url());
    let Some(registry_id) = app.registry_id.as_deref().filter(|id| !id.is_empty()) else {
        return Ok(anonymous);
    };
    let registry = infra::find_registry_by_id(&state.db, registry_id)
        .await
        .map_err(|e| format!("registry {registry_id} could not be read: {e}"))?;
    let Some(registry) = registry else {
        return Ok(anonymous);
    };
    let url = if registry.registry_url.trim().is_empty() {
        reference.registry_url()
    } else {
        registry.registry_url.trim_end_matches('/').to_owned()
    };
    Ok(oxploy_providers::registry::RegistryClient::new_with_credentials(
        &url,
        &registry.username,
        &registry.password,
    ))
}

/// The digest the daemon of the application's server holds the image under:
/// what the application's containers were started from, and so what a deploy
/// would change. `None` when the server cannot be reached or holds no such
/// image.
async fn local_digest(
    state: &AppState,
    app: &application::Model,
    reference: &ImageReference,
) -> Option<String> {
    let ctx = ServerContext::resolve(&state.db, app.server_id.as_deref()).await.ok()?;
    let inspected = ctx.docker().inspect_image(&reference.local_name_with_tag()).await;
    ctx.close().await;
    let digests = inspected.ok()?.repo_digests?;
    local_image_digest(&digests, &reference.local_name).map(str::to_owned)
}
