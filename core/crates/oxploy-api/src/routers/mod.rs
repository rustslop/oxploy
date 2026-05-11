//! API router modules.

#![allow(clippy::needless_pass_by_value)]

pub mod application;
pub mod auth;
pub mod backup;
pub mod certificate;
pub mod compose;
pub mod deployment;
pub mod docker;
pub mod domain;
pub mod environment;
pub mod health;
pub mod monitoring;
pub mod notification;
pub mod organization;
pub mod project;
pub mod registry;
pub mod schedule;
pub mod server;
pub mod settings;
pub mod ssh_key;
pub mod user;

use axum::routing::{get, post};
use axum::Router;
use crate::state::AppState;
use crate::ws;

/// Build the `/api/v1` router with all resource groups.
pub fn build_api_v1(state: &AppState) -> Router<AppState> {
    Router::new()
        // Auth
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/2fa/enroll", post(auth::enroll_2fa))
        .route("/auth/2fa/verify", post(auth::verify_2fa))
        .route("/auth/2fa/challenge", post(auth::challenge_2fa))
        .route("/auth/2fa/disable", post(auth::disable_2fa))
        // Users
        .route("/users/me", get(user::get_current_user))
        .route("/users", get(user::list_users).post(user::create_user))
        .route("/users/{id}", get(user::get_user).patch(user::update_user).delete(user::delete_user))
        // Organizations
        .route("/organizations", post(organization::create_organization))
        .route("/organizations/{id}", get(organization::get_organization).patch(organization::update_organization))
        // Projects
        .route("/projects", get(project::list_projects).post(project::create_project))
        .route("/projects/{id}", get(project::get_project).patch(project::update_project).delete(project::delete_project))
        // Environments
        .route("/projects/{projectId}/environments", get(environment::list_environments).post(environment::create_environment))
        // Servers
        .route("/servers", get(server::list_servers).post(server::create_server))
        .route("/servers/{id}", get(server::get_server).patch(server::update_server).delete(server::delete_server))
        .route("/servers/{id}/test", post(server::test_connection))
        // Applications
        .route("/applications", get(application::list_applications).post(application::create_application))
        .route("/applications/{id}", get(application::get_application).patch(application::update_application).delete(application::delete_application))
        .route("/applications/{id}/deploy", post(application::deploy))
        .route("/applications/{id}/stop", post(application::stop))
        .route("/applications/{id}/start", post(application::start))
        .route("/applications/{id}/redeploy", post(application::redeploy))
        .route("/applications/{id}/reload", post(application::reload))
        .route("/applications/{id}/save-environment", post(application::save_environment))
        // Compose
        .route("/compose", get(compose::list_composes).post(compose::create_compose))
        .route("/compose/{id}", get(compose::get_compose).patch(compose::update_compose).delete(compose::delete_compose))
        .route("/compose/{id}/deploy", post(compose::deploy))
        .route("/compose/{id}/stop", post(compose::stop))
        .route("/compose/{id}/start", post(compose::start))
        // Deployments
        .route("/deployments", get(deployment::list_deployments))
        .route("/deployments/{id}", get(deployment::get_deployment))
        // Docker
        .route("/docker/containers", get(docker::list_containers))
        .route("/docker/container/{id}", get(docker::inspect_container))
        // Domains
        .route("/domains", get(domain::list_domains))
        .route("/domains/{id}", get(domain::get_domain).delete(domain::delete_domain))
        // Certificates
        .route("/certificates", get(certificate::list_certificates))
        .route("/certificates/{id}", get(certificate::get_certificate).delete(certificate::delete_certificate))
        // Registry
        .route("/registry", get(registry::list_registries).post(registry::create_registry))
        .route("/registry/{id}", get(registry::get_registry).delete(registry::delete_registry))
        // SSH Keys
        .route("/ssh-keys", get(ssh_key::list_ssh_keys))
        .route("/ssh-keys/{id}", get(ssh_key::get_ssh_key).delete(ssh_key::delete_ssh_key))
        // Notifications
        .route("/notifications", get(notification::list_notifications).post(notification::create_notification))
        .route("/notifications/{id}", get(notification::get_notification).patch(notification::update_notification).delete(notification::delete_notification))
        .route("/notifications/{id}/test", post(notification::test_notification))
        // Backups
        .route("/backups", get(backup::list_backups).post(backup::create_backup))
        .route("/backups/{id}", get(backup::get_backup).delete(backup::delete_backup))
        // Schedules
        .route("/schedules", get(schedule::list_schedules).post(schedule::create_schedule))
        .route("/schedules/{id}", get(schedule::get_schedule).patch(schedule::update_schedule).delete(schedule::delete_schedule))
        // Settings
        .route("/settings", get(settings::get_settings).patch(settings::update_settings))
        // Monitoring
        .route("/monitoring/host", get(monitoring::host_stats))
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
