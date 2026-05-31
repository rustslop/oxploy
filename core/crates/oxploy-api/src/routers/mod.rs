//! API router modules.

#![allow(clippy::needless_pass_by_value)]

pub mod admin;
pub mod ai;
pub mod api_key;
pub mod application;
pub mod audit_log;
pub mod auth;
pub mod backup;
#[cfg(feature = "cloud")]
pub mod billing;
pub mod bitbucket;
pub mod certificate;
pub mod cluster;
pub mod compose;
pub mod custom_role;
pub mod deployment;
pub mod destination;
pub mod docker;
pub mod domain;
pub mod environment;
pub mod git_provider;
pub mod gitea;
pub mod github;
pub mod gitlab;
pub mod health;
pub mod libsql;
pub mod mariadb;
pub mod mongo;
pub mod monitoring;
pub mod mount;
pub mod mysql;
pub mod network;
pub mod notification;
pub mod organization;
pub mod patch;
pub mod port;
pub mod postgres;
pub mod preview_deployment;
pub mod project;
pub mod redirects;
pub mod redis;
pub mod registry;
pub mod rollbacks;
pub mod schedule;
pub mod security;
pub mod server;
pub mod settings;
pub mod ssh_key;
pub mod swarm;
pub mod swarm_resources;
pub mod tag;
pub mod templates;
pub mod tools;
pub mod user;
pub mod volume_backups;

#[cfg(feature = "cloud")]
pub mod license;
#[cfg(feature = "cloud")]
pub mod sso;
#[cfg(feature = "cloud")]
pub mod whitelabel;

use crate::state::AppState;
use crate::ws;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, patch, post, put};

/// Build the `/api/v1` router with all resource groups.
pub fn build_api_v1(state: &AppState) -> Router<AppState> {
    build_api_v1_inner(state, true)
}

/// Build the `/api/v1` router without rate limiting (for unit tests).
pub fn build_api_v1_no_rate_limit(state: &AppState) -> Router<AppState> {
    build_api_v1_inner(state, false)
}

fn build_api_v1_inner(state: &AppState, rate_limit: bool) -> Router<AppState> {
    let auth_routes = Router::new()
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/forgot-password", post(auth::forgot_password))
        .route("/auth/reset-password", post(auth::reset_password))
        .route("/auth/send-verification", post(auth::send_verification))
        .route("/auth/verify-email", post(auth::verify_email))
        .route("/auth/2fa/enroll", post(auth::enroll_2fa))
        .route("/auth/2fa/verify", post(auth::verify_2fa))
        .route("/auth/2fa/challenge", post(auth::challenge_2fa))
        .route("/auth/2fa/disable", post(auth::disable_2fa))
        .route("/auth/2fa/backup-codes", post(auth::generate_backup_codes));

    let auth_routes = if rate_limit {
        // Rate-limit auth endpoints: 5 requests per second burst, replenish 1 per 2 s.
        // Uses `SmartIpKeyExtractor` so it works behind Traefik (reads
        // x-forwarded-for / x-real-ip headers before falling back to peer IP).
        #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
        let auth_governor_conf = std::sync::Arc::new(
            tower_governor::governor::GovernorConfigBuilder::default()
                .per_second(2)
                .burst_size(5)
                .key_extractor(tower_governor::key_extractor::SmartIpKeyExtractor)
                .finish()
                .expect("auth rate-limit config"),
        );
        auth_routes.layer(tower_governor::GovernorLayer::new(auth_governor_conf))
    } else {
        auth_routes
    };

    Router::new()
        // Health (public, no auth)
        .merge(health::router())
        // Auth (rate-limited)
        .merge(auth_routes)
        // Users
        .route("/users/me", get(user::get_current_user))
        .route("/users/me/permissions", get(user::get_permissions))
        .route("/users/profile", patch(user::update_profile))
        .route("/users/change-password", post(user::change_password))
        .route("/users", get(user::list_users).post(user::create_user))
        .route(
            "/users/{id}",
            get(user::get_user).patch(user::update_user).delete(user::delete_user),
        )
        .route("/users/invite", post(user::invite_user))
        .route("/users/invitations", get(user::list_invitations))
        .route("/users/{id}/metrics-token", get(user::get_metrics_token))
        .route("/users/{id}/permissions", post(user::assign_permissions))
        .route("/users/session", get(user::get_session))
        .route("/users/root-access", get(user::have_root_access))
        .route("/users/{id}/backups", get(user::get_user_backups))
        .route("/users/{id}/container-metrics", get(user::get_container_metrics))
        .route("/users/{id}/token", post(user::generate_token))
        .route("/users/{id}/api-keys", get(user::list_api_keys).post(user::create_api_key))
        .route("/users/{id}/api-keys/{key_id}", delete(user::delete_api_key))
        .route("/users/{id}/organizations", get(user::check_user_organizations))
        .route("/users/{id}/bookmarked-templates", get(user::get_bookmarked_templates))
        .route("/users/{id}/bookmark-template", post(user::toggle_template_bookmark))
        .route("/users/with-credentials", post(user::create_user_with_credentials))
        .route("/users/by-token", post(user::get_user_by_token))
        .route("/users/server-metrics", get(user::get_server_metrics))
        .route("/users/send-invitation", post(user::send_invitation))
        // Organizations
        .route(
            "/organizations",
            get(organization::list_organizations).post(organization::create_organization),
        )
        .route(
            "/organizations/{id}",
            get(organization::get_organization)
                .patch(organization::update_organization)
                .delete(organization::delete_organization),
        )
        .route("/organizations/{id}/default", put(organization::set_default_organization))
        .route("/organizations/{id}/invite", post(organization::invite_member))
        .route("/organizations/{id}/invitations", get(organization::list_invitations))
        .route("/organizations/{id}/invitations/{inv_id}", delete(organization::remove_invitation))
        .route("/organizations/{id}/members/{member_id}/role", patch(organization::update_member_role))
        .route("/organizations/active", get(organization::get_active_organization))
        // Projects
        .route("/projects", get(project::list_projects).post(project::create_project))
        .route(
            "/projects/{id}",
            get(project::get_project)
                .patch(project::update_project)
                .delete(project::delete_project),
        )
        .route("/projects/{id}/duplicate", post(project::duplicate_project))
        .route("/projects/search", get(project::search_projects))
        .route("/projects/home-stats", get(project::home_stats))
        .route("/projects/for-permissions", get(project::all_for_permissions))
        // Environments
        .route(
            "/projects/{projectId}/environments",
            get(environment::list_environments).post(environment::create_environment),
        )
        .route("/environments/{id}/duplicate", post(environment::duplicate_environment))
        .route("/environments/{id}", get(environment::get_environment).patch(environment::update_environment).delete(environment::remove_environment))
        .route("/environments/search", get(environment::search_environments))
        // Servers
        .route("/servers", get(server::list_servers).post(server::create_server))
        .route("/servers/count", get(server::count))
        .route(
            "/servers/{id}",
            get(server::get_server).patch(server::update_server).delete(server::delete_server),
        )
        .route("/servers/{id}/test", post(server::test_connection))
        .route("/servers/{id}/validate", post(server::validate))
        .route("/servers/{id}/metrics", get(server::get_server_metrics))
        .route("/servers/{id}/time", get(server::get_server_time))
        .route("/servers/{id}/default-command", get(server::get_default_command))
        .route("/servers/{id}/ssh-key", get(server::with_ssh_key))
        .route("/servers/{id}/setup", post(server::setup))
        .route("/servers/{id}/setup-with-logs", post(server::setup_with_logs))
        .route("/servers/{id}/setup-monitoring", post(server::setup_monitoring))
        .route("/servers/{id}/security", get(server::security))
        .route("/servers/public-ip", get(server::public_ip))
        .route("/servers/{id}/build", post(server::build_servers))
        .route("/servers/{id}/setup-server", post(server::setup_server))
        .route("/servers/{id}/prerequisites", get(server::check_server_prerequisites))
        .route("/servers/for-permissions", get(server::all_for_permissions))
        // Applications
        .route(
            "/applications",
            get(application::list_applications).post(application::create_application),
        )
        .route("/applications/search", get(application::search))
        .route(
            "/applications/{id}",
            get(application::get_application)
                .patch(application::update_application)
                .delete(application::delete_application),
        )
        .route("/applications/{id}/deploy", post(application::deploy))
        .route("/applications/{id}/stop", post(application::stop))
        .route("/applications/{id}/start", post(application::start))
        .route("/applications/{id}/redeploy", post(application::redeploy))
        .route("/applications/{id}/reload", post(application::reload))
        .route("/applications/{id}/save-environment", post(application::save_environment))
        .route("/applications/{id}/save-build-type", post(application::save_build_type))
        .route("/applications/{id}/save-github-provider", post(application::save_github_provider))
        .route("/applications/{id}/save-gitlab-provider", post(application::save_gitlab_provider))
        .route(
            "/applications/{id}/save-bitbucket-provider",
            post(application::save_bitbucket_provider),
        )
        .route("/applications/{id}/save-gitea-provider", post(application::save_gitea_provider))
        .route("/applications/{id}/save-docker-provider", post(application::save_docker_provider))
        .route("/applications/{id}/save-git-provider", post(application::save_git_provider))
        .route(
            "/applications/{id}/disconnect-git-provider",
            post(application::disconnect_git_provider),
        )
        .route("/applications/{id}/mark-running", post(application::mark_running))
        .route("/applications/{id}/cancel-deployment", post(application::cancel_deployment))
        .route("/applications/{id}/clean-queues", post(application::clean_queues))
        .route("/applications/{id}/clear-deployments", post(application::clear_deployments))
        .route("/applications/{id}/kill-build", post(application::kill_build))
        .route("/applications/{id}/refresh-token", post(application::refresh_token))
        .route(
            "/applications/{id}/traefik-config",
            get(application::read_traefik_config).put(application::update_traefik_config),
        )
        .route("/applications/{id}/monitoring", get(application::read_app_monitoring))
        .route("/applications/{id}/drop-deployment", post(application::drop_deployment))
        .route("/applications/{id}/logs", get(application::read_logs))
        .route("/applications/{id}/move", post(application::move_application))
        .route("/applications/{id}/preview-deploy", post(preview_deployment::preview_deploy))
        .route(
            "/applications/{id}/preview-deploy/{preview_id}",
            delete(preview_deployment::destroy_preview_deploy),
        )
        // Compose
        .route("/compose", get(compose::list_composes).post(compose::create_compose))
        .route("/compose/search", get(compose::search))
        .route(
            "/compose/{id}",
            get(compose::get_compose)
                .patch(compose::update_compose)
                .delete(compose::delete_compose),
        )
        .route("/compose/{id}/deploy", post(compose::deploy))
        .route("/compose/{id}/stop", post(compose::stop))
        .route("/compose/{id}/start", post(compose::start))
        .route("/compose/{id}/redeploy", post(compose::redeploy))
        .route("/compose/{id}/cancel-deployment", post(compose::cancel_deployment))
        .route("/compose/{id}/clean-queues", post(compose::clean_queues))
        .route("/compose/{id}/clear-deployments", post(compose::clear_deployments))
        .route("/compose/{id}/kill-build", post(compose::kill_build))
        .route("/compose/{id}/refresh-token", post(compose::refresh_token))
        .route("/compose/{id}/disconnect-git-provider", post(compose::disconnect_git_provider))
        .route("/compose/{id}/logs", get(compose::read_logs))
        .route("/compose/{id}/move", post(compose::move_compose))
        .route("/compose/{id}/load-services", get(compose::load_services))
        .route("/compose/{id}/load-mounts", get(compose::load_mounts_by_service))
        .route("/compose/{id}/fetch-source-type", get(compose::fetch_source_type))
        .route("/compose/{id}/converted-compose", get(compose::get_converted_compose))
        .route("/compose/{id}/randomize", post(compose::randomize_compose))
        .route("/compose/{id}/isolated-deployment", post(compose::isolated_deployment))
        .route("/compose/{id}/default-command", get(compose::get_default_command))
        .route("/compose/{id}/save-environment", post(compose::save_environment))
        .route("/compose/templates", get(compose::templates))
        .route("/compose/templates/tags", get(compose::get_tags))
        .route("/compose/templates/process", post(compose::process_template))
        .route("/compose/templates/preview", post(compose::preview_template))
        .route("/compose/templates/deploy", post(compose::deploy_template))
        .route("/compose/import", post(compose::import_compose))
        // Deployments
        .route("/deployments", get(deployment::list_deployments))
        .route("/deployments/centralized", get(deployment::list_centralized))
        .route("/deployments/type/{type}", get(deployment::list_by_type))
        .route("/deployments/queue", get(deployment::queue_list))
        .route("/deployments/application/{id}", get(deployment::list_by_application))
        .route("/deployments/compose/{id}", get(deployment::list_by_compose))
        .route("/deployments/server/{id}", get(deployment::list_by_server))
        .route(
            "/deployments/{id}",
            get(deployment::get_deployment).delete(deployment::remove_deployment),
        )
        .route("/deployments/{id}/kill", post(deployment::kill_process))
        .route("/deployments/{id}/logs", get(deployment::read_logs))
        // Docker
        .route("/docker/containers", get(docker::list_containers))
        .route("/docker/container/{id}", get(docker::inspect_container))
        .route("/docker/containers/{id}", get(docker::get_config).delete(docker::remove_container))
        .route("/docker/containers/{id}/start", post(docker::start_container))
        .route("/docker/containers/{id}/stop", post(docker::stop_container))
        .route("/docker/containers/{id}/restart", post(docker::restart_container))
        .route("/docker/containers/{id}/kill", post(docker::kill_container))
        .route("/docker/images", get(docker::list_images))
        .route("/docker/networks", get(docker::list_networks))
        .route("/docker/volumes", get(docker::list_volumes))
        .route("/docker/containers/by-app-name", get(docker::get_containers_by_app_name))
        .route("/docker/containers/by-app-label", get(docker::get_containers_by_app_label))
        .route("/docker/containers/stack/{app_name}", get(docker::get_stack_containers))
        .route("/docker/containers/service/{app_name}", get(docker::get_service_containers))
        // Domains
        .route("/domains", get(domain::list_domains).post(domain::create_domain))
        .route("/domains/detect-cdn", get(domain::detect_cdn_provider))
        .route(
            "/domains/{id}",
            get(domain::get_domain).patch(domain::update_domain).delete(domain::delete_domain),
        )
        .route("/domains/generate", get(domain::generate_domain))
        .route("/domains/traefik-me", get(domain::can_generate_traefik_me_domains))
        .route("/domains/validate", get(domain::validate_domain))
        // Certificates
        .route(
            "/certificates",
            get(certificate::list_certificates).post(certificate::create_certificate),
        )
        .route(
            "/certificates/{id}",
            get(certificate::get_certificate)
                .patch(certificate::update_certificate)
                .delete(certificate::delete_certificate),
        )
        // Registry
        .route("/registry", get(registry::list_registries).post(registry::create_registry))
        .route(
            "/registry/{id}",
            get(registry::get_registry)
                .patch(registry::update_registry)
                .delete(registry::delete_registry),
        )
        .route("/registry/{id}/test", post(registry::test_registry))
        .route("/registry/{id}/test-by-id", post(registry::test_registry_by_id))
        // SSH Keys
        .route("/ssh-keys", get(ssh_key::list_ssh_keys).post(ssh_key::create_ssh_key))
        .route("/ssh-keys/{id}", get(ssh_key::get_ssh_key).delete(ssh_key::delete_ssh_key))
        .route("/ssh-keys/{id}/update", patch(ssh_key::update_ssh_key))
        .route("/ssh-keys/generate", post(ssh_key::generate_ssh_key))
        .route("/ssh-keys/for-apps", get(ssh_key::all_for_apps))
        // API Keys
        .route("/api-keys", get(api_key::list_api_keys).post(api_key::create_api_key))
        .route(
            "/api-keys/{id}",
            get(api_key::get_api_key)
                .patch(api_key::update_api_key)
                .delete(api_key::delete_api_key),
        )
        .route("/api-keys/{id}/revoke", post(api_key::revoke_api_key))
        // Notifications
        .route(
            "/notifications",
            get(notification::list_notifications).post(notification::create_notification),
        )
        .route("/notifications/channels", get(notification::list_channels))
        .route("/notifications/events", get(notification::list_events))
        .route(
            "/notifications/{id}",
            get(notification::get_notification)
                .patch(notification::update_notification)
                .delete(notification::delete_notification),
        )
        .route("/notifications/{id}/test", post(notification::test_notification))
        // Per-channel notification CRUD
        .route("/notifications/slack", post(notification::create_slack))
        .route("/notifications/slack/{id}", patch(notification::update_slack))
        .route("/notifications/slack/test", post(notification::test_slack))
        .route("/notifications/discord", post(notification::create_discord))
        .route("/notifications/discord/{id}", patch(notification::update_discord))
        .route("/notifications/discord/test", post(notification::test_discord))
        .route("/notifications/telegram", post(notification::create_telegram))
        .route("/notifications/telegram/{id}", patch(notification::update_telegram))
        .route("/notifications/telegram/test", post(notification::test_telegram))
        .route("/notifications/email", post(notification::create_email))
        .route("/notifications/email/{id}", patch(notification::update_email))
        .route("/notifications/email/test", post(notification::test_email))
        .route("/notifications/resend", post(notification::create_resend))
        .route("/notifications/resend/{id}", patch(notification::update_resend))
        .route("/notifications/resend/test", post(notification::test_resend))
        .route("/notifications/gotify", post(notification::create_gotify))
        .route("/notifications/gotify/{id}", patch(notification::update_gotify))
        .route("/notifications/gotify/test", post(notification::test_gotify))
        .route("/notifications/ntfy", post(notification::create_ntfy))
        .route("/notifications/ntfy/{id}", patch(notification::update_ntfy))
        .route("/notifications/ntfy/test", post(notification::test_ntfy))
        .route("/notifications/mattermost", post(notification::create_mattermost))
        .route("/notifications/mattermost/{id}", patch(notification::update_mattermost))
        .route("/notifications/mattermost/test", post(notification::test_mattermost))
        .route("/notifications/pushover", post(notification::create_pushover))
        .route("/notifications/pushover/{id}", patch(notification::update_pushover))
        .route("/notifications/pushover/test", post(notification::test_pushover))
        .route("/notifications/custom", post(notification::create_custom))
        .route("/notifications/custom/{id}", patch(notification::update_custom))
        .route("/notifications/custom/test", post(notification::test_custom))
        .route("/notifications/lark", post(notification::create_lark))
        .route("/notifications/lark/{id}", patch(notification::update_lark))
        .route("/notifications/lark/test", post(notification::test_lark))
        .route("/notifications/teams", post(notification::create_teams))
        .route("/notifications/teams/{id}", patch(notification::update_teams))
        .route("/notifications/teams/test", post(notification::test_teams))
        .route("/notifications/receive", post(notification::receive_notification))
        .route("/notifications/email-providers", get(notification::get_email_providers))
        // Backups
        .route("/backups", get(backup::list_backups).post(backup::create_backup))
        .route("/backups/{id}", get(backup::get_backup).patch(backup::update_backup).delete(backup::delete_backup))
        .route("/backups/{id}/restore", post(backup::restore_backup))
        .route("/backups/{id}/restore-with-logs", post(backup::restore_with_logs))
        .route("/backups/{id}/files", get(backup::list_backup_files))
        .route("/backups/{id}/manual/postgres", post(backup::manual_backup_postgres))
        .route("/backups/{id}/manual/mysql", post(backup::manual_backup_mysql))
        .route("/backups/{id}/manual/mariadb", post(backup::manual_backup_mariadb))
        .route("/backups/{id}/manual/mongo", post(backup::manual_backup_mongo))
        .route("/backups/{id}/manual/libsql", post(backup::manual_backup_libsql))
        .route("/backups/{id}/manual/compose", post(backup::manual_backup_compose))
        .route("/backups/{id}/manual/webserver", post(backup::manual_backup_webserver))
        .route("/backups/{id}/restore/compose", post(backup::restore_compose_volume))
        .route("/backups/{id}/restore/webserver", post(backup::restore_webserver))
        // Schedules
        .route("/schedules", get(schedule::list_schedules).post(schedule::create_schedule))
        .route(
            "/schedules/{id}",
            get(schedule::get_schedule)
                .patch(schedule::update_schedule)
                .delete(schedule::delete_schedule),
        )
        .route("/schedules/{id}/run", post(schedule::run_schedule_manually))
        // Settings
        .route("/settings", get(settings::get_settings).patch(settings::update_settings))
        .route("/settings/enterprise", get(settings::get_enterprise_status))
        .route("/settings/build-types", get(settings::list_build_types))
        .route("/settings/reload-server", post(settings::reload_server))
        .route("/settings/clean-unused-images", post(settings::clean_unused_images))
        .route("/settings/clean-unused-volumes", post(settings::clean_unused_volumes))
        .route("/settings/clean-stopped-containers", post(settings::clean_stopped_containers))
        .route("/settings/clean-docker-builder", post(settings::clean_docker_builder))
        .route("/settings/clean-docker-prune", post(settings::clean_docker_prune))
        .route("/settings/clean-all", post(settings::clean_all))
        .route("/settings/clean-monitoring", post(settings::clean_monitoring))
        .route("/settings/clean-deployment-queue", post(settings::clean_all_deployment_queue))
        .route("/settings/docker-disk-usage", get(settings::get_docker_disk_usage))
        .route("/settings/update-docker-cleanup", post(settings::update_docker_cleanup))
        .route("/settings/save-ssh-key", post(settings::save_ssh_private_key))
        .route("/settings/clean-ssh-key", post(settings::clean_ssh_private_key))
        .route("/settings/assign-domain", post(settings::assign_domain_server))
        .route("/settings/server-ip", get(settings::get_server_ip).post(settings::update_server_ip))
        .route("/settings/reload-traefik", post(settings::reload_traefik))
        .route("/settings/toggle-dashboard", post(settings::toggle_dashboard))
        .route(
            "/settings/traefik-config",
            get(settings::read_traefik_config).post(settings::update_traefik_config),
        )
        .route(
            "/settings/webserver-traefik-config",
            get(settings::read_webserver_traefik_config)
                .post(settings::update_webserver_traefik_config),
        )
        .route(
            "/settings/middleware-traefik-config",
            get(settings::read_middleware_traefik_config)
                .post(settings::update_middleware_traefik_config),
        )
        .route(
            "/settings/traefik-env",
            get(settings::read_traefik_env).post(settings::write_traefik_env),
        )
        .route(
            "/settings/traefik-dashboard-port",
            get(settings::have_traefik_dashboard_port_enabled),
        )
        .route(
            "/settings/traefik-file",
            get(settings::read_traefik_file).post(settings::update_traefik_file),
        )
        .route("/settings/traefik-directories", get(settings::read_directories))
        .route(
            "/settings/traefik-ports",
            get(settings::get_traefik_ports).post(settings::update_traefik_ports),
        )
        .route("/settings/version", get(settings::get_dokploy_version))
        .route("/settings/update-data", post(settings::get_update_data))
        .route("/settings/update-server", post(settings::update_server))
        .route("/settings/health", get(settings::health_check))
        .route("/settings/infrastructure-health", get(settings::check_infrastructure_health))
        .route("/settings/gpu/setup", post(settings::setup_gpu))
        .route("/settings/gpu/status", get(settings::check_gpu_status))
        .route("/settings/cloud", get(settings::is_cloud))
        .route("/settings/requests/active", get(settings::have_activate_requests))
        .route("/settings/requests/toggle", post(settings::toggle_requests))
        .route("/settings/stats-logs", get(settings::read_stats_logs))
        .route("/settings/stats", get(settings::read_stats))
        .route(
            "/settings/log-cleanup",
            get(settings::get_log_cleanup_status).post(settings::update_log_cleanup),
        )
        .route("/settings/openapi", get(settings::get_open_api_document))
        .route("/settings/clean-redis", post(settings::clean_redis))
        .route("/settings/reload-redis", post(settings::reload_redis))
        .route("/settings/is-user-subscribed", get(settings::is_user_subscribed))
        .route("/settings/cloud-ips", get(settings::get_dokploy_cloud_ips))
        .route("/settings/release-tag", get(settings::get_release_tag))
        // License management (non-cloud)
        .route("/settings/license/validate", post(settings::validate_license))
        .route("/settings/license/valid", get(settings::have_valid_license))
        // Whitelabeling (non-cloud)
        .route("/settings/whitelabeling/reset", post(settings::reset_whitelabel))
        .route("/settings/whitelabeling/public", get(settings::get_public_whitelabel))
        // Git provider sharing
        .route("/settings/git-providers/{id}/toggle-share", post(settings::toggle_share))
        .route("/settings/git-providers/permissions", get(settings::all_for_permissions))
        // Cluster manager
        .route("/cluster/add-manager", post(settings::add_manager))
        // Monitoring
        .route("/monitoring/host", get(monitoring::host_stats))
        .route("/monitoring/alert-thresholds", get(monitoring::get_alert_thresholds).put(monitoring::update_alert_thresholds))
        .route("/monitoring/test-alert", post(monitoring::test_alert))
        .route("/monitoring/access-logs", get(monitoring::get_access_logs))
        .route("/monitoring/access-logs/summary", get(monitoring::get_access_logs_summary))
        // Admin
        .route("/admin/setup", post(admin::admin_setup))
        // AI
        .route("/ai", get(ai::list_ai).post(ai::create_ai))
        .route("/ai/{id}", get(ai::get_ai).patch(ai::update_ai).delete(ai::delete_ai))
        .route("/ai/providers", get(ai::list_ai_providers))
        .route("/ai/models", get(ai::list_ai_models))
        .route("/ai/test-connection", post(ai::test_ai_connection))
        .route("/ai/analyze-logs", post(ai::analyze_logs))
        .route("/ai/suggest", post(ai::suggest))
        .route("/ai/{id}/deploy", post(ai::deploy_ai))
        .route("/ai/enabled-providers", get(ai::get_enabled_providers))
        // Cluster
        .route("/cluster/status", get(cluster::cluster_status))
        .route("/cluster/join", post(cluster::join_cluster))
        .route("/cluster/leave", post(cluster::leave_cluster))
        .route("/cluster/nodes", get(cluster::list_nodes))
        .route("/cluster/worker-join-token", get(cluster::get_worker_join_token))
        .route("/cluster/manager-join-token", get(cluster::get_manager_join_token))
        .route("/cluster/nodes/{nodeId}/drain", post(cluster::drain_node))
        .route("/cluster/nodes/{nodeId}/activate", post(cluster::activate_node))
        .route("/cluster/nodes/{nodeId}/pause", post(cluster::pause_node))
        .route("/cluster/nodes/{nodeId}/remove", delete(cluster::remove_node))
        .route("/cluster/nodes/{nodeId}/force-remove", delete(cluster::force_remove_node))
        .route("/cluster/nodes/{nodeId}/promote", post(cluster::promote_node))
        .route("/cluster/nodes/{nodeId}/demote", post(cluster::demote_node))
        .route("/cluster/nodes/{nodeId}/labels", get(cluster::get_node_labels).put(cluster::set_node_labels))
        .route("/cluster/nodes/{nodeId}/labels/{key}", post(cluster::add_node_label).delete(cluster::remove_node_label))
        // Swarm
        .route("/swarm/services", get(swarm::list_swarm_services))
        .route("/swarm/nodes", get(swarm::list_swarm_nodes))
        .route("/swarm/deploy", post(swarm::deploy_swarm_service))
        .route("/swarm/nodes/{id}", get(swarm::get_swarm_node))
        .route("/swarm/nodes/{id}/apps", get(swarm::get_node_apps))
        .route("/swarm/services/{name}/containers", get(swarm::get_service_containers))
        .route(
            "/swarm/services/{name}",
            get(swarm::inspect_service).delete(swarm::delete_service),
        )
        .route("/swarm/services/{name}/scale", post(swarm::scale_service))
        .route("/swarm/services/{name}/start", post(swarm::start_service))
        .route("/swarm/services/{name}/stop", post(swarm::stop_service))
        .route("/swarm/services/{name}/tasks", get(swarm::list_service_tasks))
        .route("/swarm/services/{name}/health", get(swarm::service_health))
        .route("/swarm/tasks", get(swarm::list_tasks))
        .route("/swarm/tasks/{id}", get(swarm::inspect_task))
        .route("/swarm/app-infos", get(swarm::get_app_infos))
        .route("/swarm/{service}/stats", get(swarm::get_container_stats))
        // Swarm secrets
        .route("/swarm/secrets", get(swarm_resources::list_secrets).post(swarm_resources::create_secret))
        .route(
            "/swarm/secrets/{id}",
            get(swarm_resources::inspect_secret)
                .delete(swarm_resources::delete_secret)
                .patch(swarm_resources::update_secret),
        )
        // Swarm configs
        .route("/swarm/configs", get(swarm_resources::list_configs).post(swarm_resources::create_config))
        .route(
            "/swarm/configs/{id}",
            get(swarm_resources::inspect_config)
                .delete(swarm_resources::delete_config)
                .patch(swarm_resources::update_config),
        )
        // Network management
        .route("/networks", get(network::list_networks).post(network::create_network))
        .route("/networks/prune", post(network::prune_networks))
        .route(
            "/networks/{name}",
            get(network::inspect_network).delete(network::remove_network),
        )
        .route("/networks/{name}/connect", post(network::connect_network))
        .route("/networks/{name}/disconnect", post(network::disconnect_network))
        // Tags
        .route("/tags", get(tag::list_tags).post(tag::create_tag))
        .route("/tags/{id}", get(tag::get_tag).patch(tag::update_tag).delete(tag::delete_tag))
        .route("/tags/{id}/assign", post(tag::assign_tag))
        .route("/tags/{id}/unassign", post(tag::unassign_tag))
        .route("/tags/bulk-assign", post(tag::bulk_assign_tags))
        // Git Providers
        .route(
            "/git-providers",
            get(git_provider::list_git_providers).post(git_provider::create_git_provider),
        )
        .route(
            "/git-providers/{id}",
            get(git_provider::get_git_provider).delete(git_provider::delete_git_provider),
        )
        // GitHub
        .route("/github/installations", get(github::list_github_installations))
        .route("/github/providers", get(github::list_providers))
        .route("/github/branches", get(github::list_github_branches))
        .route("/github/{id}", patch(github::update_provider))
        .route("/github/webhook", post(github::github_webhook))
        .route("/github/oauth/callback", post(github::github_oauth_callback))
        .route("/github/refresh-token", post(github::refresh_github_token))
        .route("/github/test-connection", post(github::test_github_connection))
        // GitLab
        .route("/gitlab", post(gitlab::create_provider))
        .route("/gitlab/providers", get(gitlab::list_providers))
        .route("/gitlab/repositories", get(gitlab::list_repositories))
        .route("/gitlab/{id}/branches", get(gitlab::list_branches))
        .route("/gitlab/access-token", post(gitlab::get_access_token))
        .route("/gitlab/refresh-token", post(gitlab::refresh_token))
        .route("/gitlab/webhook", post(gitlab::gitlab_webhook))
        .route("/gitlab/test-connection", post(gitlab::test_gitlab_connection))
        // Bitbucket
        .route("/bitbucket", post(bitbucket::create_provider))
        .route("/bitbucket/providers", get(bitbucket::list_providers))
        .route("/bitbucket/{id}", patch(bitbucket::update_provider))
        .route("/bitbucket/repositories", get(bitbucket::list_repositories))
        .route("/bitbucket/{id}/branches", get(bitbucket::list_branches))
        .route("/bitbucket/oauth/callback", post(bitbucket::get_access_token))
        .route("/bitbucket/access-token", post(bitbucket::get_access_token))
        .route("/bitbucket/refresh-token", post(bitbucket::refresh_token))
        .route("/bitbucket/webhook", post(bitbucket::bitbucket_webhook))
        .route("/bitbucket/test-connection", post(bitbucket::test_bitbucket_connection))
        // Gitea
        .route("/gitea", post(gitea::create_provider))
        .route("/gitea/providers", get(gitea::list_providers))
        .route("/gitea/{id}", patch(gitea::update_provider))
        .route("/gitea/url", get(gitea::get_gitea_url))
        .route("/gitea/repositories", get(gitea::list_repositories))
        .route("/gitea/{id}/branches", get(gitea::list_branches))
        .route("/gitea/oauth/callback", post(gitea::get_access_token))
        .route("/gitea/access-token", post(gitea::get_access_token))
        .route("/gitea/refresh-token", post(gitea::refresh_token))
        .route("/gitea/webhook", post(gitea::gitea_webhook))
        // Destinations
        .route(
            "/destinations",
            get(destination::list_destinations).post(destination::create_destination),
        )
        .route(
            "/destinations/{id}",
            get(destination::get_destination).patch(destination::update_destination).delete(destination::delete_destination),
        )
        .route("/destinations/{id}/test", post(destination::test_destination))
        // Patches
        .route("/patches", get(patch::list_patches).post(patch::create_patch))
        .route(
            "/patches/{id}",
            get(patch::get_patch).patch(patch::update_patch).delete(patch::delete_patch),
        )
        .route("/patches/{id}/apply", post(patch::apply_single_patch))
        .route("/patches/{id}/toggle", post(patch::toggle_patch_enabled))
        .route("/patches/{id}/ensure-repo", post(patch::ensure_repo))
        .route("/patches/{id}/repo-directories", get(patch::read_repo_directories))
        .route("/patches/{id}/repo-file", get(patch::read_repo_file))
        .route("/patches/{id}/save-file", post(patch::save_file_as_patch))
        .route("/patches/{id}/mark-deletion", post(patch::mark_file_for_deletion))
        .route("/patches/clean-repos", post(patch::clean_patch_repos))
        // Rollbacks
        .route("/rollbacks", get(rollbacks::list_rollbacks).post(rollbacks::create_rollback))
        .route("/rollbacks/{id}", get(rollbacks::get_rollback).delete(rollbacks::delete_rollback))
        .route("/rollbacks/{id}/restore", post(rollbacks::restore_rollback))
        // Preview Deployments
        .route(
            "/preview-deployments",
            get(preview_deployment::list_preview_deployments)
                .post(preview_deployment::create_preview_deployment),
        )
        .route(
            "/preview-deployments/{id}",
            get(preview_deployment::get_preview_deployment)
                .delete(preview_deployment::delete_preview_deployment),
        )
        // Postgres
        .route("/postgres", get(postgres::list_postgres).post(postgres::create_postgres))
        .route("/postgres/search", get(postgres::search))
        .route("/postgres/{id}", get(postgres::get_postgres).delete(postgres::delete_postgres))
        .route("/postgres/{id}/deploy", post(postgres::deploy_postgres))
        .route("/postgres/{id}/deploy-with-logs", post(postgres::deploy_with_logs))
        .route("/postgres/{id}/stop", post(postgres::stop_postgres))
        .route("/postgres/{id}/start", post(postgres::start_postgres))
        .route("/postgres/{id}/rebuild", post(postgres::rebuild))
        .route("/postgres/{id}/reload", post(postgres::reload))
        .route("/postgres/{id}/change-password", post(postgres::change_password))
        .route("/postgres/{id}/change-status", post(postgres::change_status_postgres))
        .route("/postgres/{id}/save-environment", post(postgres::save_environment_postgres))
        .route("/postgres/{id}/save-connection", post(postgres::save_connection_postgres))
        .route("/postgres/{id}/stats", get(postgres::stats_postgres))
        .route("/postgres/{id}/logs", get(postgres::read_logs))
        .route("/postgres/{id}/move", post(postgres::move_database))
        // MySQL
        .route("/mysql", get(mysql::list_mysql).post(mysql::create_mysql))
        .route("/mysql/search", get(mysql::search))
        .route("/mysql/{id}", get(mysql::get_mysql).delete(mysql::delete_mysql))
        .route("/mysql/{id}/deploy", post(mysql::deploy_mysql))
        .route("/mysql/{id}/deploy-with-logs", post(mysql::deploy_with_logs))
        .route("/mysql/{id}/stop", post(mysql::stop_mysql))
        .route("/mysql/{id}/start", post(mysql::start_mysql))
        .route("/mysql/{id}/rebuild", post(mysql::rebuild))
        .route("/mysql/{id}/reload", post(mysql::reload))
        .route("/mysql/{id}/change-password", post(mysql::change_password))
        .route("/mysql/{id}/change-status", post(mysql::change_status_mysql))
        .route("/mysql/{id}/save-environment", post(mysql::save_environment_mysql))
        .route("/mysql/{id}/save-connection", post(mysql::save_connection_mysql))
        .route("/mysql/{id}/stats", get(mysql::stats_mysql))
        .route("/mysql/{id}/logs", get(mysql::read_logs))
        .route("/mysql/{id}/move", post(mysql::move_database))
        // MariaDB
        .route("/mariadb", get(mariadb::list_mariadb).post(mariadb::create_mariadb))
        .route("/mariadb/search", get(mariadb::search))
        .route("/mariadb/{id}", get(mariadb::get_mariadb).delete(mariadb::delete_mariadb))
        .route("/mariadb/{id}/deploy", post(mariadb::deploy_mariadb))
        .route("/mariadb/{id}/deploy-with-logs", post(mariadb::deploy_with_logs))
        .route("/mariadb/{id}/stop", post(mariadb::stop_mariadb))
        .route("/mariadb/{id}/start", post(mariadb::start_mariadb))
        .route("/mariadb/{id}/rebuild", post(mariadb::rebuild))
        .route("/mariadb/{id}/reload", post(mariadb::reload))
        .route("/mariadb/{id}/change-password", post(mariadb::change_password))
        .route("/mariadb/{id}/change-status", post(mariadb::change_status_mariadb))
        .route("/mariadb/{id}/save-environment", post(mariadb::save_environment_mariadb))
        .route("/mariadb/{id}/save-connection", post(mariadb::save_connection_mariadb))
        .route("/mariadb/{id}/stats", get(mariadb::stats_mariadb))
        .route("/mariadb/{id}/logs", get(mariadb::read_logs))
        .route("/mariadb/{id}/move", post(mariadb::move_database))
        // MongoDB
        .route("/mongo", get(mongo::list_mongo).post(mongo::create_mongo))
        .route("/mongo/search", get(mongo::search))
        .route("/mongo/{id}", get(mongo::get_mongo).delete(mongo::delete_mongo))
        .route("/mongo/{id}/deploy", post(mongo::deploy_mongo))
        .route("/mongo/{id}/deploy-with-logs", post(mongo::deploy_with_logs))
        .route("/mongo/{id}/stop", post(mongo::stop_mongo))
        .route("/mongo/{id}/start", post(mongo::start_mongo))
        .route("/mongo/{id}/rebuild", post(mongo::rebuild))
        .route("/mongo/{id}/reload", post(mongo::reload))
        .route("/mongo/{id}/change-password", post(mongo::change_password))
        .route("/mongo/{id}/change-status", post(mongo::change_status_mongo))
        .route("/mongo/{id}/save-environment", post(mongo::save_environment_mongo))
        .route("/mongo/{id}/save-connection", post(mongo::save_connection_mongo))
        .route("/mongo/{id}/stats", get(mongo::stats_mongo))
        .route("/mongo/{id}/logs", get(mongo::read_logs))
        .route("/mongo/{id}/move", post(mongo::move_database))
        // Redis
        .route("/redis", get(redis::list_redis).post(redis::create_redis))
        .route("/redis/search", get(redis::search))
        .route("/redis/{id}", get(redis::get_redis).delete(redis::delete_redis))
        .route("/redis/{id}/deploy", post(redis::deploy_redis))
        .route("/redis/{id}/deploy-with-logs", post(redis::deploy_with_logs))
        .route("/redis/{id}/stop", post(redis::stop_redis))
        .route("/redis/{id}/start", post(redis::start_redis))
        .route("/redis/{id}/rebuild", post(redis::rebuild))
        .route("/redis/{id}/reload", post(redis::reload))
        .route("/redis/{id}/change-password", post(redis::change_password))
        .route("/redis/{id}/change-status", post(redis::change_status_redis))
        .route("/redis/{id}/save-environment", post(redis::save_environment_redis))
        .route("/redis/{id}/save-connection", post(redis::save_connection_redis))
        .route("/redis/{id}/stats", get(redis::stats_redis))
        .route("/redis/{id}/logs", get(redis::read_logs))
        .route("/redis/{id}/move", post(redis::move_database))
        // LibSQL
        .route("/libsql", get(libsql::list_libsql).post(libsql::create_libsql))
        .route("/libsql/search", get(libsql::search))
        .route("/libsql/{id}", get(libsql::get_libsql).delete(libsql::delete_libsql))
        .route("/libsql/{id}/deploy", post(libsql::deploy_libsql))
        .route("/libsql/{id}/deploy-with-logs", post(libsql::deploy_with_logs))
        .route("/libsql/{id}/stop", post(libsql::stop_libsql))
        .route("/libsql/{id}/start", post(libsql::start_libsql))
        .route("/libsql/{id}/rebuild", post(libsql::rebuild))
        .route("/libsql/{id}/reload", post(libsql::reload))
        .route("/libsql/{id}/change-password", post(libsql::change_password))
        .route("/libsql/{id}/change-status", post(libsql::change_status_libsql))
        .route("/libsql/{id}/save-environment", post(libsql::save_environment_libsql))
        .route("/libsql/{id}/save-connection", post(libsql::save_connection_libsql))
        .route("/libsql/{id}/stats", get(libsql::stats_libsql))
        .route("/libsql/{id}/logs", get(libsql::read_logs))
        .route("/libsql/{id}/move", post(libsql::move_database))
        // Mounts
        .route("/mounts", get(mount::list_mounts_filtered).post(mount::create_mount))
        .route("/mounts/bulk", post(mount::bulk_create_mounts))
        .route("/mounts/bulk-delete", post(mount::bulk_delete_mounts))
        .route(
            "/mounts/{id}",
            get(mount::get_mount).patch(mount::update_mount).delete(mount::delete_mount),
        )
        .route("/mounts/application/{id}/named", get(mount::list_named_by_app))
        .route("/mounts/service/{service_type}/{service_id}", get(mount::list_by_service))
        // Ports
        .route("/ports", get(port::list_ports).post(port::create_port))
        .route("/ports/{id}", get(port::get_port).delete(port::delete_port))
        // Security
        .route("/security", get(security::list_security).post(security::create_security))
        .route("/security/{id}", get(security::get_security).put(security::update_security).delete(security::delete_security))
        .route("/security/{id}/generate-config", post(security::generate_security_config))
        // Redirects
        .route("/redirects", get(redirects::list_redirects).post(redirects::create_redirect))
        .route("/redirects/{id}", get(redirects::get_redirect).delete(redirects::delete_redirect))
        .route("/redirects/{id}/generate-config", post(redirects::generate_redirect_config))
        // Volume Backups
        .route(
            "/volume-backups",
            get(volume_backups::list_volume_backups).post(volume_backups::create_volume_backup),
        )
        .route(
            "/volume-backups/{id}",
            get(volume_backups::get_volume_backup)
                .patch(volume_backups::update_volume_backup)
                .delete(volume_backups::delete_volume_backup),
        )
        .route("/volume-backups/{id}/run", post(volume_backups::run_volume_backup_manually))
        .route(
            "/volume-backups/{id}/restore-with-logs",
            post(volume_backups::restore_volume_backup_with_logs),
        )
        // Custom Roles
        .route("/custom-roles", get(custom_role::list_roles).post(custom_role::create_role))
        .route("/custom-roles/statements", get(custom_role::get_statements))
        .route(
            "/custom-roles/{id}",
            patch(custom_role::update_role).delete(custom_role::delete_role),
        )
        .route("/custom-roles/{id}/members", get(custom_role::members_by_role))
        .route(
            "/custom-roles/{id}/permissions",
            get(custom_role::get_role_permissions).put(custom_role::update_role_permissions),
        )
        // Audit Logs
        .route("/audit-logs", get(audit_log::list_audit_logs))
        .route("/audit-logs/export", get(audit_log::export_audit_logs))
        .route("/audit-logs/{id}", get(audit_log::get_audit_log))
        // Template Marketplace
        .route("/templates", get(templates::list_templates))
        .route("/templates/{name}", get(templates::get_template))
        .route("/templates/{name}/preview", post(templates::preview_template))
        .route("/templates/{name}/deploy", post(templates::deploy_template))
        // Tools
        .route("/tools/drone-ci/deploy", post(tools::deploy_drone_ci))
        .route("/tools/drone-ci/stop", post(tools::stop_drone_ci))
        .route("/tools/drone-ci/status", get(tools::status_drone_ci))
        .route("/tools/redis-commander/deploy", post(tools::deploy_redis_commander))
        .route("/tools/redis-commander/stop", post(tools::stop_redis_commander))
        .route("/tools/redis-commander/status", get(tools::status_redis_commander))
        .route("/tools/adminer/deploy", post(tools::deploy_adminer))
        .route("/tools/adminer/stop", post(tools::stop_adminer))
        .route("/tools/adminer/status", get(tools::status_adminer))
        .route("/tools/museum/deploy", post(tools::deploy_museum))
        .route("/tools/museum/stop", post(tools::stop_museum))
        .route("/tools/museum/status", get(tools::status_museum))
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024))
        .with_state(state.clone())
        // Enterprise (cloud) feature routes
        .merge(build_cloud_routes(state))
        // File upload routes get a larger body limit (100 MB).
        .merge(
            Router::new()
                .route("/docker/containers/{id}/upload", post(docker::upload_file_to_container))
                .layer(DefaultBodyLimit::max(100 * 1024 * 1024))
                .with_state(state.clone()),
        )
}

/// Build cloud-only routes (gated behind the `cloud` feature flag).
///
/// When the `cloud` Cargo feature is disabled, this returns an empty router
/// so that the enterprise endpoints simply do not exist.
#[cfg(feature = "cloud")]
fn build_cloud_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        // SSO Providers
        .route("/sso/providers", get(sso::list_providers).post(sso::create_provider))
        .route(
            "/sso/providers/{id}",
            get(sso::get_provider).put(sso::update_provider).delete(sso::delete_provider),
        )
        .route("/sso/{provider_id}/login", get(sso::sso_login))
        .route("/sso/{provider_id}/callback", get(sso::sso_callback))
        // SSO Trusted origins
        .route("/settings/sso/trusted-origins", get(sso::get_trusted_origins).post(sso::add_trusted_origin))
        .route("/settings/sso/trusted-origins/{id}", patch(sso::update_trusted_origin).delete(sso::remove_trusted_origin))
        .route("/settings/sso/sign-in", get(sso::show_sign_in_with_sso))
        // License
        .route("/license", get(license::get_license).delete(license::deactivate_license))
        .route("/license/activate", post(license::activate_license))
        .route("/license/features", get(license::get_license_features))
        .route("/license/validate", post(license::validate_license))
        .route("/license/valid", get(license::have_valid_license))
        .route("/license/enterprise", get(license::get_enterprise_settings).patch(license::update_enterprise_settings))
        // Whitelabel
        .route("/whitelabel", get(whitelabel::get_whitelabel).put(whitelabel::update_whitelabel))
        .route("/whitelabel/logo", post(whitelabel::upload_logo))
        .route("/whitelabel/reset", post(whitelabel::reset_whitelabel))
        .route("/whitelabel/public", get(whitelabel::get_public_whitelabel))
        // Billing (no auth on webhook endpoint)
        .route("/billing/subscription", get(billing::get_subscription))
        .route("/billing/plans", get(billing::list_plans))
        .route("/billing/checkout", post(billing::create_checkout))
        .route("/billing/portal", post(billing::create_portal))
        .route("/billing/invoices", get(billing::list_invoices))
        .route("/billing/webhook", post(billing::handle_webhook))
        .route("/billing/can-create-servers", get(billing::can_create_more_servers))
        .route("/billing/invoice-notifications", post(billing::update_invoice_notifications))
        .with_state(state.clone())
}

#[cfg(not(feature = "cloud"))]
fn build_cloud_routes(_state: &AppState) -> Router<AppState> {
    Router::new()
}

/// Build the WebSocket router.
pub fn build_ws_router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/ws/terminal", get(ws::terminal_ws))
        .route("/ws/listen-deployment/{id}", get(ws::deployment_logs_ws))
        .route("/ws/docker-container-logs/{id}", get(ws::container_logs_ws))
        .route("/ws/docker-container-terminal/{id}", get(ws::container_terminal_ws))
        .route("/ws/listen-docker-stats-monitoring/{id}", get(ws::container_stats_ws))
        .route("/ws/drawer-logs", get(ws::drawer_logs_ws))
        .with_state(state)
}
