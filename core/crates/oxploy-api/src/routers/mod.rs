//! API router modules.

pub mod application;
pub mod auth;
pub mod backup;
pub mod compose;
pub mod docker;
pub mod health;
pub mod notification;
pub mod project;
pub mod schedule;
pub mod server;
pub mod settings;
pub mod user;

use axum::routing::{get, post};
use axum::Router;
use crate::state::AppState;
use crate::ws;

/// Build the `/api/v1` router with all resource groups.
pub fn build_api_v1(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/2fa/enroll", post(auth::enroll_2fa))
        .route("/auth/2fa/verify", post(auth::verify_2fa))
        .route("/auth/2fa/challenge", post(auth::challenge_2fa))
        .route("/auth/2fa/disable", post(auth::disable_2fa))
        .route("/user/me", get(user::get_current_user))
        .route("/user", get(user::list_users).post(user::create_user))
        .route("/user/{id}", get(user::get_user).patch(user::update_user).delete(user::delete_user))
        .route("/project", get(project::list_projects).post(project::create_project))
        .route("/project/{id}", get(project::get_project).patch(project::update_project).delete(project::delete_project))
        .route("/server", get(server::list_servers).post(server::create_server))
        .route("/server/{id}", get(server::get_server).patch(server::update_server).delete(server::delete_server))
        .route("/server/{id}/test", post(server::test_connection))
        .route("/application", get(application::list_applications).post(application::create_application))
        .route("/application/{id}", get(application::get_application).patch(application::update_application).delete(application::delete_application))
        .route("/application/{id}/deploy", post(application::deploy))
        .route("/application/{id}/stop", post(application::stop))
        .route("/application/{id}/start", post(application::start))
        .route("/application/{id}/redeploy", post(application::redeploy))
        .route("/application/{id}/reload", post(application::reload))
        .route("/application/{id}/save-environment", post(application::save_environment))
        .route("/compose", get(compose::list_composes).post(compose::create_compose))
        .route("/compose/{id}", get(compose::get_compose).patch(compose::update_compose).delete(compose::delete_compose))
        .route("/compose/{id}/deploy", post(compose::deploy))
        .route("/compose/{id}/stop", post(compose::stop))
        .route("/compose/{id}/start", post(compose::start))
        .route("/docker/containers", get(docker::list_containers))
        .route("/docker/container/{id}", get(docker::inspect_container))
        .route("/notification", get(notification::list_notifications).post(notification::create_notification))
        .route("/notification/{id}", get(notification::get_notification).patch(notification::update_notification).delete(notification::delete_notification))
        .route("/notification/{id}/test", post(notification::test_notification))
        .route("/backup", get(backup::list_backups).post(backup::create_backup))
        .route("/backup/{id}", get(backup::get_backup).delete(backup::delete_backup))
        .route("/schedule", get(schedule::list_schedules).post(schedule::create_schedule))
        .route("/schedule/{id}", get(schedule::get_schedule).patch(schedule::update_schedule).delete(schedule::delete_schedule))
        .route("/settings", get(settings::get_settings).patch(settings::update_settings))
        .with_state(state.clone())
}

/// Build the WebSocket router.
pub fn build_ws_router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/ws/listen-deployment/{id}", get(ws::deployment_logs_ws))
        .route("/ws/docker-container-logs/{id}", get(ws::container_logs_ws))
        .route("/ws/docker-container-terminal/{id}", get(ws::container_terminal_ws))
        .route("/ws/listen-docker-stats-monitoring/{id}", get(ws::container_stats_ws))
        .with_state(state)
}
