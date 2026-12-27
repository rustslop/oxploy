//! API router modules.

#![allow(clippy::needless_pass_by_value)]

pub mod access_gate;
pub mod acme;
pub mod admin;
pub mod adopt;
pub mod agent;
pub(crate) mod agent_run;
pub mod agent_transport;
pub mod ai;
pub mod ai_agents;
pub mod ai_assistant;
pub mod ai_gateway;
pub mod ai_gateway_proxy;
pub mod api_key;
pub mod app_health;
pub mod app_services;
pub mod application;
pub mod audit_log;
pub mod auth;
pub mod automation;
pub mod azure;
pub mod backup;
#[cfg(feature = "billing")]
pub mod billing;
pub mod bitbucket;
pub mod build;
pub mod builder;
pub mod certificate;
pub mod ci_token;
pub mod cli_login;
pub mod cloud;
pub mod cloudflare_tunnel;
pub mod cluster;
pub mod compose;
pub mod compose_databases;
pub mod compose_discovery;
pub mod compose_policy;
pub mod custom_role;
pub mod database;
pub mod database_admin;
pub mod db_browser;
pub mod db_nosql;
pub mod delivery;
pub mod dependencies;
pub mod deployment;
pub mod destination;
pub mod devtools;
pub mod dns_provider;
pub mod docker;
pub mod docker_image;
pub mod domain;
pub mod edge;
pub mod email_suppression;
pub mod env_vars;
pub mod environment;
pub mod export;
pub mod feature_maturity;
pub mod federation;
pub mod forward_auth;
pub mod git_provider;
pub mod git_provider_account;
pub mod gitea;
pub mod github;
pub mod github_manifest;
pub mod gitlab;
pub mod groups;
pub mod health;
pub mod image_update;
pub mod import_source;
pub mod instance_variable;
pub mod log_drain;
pub mod managed_dns;
pub mod mesh;
pub mod metrics;
pub mod monitoring;
pub mod mount;
pub mod network;
pub mod notification;
pub mod notification_alerts;
pub mod npm_registry;
pub mod oauth_settings;
pub mod observability;
pub mod observability_ingest;
pub mod organization;
pub mod overview;
pub(crate) mod ownership;
pub mod panel_domain;
pub mod passkey;
pub mod patch;
pub mod pg_clusters;
pub mod placement;
pub mod plugins;
pub mod policies;
pub mod port;
pub mod preset;
pub mod preview_deployment;
pub mod project;
pub mod project_groups;
pub mod prometheus;
pub mod proxy_discovery;
pub mod proxy_ops;
pub mod proxy_sync;
pub mod redirects;
pub mod registry;
pub(crate) mod repo_paths;
pub mod repository_detect;
pub mod repository_file;
pub mod resources;
pub mod rollbacks;
pub mod sandboxes;
pub mod schedule;
pub mod secret_manager;
pub mod security;
pub mod server;
pub mod server_ca;
pub mod server_health;
pub mod server_host;
pub mod server_security;
pub mod server_transfer;
pub mod service_user;
pub mod settings;
mod sns;
pub mod ssh_key;
pub mod step_up;
pub mod swarm;
pub mod swarm_resources;
pub mod tag;
pub mod task;
pub mod telemetry_provider;
pub mod templates;
pub mod terminals;
pub mod traffic;
pub mod transfer;
pub mod update;
pub mod user;
pub mod vault_provider;
pub mod volume_backups;
pub mod webhook_delivery;

pub mod license;
pub mod manual_webhook;
pub mod mcp;
pub mod scim;
pub mod second_factor;
pub mod sso;
pub mod whitelabel;

use crate::state::AppState;
use crate::ws;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{any, delete, get, patch, post, put};
use oxploy_infra::databases::{
    CassandraStore, ClickhouseStore, DragonflyStore, KeydbStore, LibsqlStore, MariadbStore,
    MongoStore, MysqlStore, PostgisStore, PostgresStore, RedisStore, RustfsStore, ScylladbStore,
    SqliteStore, TimescaledbStore, ValkeyStore,
};

/// Who starts a task from a request: the signed-in user, and whether they
/// came with an API key (JOB-017).
pub(crate) fn actor_of(auth: &crate::extractors::AuthUser) -> oxploy_jobs::queue::Actor {
    let user_id = auth.user_id();
    if auth.auth_context().is_api_key {
        oxploy_jobs::queue::Actor::ApiKey(user_id)
    } else {
        oxploy_jobs::queue::Actor::User(user_id)
    }
}

/// Require the `attach` capability (IAM-033) when a create or an update
/// points an application, compose, database or redis service at a server.
/// An update that leaves the resource on the server it is on asks nothing.
pub(crate) fn require_attach_to_server(
    auth: &crate::extractors::AuthUser,
    requested: Option<&str>,
    current: Option<&str>,
) -> Result<(), crate::error::ApiError> {
    use oxploy_domain::groups::{Capability, CapabilityResource};

    match (named_server(requested), named_server(current)) {
        (Some(new), Some(old)) if new == old => Ok(()),
        (Some(_), _) => auth.require_capability(CapabilityResource::Server, Capability::Attach),
        (None, _) => Ok(()),
    }
}

/// `id` trimmed, and `None` when it names no server.
fn named_server(id: Option<&str>) -> Option<&str> {
    id.map(str::trim).filter(|id| !id.is_empty())
}

/// Refuse, with a `409`, the deploy of `what` to `server_id` while this
/// instance takes remote servers only (SRV-024), before anything is queued
/// or written for it. The worker refuses the same deploy again where one was
/// queued without coming through here.
pub(crate) async fn refuse_local_deploy(
    db: &sea_orm::DatabaseConnection,
    server_id: Option<&str>,
    what: &str,
) -> Result<(), crate::error::ApiError> {
    oxploy_jobs::deploy::local_deploy_refusal(
        oxploy_jobs::deploy::remote_servers_only(db).await?,
        server_id,
        what,
    )
    .map_or(Ok(()), |reason| Err(crate::error::ApiError::Conflict(reason)))
}

/// `POST /{engine}/{id}/import` for every engine (P07.S05) and `POST /{engine}/{id}/databases/
/// {database}/import` for five (P07.S07). They stand beside the engine routers, which take ten
/// mebibytes at most, because a dump is larger.
fn database_import_routes(state: &AppState) -> Router<AppState> {
    use axum::routing::post;
    const MIB: u64 = 1024 * 1024;

    Router::new()
        .route("/postgres/{id}/import", post(database::import::<PostgresStore>))
        // A dump into one logical database of a PostgreSQL, MySQL or MariaDB server (P07.S07).
        .route(
            "/postgres/{id}/databases/{database}/import",
            post(database::import_logical::<PostgresStore>),
        )
        .route(
            "/postgis/{id}/databases/{database}/import",
            post(database::import_logical::<PostgisStore>),
        )
        .route(
            "/timescaledb/{id}/databases/{database}/import",
            post(database::import_logical::<TimescaledbStore>),
        )
        .route(
            "/mysql/{id}/databases/{database}/import",
            post(database::import_logical::<MysqlStore>),
        )
        .route(
            "/mariadb/{id}/databases/{database}/import",
            post(database::import_logical::<MariadbStore>),
        )
        .route("/mysql/{id}/import", post(database::import::<MysqlStore>))
        .route("/mariadb/{id}/import", post(database::import::<MariadbStore>))
        .route("/mongo/{id}/import", post(database::import::<MongoStore>))
        .route("/redis/{id}/import", post(database::import::<RedisStore>))
        .route("/libsql/{id}/import", post(database::import::<LibsqlStore>))
        .route("/keydb/{id}/import", post(database::import::<KeydbStore>))
        .route("/dragonfly/{id}/import", post(database::import::<DragonflyStore>))
        .route("/clickhouse/{id}/import", post(database::import::<ClickhouseStore>))
        .route("/sqlite/{id}/import", post(database::import::<SqliteStore>))
        .route("/valkey/{id}/import", post(database::import::<ValkeyStore>))
        .route("/postgis/{id}/import", post(database::import::<PostgisStore>))
        .route("/timescaledb/{id}/import", post(database::import::<TimescaledbStore>))
        .route("/rustfs/{id}/import", post(database::import::<RustfsStore>))
        .route("/cassandra/{id}/import", post(database::import::<CassandraStore>))
        .route("/scylla/{id}/import", post(database::import::<ScylladbStore>))
        // The limit the route checks as the dump is spooled, and room for the multipart envelope.
        .layer(DefaultBodyLimit::max(
            (oxploy_infra::databases::IMPORT_MAX_BYTES + 16 * MIB) as usize,
        ))
        .with_state(state.clone())
}

/// Build the `/api/v1` router with all resource groups.
pub fn build_api_v1(state: &AppState) -> Router<AppState> {
    guarded(state, build_api_v1_inner(state, true))
}

pub(crate) fn guarded(state: &AppState, router: Router<AppState>) -> Router<AppState> {
    router
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::middleware::key_limit::key_limit_guard,
        ))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::middleware::tenancy::tenancy_guard,
        ))
}

/// Build the `/api/v1` router without rate limiting (for unit tests).
pub fn build_api_v1_no_rate_limit(state: &AppState) -> Router<AppState> {
    guarded(state, build_api_v1_inner(state, false))
}

/// Health/liveness probes with a lenient per-IP rate limit (J-37).
///
/// 30 req/s with a 60-request burst per IP: far above any legitimate probe
/// cadence (k8s/container orchestrators poll ~1/10 s) while still capping
/// unauthenticated flood CPU. GET-only, zero privileged surface; the burst
/// headroom keeps probe storms during rolling restarts green.
fn build_health_routes(rate_limit: bool) -> Router<AppState> {
    // The ask endpoint of on-demand TLS (DOM-016) is public too: the proxy
    // asks it at a handshake, with no session to offer.
    let routes = health::router().route("/tls/ask", get(panel_domain::tls_ask));
    if !rate_limit {
        return routes;
    }
    #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
    let governor_conf = std::sync::Arc::new(
        tower_governor::governor::GovernorConfigBuilder::default()
            .per_second(30)
            .burst_size(60)
            .key_extractor(crate::extractors::ClientIpKey)
            .finish()
            .expect("health rate-limit config"),
    );
    routes.layer(tower_governor::GovernorLayer::new(governor_conf))
}

/// Public/SDK app-services routes (P24): service-token authenticated SDK and tracking.
fn app_services_public_routes(_state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/app-services/v1/{project_id}/email/send", post(app_services::sdk_send_email))
        .route("/app-services/v1/{project_id}/kv", get(app_services::sdk_kv_list))
        .route(
            "/app-services/v1/{project_id}/kv/{key}",
            get(app_services::sdk_kv_get)
                .put(app_services::sdk_kv_put)
                .delete(app_services::sdk_kv_delete),
        )
        .route("/app-services/v1/{project_id}/kv/{key}/incr", post(app_services::sdk_kv_incr))
        .route("/app-services/v1/{project_id}/blob", get(app_services::sdk_blob_list))
        .route(
            "/app-services/v1/{project_id}/blob/{key}",
            get(app_services::sdk_blob_get)
                .put(app_services::sdk_blob_put)
                .delete(app_services::sdk_blob_delete),
        )
        .route("/app-services/v1/{project_id}/flags", get(app_services::sdk_flags_snapshot))
        .route("/app-services/v1/ses/notifications", post(email_suppression::ses_notification))
        .route("/app-services/v1/track/open/{token}", get(app_services::track_open))
        .route("/app-services/v1/track/click/{token}", get(app_services::track_click))
}
/// Public observability ingest (P23): OTLP, Sentry, analytics, replay,
/// agent logs, request lines, cron check-ins and revenue webhooks, under
/// a 10 MiB body cap. Authenticated by ingest key or webhook signature
/// inside each handler, never by session.
fn observability_ingest_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/ingest/{sid}/v1/{signal}", post(observability_ingest::otlp_ingest))
        .route("/ingest/{sid}/envelope", post(observability_ingest::sentry_envelope))
        .route("/ingest/{sid}/store", post(observability_ingest::sentry_store))
        .route("/api/{sid}/envelope/", post(observability_ingest::sentry_envelope_canonical))
        .route("/api/{sid}/store/", post(observability_ingest::sentry_store_canonical))
        .route("/ingest/{sid}/analytics/collect", post(observability_ingest::analytics_collect))
        .route("/ingest/{sid}/analytics.js", get(observability_ingest::analytics_script))
        .route("/ingest/{sid}/replay", post(observability_ingest::replay_ingest))
        .route("/ingest/{sid}/logs", post(observability_ingest::agent_logs))
        .route("/ingest/{sid}/request-logs", post(observability_ingest::request_logs_ingest))
        .route("/ingest/{sid}/cron/{slug}", post(observability_ingest::cron_checkin))
        .route("/ingest/{sid}/revenue/{provider}", post(observability_ingest::revenue_webhook))
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024))
        .with_state(state.clone())
}

/// The edge hook and entry endpoints (P25, public): the proxies ask
/// `/edge/forward-auth` on every protected request, and browsers land
/// on `/edge/entry` (and its siblings) from the application's own
/// `/.oxploy/` route. No session is taken here — the hook's own
/// credentials (gate cookie, panel session cookie, Cloudflare JWT,
/// clearance cookie) are checked inside the handlers.
fn build_edge_public_routes() -> Router<AppState> {
    Router::new()
        .route("/edge/forward-auth", any(edge::forward_auth))
        .route("/edge/cache", get(edge::cache))
        .route("/edge/entry", get(edge::entry))
        .route("/edge/gate-return", get(edge::gate_return))
        .route("/edge/gate-handoff", get(edge::gate_handoff))
        .route("/edge/gate-sign-out", get(edge::gate_sign_out))
        .route("/edge/challenge", get(edge::challenge_issue))
        .route("/edge/challenge/solve", post(edge::challenge_solve))
}

fn build_api_v1_inner(state: &AppState, rate_limit: bool) -> Router<AppState> {
    let auth_routes = Router::new()
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/forgot-password", post(auth::forgot_password))
        .route("/auth/reset-password", post(auth::reset_password))
        .route("/auth/force-password-reset", post(user::change_password))
        .route("/auth/send-verification", post(auth::send_verification))
        .route("/auth/verify-email", post(auth::verify_email))
        .route("/auth/2fa/enroll", post(auth::enroll_2fa))
        .route("/auth/2fa/verify", post(auth::verify_2fa))
        .route("/auth/2fa/challenge", post(auth::challenge_2fa))
        .route("/auth/2fa/disable", post(auth::disable_2fa))
        .route("/auth/2fa/backup-codes", post(auth::generate_backup_codes))
        // WebAuthn passkeys (IAM-021, P14.S08)
        .route("/auth/passkey/status", get(passkey::passkey_status))
        .route("/auth/passkey/register/start", post(passkey::register_start))
        .route("/auth/passkey/register/finish", post(passkey::register_finish))
        .route("/auth/passkey/login/start", post(passkey::login_start))
        .route("/auth/passkey/login/finish", post(passkey::login_finish))
        // Social OAuth sign-in/linking (public credential flows — rate-limited)
        .route("/auth/oauth/providers", get(oauth_settings::list_public_providers))
        .route("/auth/oauth/{provider}", get(auth::oauth_authorize))
        .route("/auth/oauth/{provider}/callback", get(auth::oauth_callback))
        // Invitation acceptance (public token redemption — rate-limited)
        .route("/auth/accept-invitation", post(organization::accept_invitation))
        .route("/invitations/{token}", get(organization::get_invitation_by_token))
        .route("/invitations/{token}/accept", post(organization::accept_invitation_by_token))
        .route("/invitations/{token}/decline", post(organization::decline_invitation_by_token))
        // SSO login/callback + SAML 2.0 metadata/ACS (public flows — rate-limited)
        .route("/sso/{provider_id}/login", get(sso::sso_login))
        .route("/sso/{provider_id}/callback", get(sso::sso_callback))
        .route("/sso/{provider_id}/metadata", get(sso::saml_metadata))
        .route("/sso/{provider_id}/acs", post(sso::saml_acs))
        // A session proves again before it destroys something (IAM-035). It
        // checks a password or a code, so it sits with the credential routes.
        .route("/auth/step-up", post(step_up::step_up))
        // Sign-in of the CLI approved in a browser (IAM-036). `start` and
        // `poll` carry credentials and no session; the other three take one.
        .route("/auth/cli/start", post(cli_login::start))
        .route("/auth/cli/poll", post(cli_login::poll))
        .route("/auth/cli/request", get(cli_login::request))
        .route("/auth/cli/approve", post(cli_login::approve))
        .route("/auth/cli/deny", post(cli_login::deny));

    let auth_routes = if rate_limit {
        // Rate-limit auth endpoints: 5 requests per second burst, replenish 1 per 2 s.
        // Uses `SmartIpKeyExtractor` so it works behind Traefik (reads
        // x-forwarded-for / x-real-ip headers before falling back to peer IP).
        #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
        let auth_governor_conf = std::sync::Arc::new(
            tower_governor::governor::GovernorConfigBuilder::default()
                .per_second(2)
                .burst_size(5)
                .key_extractor(crate::extractors::ClientIpKey)
                .finish()
                .expect("auth rate-limit config"),
        );
        auth_routes.layer(tower_governor::GovernorLayer::new(auth_governor_conf))
    } else {
        auth_routes
    };

    Router::new()
        // Health (public, no auth; leniently rate-limited — J-37)
        .merge(build_health_routes(rate_limit))
        // Edge hook and entry (public, no auth, no governor: the proxies
        // ask the hook on every protected request — P25.S01)
        .merge(build_edge_public_routes())
        // Auth (rate-limited)
        .merge(auth_routes)
        // Users
        .route("/users/me", get(user::get_current_user).delete(user::delete_own_account))
        .route("/users/me/delete-account/check", get(user::check_account_deletion))
        .route("/users/me/delete-account/request", post(user::request_account_deletion))
        .route("/users/me/permissions", get(user::get_permissions))
        .route("/users/me/sessions", get(user::list_sessions))
        .route("/users/me/passkeys", get(passkey::list_passkeys))
        .route(
            "/users/me/passkeys/{id}",
            patch(passkey::rename_passkey).delete(passkey::delete_passkey),
        )
        .route("/users/me/bookmarks", get(user::list_bookmarks))
        .route("/users/me/bookmarks/{template_id}", post(user::toggle_bookmark))
        .route("/users/me/sessions/{id}", delete(user::revoke_session))
        .route("/users/profile", patch(user::update_profile))
        .route("/users/change-password", post(user::change_password))
        .route("/users/with-credentials", post(user::create_user_with_credentials))
        .route("/users", get(user::list_users).post(user::create_user))
        .route(
            "/users/{id}",
            get(user::get_user).patch(user::update_user).delete(user::delete_user),
        )
        // Organizations
        .route(
            "/organizations",
            get(organization::list_organizations).post(organization::create_organization),
        )
        .route("/organizations/mine", get(organization::list_my_organizations))
        // Groups that hold permissions and capabilities (IAM-032, IAM-033).
        .route("/capabilities", get(groups::get_capability_matrix))
        .route("/organizations/{id}/groups", get(groups::list_groups).post(groups::create_group))
        .route(
            "/organizations/{id}/env-vars",
            get(env_vars::list_organization).post(env_vars::create_organization),
        )
        .route("/organizations/{id}/env-vars/bulk", post(env_vars::bulk_organization))
        .route("/organizations/{id}/env-vars/import", post(env_vars::import_organization))
        .route("/organizations/{id}/env-vars/export", get(env_vars::export_organization))
        .route(
            "/organizations/{id}/env-vars/{var_id}",
            patch(env_vars::update_organization_variable)
                .delete(env_vars::delete_organization_variable),
        )
        .route(
            "/organizations/{id}/groups/{group_id}",
            get(groups::get_group).patch(groups::update_group).delete(groups::delete_group),
        )
        .route("/organizations/{id}/groups/{group_id}/members", post(groups::add_group_members))
        .route(
            "/organizations/{id}/groups/{group_id}/members/{user_id}",
            delete(groups::remove_group_member),
        )
        // Service users: keys without a sign-in (IAM-034).
        .route(
            "/organizations/{id}/service-users",
            get(service_user::list_service_users).post(service_user::create_service_user),
        )
        .route(
            "/organizations/{id}/service-users/{user_id}",
            get(service_user::get_service_user)
                .patch(service_user::update_service_user)
                .delete(service_user::delete_service_user),
        )
        .route(
            "/organizations/{id}/service-users/{user_id}/api-keys",
            get(service_user::list_service_user_keys).post(service_user::create_service_user_key),
        )
        .route(
            "/organizations/{id}",
            get(organization::get_organization).patch(organization::update_organization),
        )
        .route("/organizations/{id}", delete(organization::delete_organization))
        // Org lifecycle (auth-org task 2 + P14.S03)
        .route("/organizations/{id}/set-default", post(organization::set_default_organization))
        .route("/organizations/{id}/activate", post(organization::activate_organization))
        .route("/organizations/{id}/transfer-ownership", post(organization::transfer_ownership))
        .route(
            "/organizations/{id}/delete-preview",
            get(organization::preview_organization_deletion),
        )
        // Membership & invitations (auth-org task 1)
        .route("/organizations/{id}/members", get(organization::list_members))
        .route(
            "/organizations/{id}/members/{member_id}/role",
            patch(organization::update_member_role),
        )
        .route(
            "/organizations/{id}/members/{member_id}/permissions",
            patch(organization::update_member_permissions),
        )
        .route("/organizations/{id}/members/{member_id}", delete(organization::remove_member))
        .route(
            "/organizations/{id}/invitations",
            get(organization::list_invitations).post(organization::invite_member),
        )
        .route(
            "/organizations/{id}/invitations/{invitation_id}",
            delete(organization::remove_invitation),
        )
        // SSO management (self-hosted) + enforce-SSO + trusted origins
        .route("/sso/providers", get(sso::list_providers).post(sso::create_provider))
        .route(
            "/sso/providers/{provider_id}",
            get(sso::get_provider).patch(sso::update_provider).delete(sso::delete_provider),
        )
        .route("/sso/enforce", get(sso::get_enforce_sso).put(sso::set_enforce_sso))
        .route(
            "/settings/mfa",
            get(second_factor::get_mfa_settings).put(second_factor::set_mfa_settings),
        )
        .route("/sso/trusted-origins", get(sso::get_trusted_origins).put(sso::set_trusted_origins))
        // Projects
        .route("/projects", get(project::list_projects).post(project::create_project))
        .route(
            "/projects/{id}",
            get(project::get_project)
                .patch(project::update_project)
                .delete(project::delete_project),
        )
        .route("/projects/{id}/duplicate", post(project::duplicate_project))
        // Edge security (P25): rules, settings, dry run, hits, purge
        .route("/projects/{id}/edge-rules", get(edge::list_rules).post(edge::create_rule))
        .route("/projects/{id}/edge-rules/evaluate", post(edge::evaluate_rules_endpoint))
        .route("/projects/{id}/edge-rules/validate", post(edge::validate_rule_endpoint))
        .route(
            "/projects/{id}/edge-rules/{rule_id}",
            get(edge::get_rule).patch(edge::update_rule).delete(edge::delete_rule),
        )
        .route("/projects/{id}/edge-settings", get(edge::get_settings).put(edge::update_settings))
        .route("/projects/{id}/edge-hits", get(edge::list_hits))
        .route("/projects/{id}/edge-cache/purge", post(edge::purge_cache))
        .route("/edge/signatures", get(edge::list_signatures))
        .route(
            "/applications/{id}/access-gate",
            get(access_gate::get_gate).put(access_gate::put_gate).delete(access_gate::remove_gate),
        )
        .route("/applications/{id}/access-gate/sign-out", post(access_gate::sign_out))
        .route("/domains/{id}/delivery", get(delivery::get_delivery).put(delivery::update_delivery))
        .route(
            "/projects/{id}/dependencies",
            get(dependencies::list_project).post(dependencies::add),
        )
        .route("/projects/{id}/dependencies/{dependency_id}", delete(dependencies::remove))
        .route(
            "/projects/{id}/compose-policy",
            get(compose_policy::get_policy).put(compose_policy::update_policy),
        )
        .route("/projects/{id}/home-stats", get(project::project_home_stats))
        .route("/projects/search", get(project::search_projects))
        .route("/projects/onboarding/status", get(project::get_onboarding_status))
        .route("/projects/onboarding/complete", post(project::complete_onboarding))
        .route("/projects/all-for-permissions", get(project::list_projects_for_permissions))
        // Environments
        .route(
            "/projects/{projectId}/environments",
            get(environment::list_environments).post(environment::create_environment),
        )
        .route("/environments/{id}/duplicate", post(environment::duplicate_environment))
        .route(
            "/environments/{id}",
            patch(environment::update_environment).delete(environment::delete_environment),
        )
        .route("/environments/search", get(environment::search_environments))
        // Servers
        .route("/servers", get(server::list_servers).post(server::create_server))
        .route("/servers/count", get(server::count))
        .route(
            "/servers/{id}",
            get(server::get_server).patch(server::update_server).delete(server::delete_server),
        )
        .route("/servers/{id}/test", post(server::test_connection))
        .route("/servers/{id}/env-vars", get(env_vars::list_server).post(env_vars::create_server))
        .route("/servers/{id}/env-vars/bulk", post(env_vars::bulk_server))
        .route("/servers/{id}/env-vars/import", post(env_vars::import_server))
        .route("/servers/{id}/env-vars/export", get(env_vars::export_server))
        .route(
            "/servers/{id}/env-vars/{var_id}",
            patch(env_vars::update_server_variable).delete(env_vars::delete_server_variable),
        )
        .route("/servers/{id}/validate", post(server::validate))
        .route("/servers/{id}/metrics", get(server::get_server_metrics))
        .route("/servers/{id}/containers/metrics", get(metrics::container_histories))
        .route("/servers/{id}/containers/{container}/metrics", get(metrics::container_history))
        .route("/servers/{id}/time", get(server::get_server_time))
        .route("/servers/{id}/default-command", get(server::get_default_command))
        .route("/servers/{id}/ssh-key", get(server::with_ssh_key))
        .route("/servers/{id}/setup", post(server::setup))
        .route("/servers/{id}/setup-with-logs", post(server::setup_with_logs))
        // The metrics agent of a server (OBS-006, OBS-007, OBS-008): its
        // status, install, upgrade, token rotation and revocation, and removal.
        .route("/servers/{id}/agent", get(agent::status).delete(agent::uninstall))
        .route("/servers/{id}/agent/install", post(agent::install))
        .route("/servers/{id}/agent/upgrade", post(agent::upgrade))
        .route("/servers/{id}/agent/token/rotate", post(agent::rotate_token))
        .route("/servers/{id}/agent/token/revoke", post(agent::revoke_token))
        // Agent transport, mesh and federation (P21): outbound agent,
        // WireGuard mesh, placement, policies, scale-to-zero, DB clusters.
        .route(
            "/servers/{id}/transport",
            get(agent_transport::status).post(agent_transport::set_transport),
        )
        .route("/servers/{id}/agent/onboarding-key", post(agent_transport::issue_onboarding_key))
        .route("/servers/agent/tokens/rotate-all", post(agent_transport::rotate_all_tokens))
        .route("/mesh", get(mesh::status))
        .route("/mesh/preflight", post(mesh::preflight))
        .route("/mesh/enable", post(mesh::enable))
        .route("/mesh/disable", post(mesh::disable))
        .route("/mesh/service-dns", get(mesh::service_dns_list))
        .route("/servers/{id}/mesh/service-dns", post(mesh::service_dns_apply))
        .route("/servers/{id}/federation/promote-bundle", post(federation::promote_bundle))
        .route("/federation/peers", get(federation::list_peers).post(federation::create_peer))
        .route("/federation/peers/{id}", delete(federation::delete_peer))
        .route("/federation/peers/{id}/sync", post(federation::sync_peer_endpoint))
        .route(
            "/federation/peers/{peer_id}/{kind}/{external_id}/{action}",
            post(federation::remote_action),
        )
        .route("/federation/grants", get(federation::list_grants).post(federation::create_grant))
        .route("/federation/grants/{id}/revoke", post(federation::revoke_grant))
        .route("/federation/promote/import", post(federation::promote_import))
        .route("/cluster/enrollment-tokens", post(placement::issue_enrollment_token))
        .route("/cluster/workers", get(placement::list_workers))
        .route(
            "/applications/{id}/placement",
            get(placement::get_placement)
                .put(placement::put_placement)
                .delete(placement::delete_placement),
        )
        .route("/applications/{id}/placement/apply", post(placement::apply_placement))
        .route("/network-policies", get(policies::list_policies).post(policies::create_policy))
        .route("/network-policies/test", post(policies::test_policy))
        .route("/network-policies/{id}", delete(policies::delete_policy))
        .route("/applications/{id}/scale-to-zero", put(policies::put_scale))
        .route("/applications/{id}/scale-to-zero/tick", post(policies::scale_tick))
        .route("/applications/{id}/wake", post(policies::wake))
        .route("/database-clusters", post(pg_clusters::create_cluster))
        .route(
            "/database-clusters/{id}",
            get(pg_clusters::get_cluster).delete(pg_clusters::delete_cluster),
        )
        .route("/database-clusters/{id}/replication/setup", post(pg_clusters::setup_replication))
        .route("/database-clusters/{id}/failover", post(pg_clusters::failover))
        .route(
            "/database-clusters/{id}/failover/auto-check",
            post(pg_clusters::auto_failover_check),
        )
        // The log drain of a server (OBS-014, OBS-015, OBS-016, OBS-017): its
        // settings, saved with its keys encrypted, and the Fluent Bit
        // container it runs.
        .route(
            "/servers/{id}/log-drain",
            get(log_drain::status).put(log_drain::save).delete(log_drain::remove),
        )
        // Traffic analytics (OBS-019): whether the access log of the proxy
        // of a server is counted, and what was counted of a resource.
        .route("/servers/{id}/traffic", get(traffic::server_status).put(traffic::update_server))
        // Telemetry providers (OBS-018): where an organization sends what its
        // servers measure and what their containers write, and the collector
        // of a server that sends there.
        .route(
            "/telemetry/providers",
            get(telemetry_provider::list).post(telemetry_provider::create),
        )
        .route("/telemetry/providers/types", get(telemetry_provider::types))
        .route("/telemetry/providers/test", post(telemetry_provider::test))
        .route("/telemetry/providers/servers", get(telemetry_provider::server_status))
        .route(
            "/telemetry/providers/{id}",
            get(telemetry_provider::one)
                .patch(telemetry_provider::update)
                .delete(telemetry_provider::remove),
        )
        .route("/telemetry/providers/{id}/test", post(telemetry_provider::test_saved))
        .route(
            "/servers/{id}/telemetry",
            put(telemetry_provider::deploy).delete(telemetry_provider::remove_on_server),
        )
        // Application observability (P23, APM-001 to APM-017): per-project
        // settings and keys, explorers, errors, analytics, replay, monitors,
        // alarms, status pages, revenue and request analytics, plus the
        // public ingest surface SDKs and scripts send to.
        .route(
            "/projects/{id}/observability",
            get(observability::get_settings).put(observability::update_settings),
        )
        .route("/projects/{id}/observability/traces", get(observability::traces))
        .route("/projects/{id}/observability/metrics", get(observability::metrics))
        .route("/projects/{id}/observability/logs", get(observability::logs))
        .route(
            "/projects/{id}/observability/dashboards",
            get(observability::list_dashboards).post(observability::create_dashboard),
        )
        .route(
            "/projects/{id}/observability/dashboards/{did}",
            delete(observability::delete_dashboard),
        )
        .route("/projects/{id}/observability/errors", get(observability::errors))
        .route(
            "/projects/{id}/observability/errors/{gid}",
            patch(observability::update_error_group),
        )
        .route(
            "/projects/{id}/observability/error-alerts",
            get(observability::list_error_rules).post(observability::create_error_rule),
        )
        .route(
            "/projects/{id}/observability/error-alerts/{rid}",
            delete(observability::delete_error_rule),
        )
        .route("/projects/{id}/observability/analytics", get(observability::analytics_report))
        .route("/projects/{id}/observability/replays", get(observability::replays))
        .route(
            "/projects/{id}/observability/monitors",
            get(observability::list_monitors).post(observability::create_monitor),
        )
        .route(
            "/projects/{id}/observability/monitors/{mid}",
            patch(observability::update_monitor).delete(observability::delete_monitor),
        )
        .route(
            "/projects/{id}/observability/monitors/{mid}/check",
            post(observability::check_monitor),
        )
        .route(
            "/projects/{id}/observability/cron-monitors",
            get(observability::list_cron_monitors).post(observability::create_cron_monitor),
        )
        .route(
            "/projects/{id}/observability/cron-monitors/{cid}",
            delete(observability::delete_cron_monitor),
        )
        .route("/projects/{id}/observability/alarms", get(observability::list_alarms))
        .route(
            "/projects/{id}/observability/alarms/{aid}/silence",
            post(observability::silence_alarm),
        )
        .route(
            "/projects/{id}/observability/status-pages",
            get(observability::list_status_pages).post(observability::create_status_page),
        )
        .route(
            "/projects/{id}/observability/status-pages/{pid}",
            get(observability::get_status_page)
                .patch(observability::update_status_page)
                .delete(observability::delete_status_page),
        )
        .route(
            "/projects/{id}/observability/status-pages/{pid}/incidents",
            post(observability::create_incident),
        )
        .route(
            "/projects/{id}/observability/status-pages/{pid}/incidents/{iid}",
            patch(observability::update_incident),
        )
        .route("/projects/{id}/observability/revenue", get(observability::revenue_report))
        .route("/projects/{id}/observability/requests", get(observability::request_report))
        // Application services (P24): email, KV, blob, flags and SDK.
        .route(
            "/email-suppressions",
            get(email_suppression::list_suppressions).post(email_suppression::add_suppression),
        )
        .route("/email-suppressions/{id}", delete(email_suppression::remove_suppression))
        .route(
            "/projects/{id}/services",
            get(app_services::get_settings).put(app_services::update_settings),
        )
        .route("/projects/{id}/services/email/dkim/generate", post(app_services::generate_dkim))
        .route(
            "/projects/{id}/services/email/messages",
            get(app_services::list_messages).post(app_services::send_email_management),
        )
        .route(
            "/projects/{id}/services/email/messages/{msg_id}/events",
            get(app_services::list_message_events).post(app_services::record_email_event),
        )
        .route("/projects/{id}/services/kv", get(app_services::kv_list_management))
        .route("/projects/{id}/services/blob", get(app_services::blob_list_management))
        .route(
            "/projects/{id}/services/flags",
            get(app_services::list_flags).post(app_services::create_flag),
        )
        .route(
            "/projects/{id}/services/flags/{flag_id}",
            patch(app_services::update_flag).delete(app_services::delete_flag),
        )
        .route("/status/{slug}", get(observability_ingest::public_status))
        .merge(observability_ingest_routes(state))
        .merge(app_services_public_routes(state))
        .route("/servers/{id}/security", get(server::security))
        .route("/servers/public-ip", get(server::public_ip))
        .route("/servers/{id}/build", post(server::build_servers))
        .route("/servers/{id}/setup-server", post(server::setup_server))
        .route(
            "/servers/{id}/builds-concurrency",
            get(server::get_builds_concurrency).patch(server::update_builds_concurrency),
        )
        .route(
            "/servers/{id}/deployment-queue-limit",
            get(server::get_deployment_queue_limit).patch(server::update_deployment_queue_limit),
        )
        .route(
            "/servers/{id}/proxy",
            get(server::get_server_proxy).post(server::switch_server_proxy),
        )
        // The wildcard domain a server generates its default URLs under
        // (DOM-013, P09.S05); `local` names the local host.
        .route(
            "/servers/{id}/wildcard-domain",
            get(server::get_server_wildcard_domain).put(server::update_server_wildcard_domain),
        )
        // The Cloudflare Tunnel of a server (DNS-008, P09.S09): `cloudflared`
        // as a container Oxploy manages, from an encrypted token.
        .route("/servers/{id}/cloudflare-tunnel", get(cloudflare_tunnel::status))
        .route("/servers/{id}/cloudflare-tunnel/enable", post(cloudflare_tunnel::enable))
        .route("/servers/{id}/cloudflare-tunnel/disable", post(cloudflare_tunnel::disable))
        .route("/servers/{id}/cloudflare-tunnel/update", post(cloudflare_tunnel::update))
        // The internal CA of a server (DNS-009, P09.S10): made on demand,
        // read and downloaded, and rotated with the certificates it signed.
        .route("/servers/{id}/ca", get(server_ca::status))
        .route("/servers/{id}/ca/download", get(server_ca::download))
        .route("/servers/{id}/ca/generate", post(server_ca::generate))
        .route("/servers/{id}/ca/rotate", post(server_ca::rotate))
        .route("/servers/{id}/proxy/version", get(proxy_ops::get_server_proxy_version))
        .route("/servers/{id}/proxy/upgrade", post(proxy_ops::upgrade_server_proxy))
        .route("/servers/{id}/proxy/overview", get(proxy_ops::get_server_proxy_overview))
        .route("/servers/{id}/proxy/reconcile", post(proxy_ops::reconcile_server_proxy))
        .route("/servers/{id}/proxy/discovery", get(proxy_discovery::discover_routers))
        .route("/servers/{id}/proxy/discovery/import", post(proxy_discovery::import_routers))
        // Traefik ACME certificate and snapshot management (DOM-010, DOM-011, P09.S07).
        .route("/servers/{id}/proxy/acme/certificates", get(acme::list_acme_certificates))
        .route("/servers/{id}/proxy/acme/certificates/delete", post(acme::delete_acme_certificates))
        .route(
            "/servers/{id}/proxy/acme/certificates/{cert_id}",
            delete(acme::delete_acme_certificate),
        )
        .route(
            "/servers/{id}/proxy/acme/snapshots",
            get(acme::list_acme_snapshots).post(acme::create_acme_snapshot),
        )
        .route(
            "/servers/{id}/proxy/acme/snapshots/{name}/restore",
            post(acme::restore_acme_snapshot),
        )
        .route("/servers/{id}/proxy/acme/snapshots/{name}", delete(acme::delete_acme_snapshot))
        // Forward auth (P09.S04): the providers that can sign users in, and
        // the auth service of a server: its status, deploy and removal.
        .route("/forward-auth/providers", get(sso::list_providers))
        .route(
            "/servers/{id}/forward-auth",
            get(forward_auth::get_forward_auth).delete(forward_auth::remove_forward_auth),
        )
        .route("/servers/{id}/forward-auth/deploy", post(forward_auth::deploy_forward_auth))
        .route(
            "/settings/panel-port",
            get(proxy_ops::get_panel_port).post(proxy_ops::set_panel_port),
        )
        .route("/servers/{id}/prerequisites", get(server::check_server_prerequisites))
        .route("/servers/{id}/sysbox/status", get(server::sysbox_status))
        .route("/servers/{id}/sysbox/install", post(server::install_sysbox))
        // The security tools of a server (SRV-006 to SRV-009, P11.S03):
        // fail2ban, the ports it exposes, its `sshd`, and its sessions.
        .route(
            "/servers/{id}/security/fail2ban",
            get(server_security::fail2ban_status).put(server_security::configure_fail2ban),
        )
        .route(
            "/servers/{id}/security/fail2ban/enabled",
            post(server_security::set_fail2ban_enabled),
        )
        .route("/servers/{id}/security/fail2ban/ban", post(server_security::ban_ip))
        .route("/servers/{id}/security/fail2ban/unban", post(server_security::unban_ip))
        .route("/servers/{id}/security/exposed-ports", get(server_security::exposed_ports))
        .route("/servers/{id}/security/ssh", get(server_security::ssh_security))
        .route("/servers/{id}/security/ssh/settings", put(server_security::update_ssh_settings))
        .route(
            "/servers/{id}/security/ssh/authorized-keys/{fingerprint}",
            delete(server_security::remove_authorized_key),
        )
        .route("/servers/{id}/security/updates", get(server_security::pending_updates))
        // The patching of a server (SRV-010 to SRV-012, P11.S04): its updates
        // as jobs, automatic security updates, and a reboot that waits.
        .route("/servers/{id}/security/updates/package", post(server_security::update_package))
        .route("/servers/{id}/security/updates/all", post(server_security::update_all_packages))
        .route(
            "/servers/{id}/security/updates/automatic",
            get(server_security::automatic_security_updates)
                .put(server_security::configure_automatic_security_updates),
        )
        .route("/servers/{id}/security/reboot", post(server_security::reboot_server))
        .route("/servers/{id}/security/jobs/{job_id}/logs", get(server_security::read_job_logs))
        .route("/servers/{id}/security/activity", get(server_security::server_activity))
        .route(
            "/servers/{id}/security/terminal",
            get(server_security::terminal_controls).put(server_security::update_terminal_controls),
        )
        .route(
            "/servers/{id}/registries",
            get(registry::server_registries).put(registry::attach_server_registries),
        )
        .route(
            "/servers/{id}/security/sessions/{terminal}/disconnect",
            post(server_security::disconnect_session),
        )
        // The server-wide container actions (SRV-025), and the host views of a
        // server (SRV-026, SRV-027): its processes, and the journal of the
        // units Oxploy allows reading.
        .route("/servers/{id}/containers/actions", post(server_host::act_on_all_containers))
        .route("/servers/{id}/processes", get(server_host::processes))
        .route("/servers/{id}/logs/units", get(server_host::log_units))
        .route("/servers/{id}/logs", get(server_host::unit_logs))
        // Per-server health checks, disk thresholds, and Docker cleanup
        // execution history (SRV-013, SRV-014, SRV-018; P11.S05).
        .route(
            "/servers/{id}/health",
            get(server_health::get_health).put(server_health::update_health),
        )
        .route("/servers/{id}/health/check", post(server_health::check_now))
        .route("/servers/{id}/cleanup-executions", get(server_health::list_cleanup_executions))
        .route("/servers/{id}/cleanup", post(server_health::run_cleanup))
        // The named terminal sessions (SRV-028): a session that goes on when
        // the browser leaves it, shared by every browser attached to it; and
        // the run of one command through the API, each run in the audit log.
        // A browser joins a session at `/ws/terminals/{id}`.
        .route("/terminals", get(terminals::list_terminals).post(terminals::create_terminal))
        .route("/terminals/execute", post(terminals::execute))
        .route("/terminals/{id}", get(terminals::get_terminal).delete(terminals::delete_terminal))
        // Cloud providers (CLD-001, CLD-002, CLD-006, CLD-007; P11.S07): the
        // tokens that reach an account and what they can order, cloud-init
        // scripts, and the servers made at a provider.
        .route("/cloud-providers/tokens", get(cloud::list_tokens).post(cloud::create_token))
        .route(
            "/cloud-providers/tokens/{id}",
            get(cloud::get_token).patch(cloud::update_token).delete(cloud::delete_token),
        )
        .route("/cloud-providers/tokens/{id}/validate", post(cloud::validate_token))
        .route("/cloud-providers/tokens/{id}/regions", get(cloud::list_regions))
        .route("/cloud-providers/tokens/{id}/sizes", get(cloud::list_sizes))
        .route("/cloud-providers/tokens/{id}/images", get(cloud::list_images))
        .route("/cloud-providers/tokens/{id}/ssh-keys", get(cloud::list_ssh_keys))
        .route("/cloud-providers/servers", post(cloud::create_cloud_server))
        .route("/cloud-init-scripts", get(cloud::list_init_scripts).post(cloud::create_init_script))
        .route(
            "/cloud-init-scripts/{id}",
            get(cloud::get_init_script)
                .patch(cloud::update_init_script)
                .delete(cloud::delete_init_script),
        )
        .route("/servers/{id}/cloud", get(cloud::server_cloud))
        .route("/servers/{id}/cloud/provision", post(cloud::retry_provision))
        .route("/servers/{id}/cloud/jobs/{job_id}/logs", get(cloud::read_provision_logs))
        // A server given to another Oxploy instance, and taken from one
        // (SRV-022, P11.S09).
        .route("/servers/import/check", get(server_transfer::import_check))
        .route("/servers/import", post(server_transfer::import))
        .route("/servers/import/{export_id}", get(server_transfer::import_status))
        .route(
            "/servers/{id}/transfer",
            get(server_transfer::get_transfer).post(server_transfer::start_transfer),
        )
        .route("/servers/{id}/transfer/jobs/{job_id}/logs", get(server_transfer::read_logs))
        // Applications
        .route(
            "/applications",
            get(application::list_applications).post(application::create_application),
        )
        .route("/applications/search", get(application::search))
        .route(
            "/applications/{id}/ci-tokens",
            get(ci_token::list_ci_tokens).post(ci_token::create_ci_token),
        )
        .route("/applications/{id}/ci-tokens/{token_id}", delete(ci_token::revoke_ci_token))
        .route("/applications/{id}/detect-preset", post(preset::detect_preset))
        .route("/ci/images", post(ci_token::register_image))
        .route(
            "/applications/{id}",
            get(application::get_application)
                .patch(application::update_application)
                .delete(application::delete_application),
        )
        .route("/applications/{id}/traffic", get(traffic::application_traffic))
        // The health monitor of an application (OBS-023): its policy, and its checks.
        .route(
            "/applications/{id}/health-monitor",
            get(app_health::status).put(app_health::update).delete(app_health::remove),
        )
        .route("/applications/{id}/health-monitor/results", get(app_health::results))
        .route("/applications/{id}/deploy", post(application::deploy))
        .route("/applications/{id}/stop", post(application::stop))
        .route("/applications/{id}/start", post(application::start))
        .route("/applications/{id}/pause", post(application::pause))
        .route("/applications/{id}/unpause", post(application::unpause))
        .route("/applications/{id}/redeploy", post(application::redeploy))
        .route("/applications/{id}/reload", post(application::reload))
        // The servers an application deploys to (RUN-025): `DELETE
        // /applications/{id}?server_id=` removes one of them.
        .route(
            "/applications/{id}/servers",
            get(application::list_servers).post(application::add_server),
        )
        .route("/applications/{id}/environment", get(application::get_environment))
        .route("/applications/{id}/save-environment", post(application::save_environment))
        // The variables of an application one by one (P15.S02): list, add,
        // change, remove, bulk, paste as `.env` and export as `.env`.
        .route(
            "/applications/{id}/env-vars",
            get(env_vars::list_application).post(env_vars::create_application),
        )
        .route("/applications/{id}/env-vars/bulk", post(env_vars::bulk_application))
        .route("/applications/{id}/env-vars/import", post(env_vars::import_application))
        .route("/applications/{id}/env-vars/export", get(env_vars::export_application))
        .route("/applications/{id}/env-vars/prefill", post(preset::prefill_application_env))
        .route(
            "/applications/{id}/env-vars/{var_id}",
            patch(env_vars::update_application_variable)
                .delete(env_vars::delete_application_variable),
        )
        .route("/applications/{id}/save-build-type", post(application::save_build_type))
        .route("/applications/{id}/save-github-provider", post(application::save_github_provider))
        .route("/applications/{id}/save-gitlab-provider", post(application::save_gitlab_provider))
        .route(
            "/applications/{id}/save-bitbucket-provider",
            post(application::save_bitbucket_provider),
        )
        .route("/applications/{id}/save-gitea-provider", post(application::save_gitea_provider))
        .route("/applications/{id}/save-azure-provider", post(application::save_azure_provider))
        .route("/applications/{id}/save-docker-provider", post(application::save_docker_provider))
        .route("/applications/{id}/save-git-provider", post(application::save_git_provider))
        .route(
            "/applications/{id}/save-dockerfile-provider",
            post(application::save_dockerfile_provider),
        )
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
        // Manual webhook secrets (P10.S04, GIT-014)
        .route("/applications/{id}/manual-webhook", get(manual_webhook::manual_webhooks))
        .route(
            "/applications/{id}/manual-webhook/{host}",
            put(manual_webhook::set_manual_webhook_secret)
                .delete(manual_webhook::delete_manual_webhook_secret),
        )
        .route(
            "/applications/{id}/traefik-config",
            get(application::read_traefik_config).put(application::update_traefik_config),
        )
        .route("/applications/{id}/monitoring", get(application::read_app_monitoring))
        .route("/applications/{id}/logs", get(application::read_logs))
        .route("/applications/{id}/move", post(application::move_application))
        .route("/applications/{id}/clone", post(transfer::clone_application))
        .route("/applications/{id}/move-server", post(transfer::move_application_server))
        .route(
            "/applications/{id}/dependencies",
            get(dependencies::list_application).post(dependencies::add_application),
        )
        .route(
            "/applications/{id}/dependencies/{dependency_id}",
            delete(dependencies::remove_application),
        )
        // One-click nginx demo (apps-builds task 12)
        .route("/applications/nginx-quickstart", post(application::deploy_nginx_quickstart))
        .route("/applications/adopt", post(adopt::adopt_container))
        .route("/applications/image-update/run", post(image_update::run_now))
        .route("/applications/{id}/preview-deploy", post(preview_deployment::preview_deploy))
        .route("/applications/{id}/previews", post(preview_deployment::create_preview))
        .route(
            "/applications/{id}/preview-deploy/{preview_id}",
            delete(preview_deployment::destroy_preview_deploy),
        )
        .route(
            "/applications/{id}/preview-deploy/{preview_id}/redeploy",
            post(preview_deployment::redeploy_preview_deploy),
        )
        .route("/applications/{id}/patches", get(patch::list_application_patches))
        .route("/applications/{id}/patches/ensure-repo", post(patch::ensure_application_repo))
        .route(
            "/applications/{id}/patches/repo-directories",
            get(patch::read_application_repo_directories),
        )
        .route("/applications/{id}/patches/repo-file", get(patch::read_application_repo_file))
        .route("/applications/{id}/patches/save-file", post(patch::save_application_file_as_patch))
        .route(
            "/applications/{id}/patches/mark-deletion",
            post(patch::mark_application_file_for_deletion),
        )
        // Compose
        .route("/compose", get(compose::list_composes).post(compose::create_compose))
        .route("/compose/search", get(compose::search))
        .route("/compose/discover", get(compose_discovery::discover))
        .route("/compose/adopt", post(compose_discovery::adopt_project))
        .route(
            "/compose/{id}",
            get(compose::get_compose)
                .patch(compose::update_compose)
                .delete(compose::delete_compose),
        )
        .route("/compose/{id}/traffic", get(traffic::compose_traffic))
        .route("/compose/{id}/deploy", post(compose::deploy))
        .route("/compose/{id}/stop", post(compose::stop))
        .route("/compose/{id}/start", post(compose::start))
        .route("/compose/{id}/pause", post(compose::pause))
        .route("/compose/{id}/unpause", post(compose::unpause))
        .route("/compose/{id}/services/{service}/start", post(compose::start_service))
        .route("/compose/{id}/services/{service}/stop", post(compose::stop_service))
        .route("/compose/{id}/services/{service}/restart", post(compose::restart_service))
        .route("/compose/{id}/services/{service}/run", post(compose::run_service))
        .route("/compose/{id}/databases", get(compose_databases::list_service_databases))
        .route(
            "/compose/{id}/databases/{service}/backup",
            post(compose_databases::schedule_service_database_backup),
        )
        .route("/compose/{id}/commit", post(compose::commit))
        .route("/compose/{id}/redeploy", post(compose::redeploy))
        .route("/compose/{id}/cancel-deployment", post(compose::cancel_deployment))
        .route("/compose/{id}/clean-queues", post(compose::clean_queues))
        .route("/compose/{id}/clear-deployments", post(compose::clear_deployments))
        .route("/compose/{id}/kill-build", post(compose::kill_build))
        .route("/compose/{id}/refresh-token", post(compose::refresh_token))
        .route("/compose/{id}/disconnect-git-provider", post(compose::disconnect_git_provider))
        .route("/compose/{id}/logs", get(compose::read_logs))
        .route("/compose/{id}/move", post(compose::move_compose))
        .route("/compose/{id}/clone", post(transfer::clone_compose))
        .route("/compose/{id}/move-server", post(transfer::move_compose_server))
        .route("/compose/{id}/move-stateless", post(transfer::move_compose_stateless))
        .route(
            "/compose/{id}/dependencies",
            get(dependencies::list_compose).post(dependencies::add_compose),
        )
        .route("/compose/{id}/dependencies/{dependency_id}", delete(dependencies::remove_compose))
        .route("/compose/{id}/load-services", get(compose::load_services))
        .route("/compose/{id}/load-mounts", get(compose::load_mounts_by_service))
        .route("/compose/{id}/fetch-source-type", get(compose::fetch_source_type))
        .route("/compose/{id}/converted-compose", get(compose::get_converted_compose))
        .route("/compose/{id}/randomize", post(compose::randomize_compose))
        .route("/compose/{id}/isolated-deployment", post(compose::isolated_deployment))
        .route("/compose/{id}/default-command", get(compose::get_default_command))
        .route("/compose/{id}/environment", get(compose::get_environment))
        .route("/compose/{id}/save-environment", post(compose::save_environment))
        // The variables of a compose one by one (P15.S02).
        .route("/compose/{id}/env-vars", get(env_vars::list_compose).post(env_vars::create_compose))
        .route("/compose/{id}/env-vars/bulk", post(env_vars::bulk_compose))
        .route("/compose/{id}/env-vars/import", post(env_vars::import_compose))
        .route("/compose/{id}/env-vars/export", get(env_vars::export_compose))
        .route("/compose/{id}/env-vars/prefill", post(preset::prefill_compose_env))
        .route(
            "/compose/{id}/env-vars/{var_id}",
            patch(env_vars::update_compose_variable).delete(env_vars::delete_compose_variable),
        )
        .route("/compose/{id}/patches", get(patch::list_compose_patches))
        .route("/compose/{id}/patches/ensure-repo", post(patch::ensure_compose_repo))
        .route("/compose/{id}/patches/repo-directories", get(patch::read_compose_repo_directories))
        .route("/compose/{id}/patches/repo-file", get(patch::read_compose_repo_file))
        .route("/compose/{id}/patches/save-file", post(patch::save_compose_file_as_patch))
        .route("/compose/{id}/patches/mark-deletion", post(patch::mark_compose_file_for_deletion))
        .route("/compose/templates", get(compose::templates))
        .route("/compose/templates/tags", get(compose::get_tags))
        .route("/compose/templates/refresh", post(compose::refresh_templates))
        .route("/compose/templates/process", post(compose::process_template))
        .route("/compose/templates/preview", post(compose::preview_template))
        .route("/compose/templates/deploy", post(compose::deploy_template))
        .route("/compose/templates/generated-values", post(compose::template_generated_values))
        .route("/compose/import", post(compose::import_compose))
        // AI compose suggestions (compose-templates task 10)
        .route("/compose/ai/suggest", post(compose::ai_suggest))
        .route("/compose/ai/deploy", post(compose::ai_deploy))
        // Deployments
        .route("/deployments", get(deployment::list_deployments))
        .route("/deployments/queue", get(deployment::queue_list))
        // Task history and saved tasks (JOB-017, JOB-018)
        .route("/tasks", get(task::list_tasks))
        .route("/tasks/{id}", get(task::get_task))
        .route("/tasks/{id}/cancel", post(task::cancel_task))
        .route("/task-templates", get(task::list_templates).post(task::create_template))
        .route("/task-templates/{id}", get(task::get_template).delete(task::delete_template))
        .route("/task-templates/{id}/run", post(task::run_template))
        // Builds as a resource (BLD-019, BLD-020, BLD-021, BLD-023)
        // Builders: the machines builds run on (BLD-022)
        .route("/builders", get(builder::list_builders).post(builder::create_builder))
        .route(
            "/builders/{id}",
            get(builder::get_builder)
                .patch(builder::update_builder)
                .delete(builder::delete_builder),
        )
        .route("/builds", get(build::list_builds).post(build::create_build))
        .route(
            "/builds/{id}",
            get(build::get_build).patch(build::update_build).delete(build::delete_build),
        )
        .route("/builds/{id}/deploy", post(build::deploy_build))
        .route("/builds/{id}/versions", get(build::list_versions))
        .route("/builds/{id}/stats", get(build::monthly_stats))
        .route("/builds/{id}/runs/{job_id}/logs", get(build::read_run_logs))
        .route("/deployments/type/{type}", get(deployment::list_by_type))
        .route("/deployments/centralized", get(deployment::list_centralized))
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
        .route("/docker/containers/{id}/pause", post(docker::pause_container))
        .route("/docker/containers/{id}/unpause", post(docker::unpause_container))
        .route("/docker/containers/{id}/kill", post(docker::kill_container))
        // Containers by app name, by label, and of an application or a compose
        // stack (DCK-004).
        .route("/docker/containers/by-app-name", get(docker::get_containers_by_app_name))
        .route("/docker/containers/by-app-label", get(docker::get_containers_by_app_label))
        .route("/docker/containers/stack/{app_name}", get(docker::get_stack_containers))
        .route("/docker/containers/service/{app_name}", get(docker::get_service_containers))
        .route("/docker/images", get(docker::list_images))
        .route("/docker/networks", get(docker::list_networks))
        .route("/docker/volumes", get(docker::list_volumes))
        // Docker image ops + build cache (apps-builds task 13; maps to
        // upstream docker-image.ts / docker-disk-usage.ts)
        .route("/docker/image-config", get(docker_image::get_image_config))
        .route("/docker/images/remove", post(docker_image::remove_image))
        .route("/docker/build-cache", get(docker_image::get_build_cache))
        // The layers of an image, and the build cache removed (DCK-018).
        .route("/docker/image-history", get(docker_image::get_image_history))
        .route("/docker/buildx/prune", post(docker_image::prune_buildx))
        .route("/docker/events", get(docker::get_events))
        .route("/docker/health", get(docker::server_health))
        .route("/docker/containers/{id}/files", get(docker::explore_container_list))
        .route(
            "/docker/containers/{id}/file",
            get(docker::explore_container_read)
                .put(docker::explore_container_write)
                .delete(docker::explore_container_delete),
        )
        .route("/docker/volumes/{name}/config", get(docker::get_volume_config))
        .route("/docker/volumes/{name}/size", get(docker::get_volume_size))
        .route("/docker/volumes/{name}", delete(docker::delete_volume))
        // The file browser of a volume (DCK-007).
        .route("/docker/volumes/{name}/files", get(docker::explore_volume_list))
        .route(
            "/docker/volumes/{name}/file",
            get(docker::explore_volume_read)
                .put(docker::explore_volume_write)
                .delete(docker::explore_volume_delete),
        )
        .route("/networks", get(network::list_networks).post(network::create_network))
        .route("/networks/sync", post(network::sync_networks))
        .route("/networks/resync", post(network::resync_networks))
        .route("/networks/import/{name}", post(network::import_network))
        .route("/networks/prune", post(network::prune_networks))
        .route("/networks/{id}", get(network::inspect_network).delete(network::remove_network))
        // A network again from its row, and a container attached to or detached
        // from one (DCK-011).
        .route("/networks/{id}/recreate", post(network::recreate_network))
        .route("/networks/{id}/connect", post(network::connect_network))
        .route("/networks/{id}/disconnect", post(network::disconnect_network))
        .route("/overview", get(overview::overview))
        // The three views of the overview (OBS-020): every service, the
        // history of backups, and every domain with what it serves.
        .route("/overview/services", get(overview::services))
        .route("/overview/backups", get(overview::backups))
        .route("/overview/domains", get(overview::domains))
        // Domains
        .route("/domains", get(domain::list_domains).post(domain::create_domain))
        .route("/domains/detect-cdn", get(domain::detect_cdn_provider))
        .route("/domains/validate", get(domain::validate_domain))
        .route("/domains/traefik-me/can-generate", get(domain::can_generate_traefik_me_domains))
        .route("/domains/traefik-me/generate", post(domain::generate_traefik_me_domain_route))
        // Switch a domain on and off; a disabled one answers 404 (DOM-007).
        .route("/domains/{id}/toggle", post(domain::toggle_domain))
        // The domain the others of its application send their requests to
        // (DOM-018).
        .route(
            "/domains/{id}/primary",
            post(domain::set_primary_domain).delete(domain::unset_primary_domain),
        )
        // The Cloudflare Domain Connect URL for the record of a host (DNS-007).
        .route("/domains/{id}/domain-connect", get(managed_dns::domain_connect_url))
        .route(
            "/domains/{id}",
            get(domain::get_domain).patch(domain::update_domain).delete(domain::delete_domain),
        )
        // DNS providers (proxy-domains task 6)
        .route(
            "/dns-providers",
            get(dns_provider::list_dns_providers).post(dns_provider::create_dns_provider),
        )
        .route(
            "/dns-providers/{id}",
            get(dns_provider::get_dns_provider)
                .patch(dns_provider::update_dns_provider)
                .delete(dns_provider::delete_dns_provider),
        )
        .route(
            "/dns-providers/{id}/test-connection",
            post(dns_provider::test_dns_provider_connection),
        )
        .route("/dns-providers/{id}/zones", get(dns_provider::list_dns_zones))
        // The zones a provider's token reaches, and the records Oxploy made in
        // them (DNS-006, DNS-003; P09.S08).
        .route("/dns-providers/{id}/sync-zones", post(managed_dns::sync_dns_zones))
        .route("/dns-providers/{id}/managed-dns", get(managed_dns::get_managed_dns))
        .route("/dns-providers/{id}/records/{record_id}", patch(managed_dns::update_dns_record))
        .route(
            "/dns-providers/{id}/records",
            get(dns_provider::list_dns_records)
                .post(dns_provider::create_dns_record)
                .delete(dns_provider::delete_dns_record),
        )
        // Vault providers (proxy-domains task 9)
        .route(
            "/vault-providers",
            get(vault_provider::list_vault_providers).post(vault_provider::create_vault_provider),
        )
        .route(
            "/vault-providers/{id}",
            get(vault_provider::get_vault_provider)
                .patch(vault_provider::update_vault_provider)
                .delete(vault_provider::delete_vault_provider),
        )
        .route(
            "/vault-providers/{id}/test-connection",
            post(vault_provider::test_vault_provider_connection),
        )
        .route("/vault-providers/{id}/secrets", get(vault_provider::list_vault_secret_names))
        // The vault provider an application or a compose is linked to (P15.S05)
        .route(
            "/applications/{id}/secret-manager",
            get(secret_manager::get_application)
                .put(secret_manager::put_application)
                .delete(secret_manager::delete_application),
        )
        .route(
            "/applications/{id}/secret-manager/secrets",
            get(secret_manager::secrets_application),
        )
        .route("/applications/{id}/secret-manager/import", post(secret_manager::import_application))
        .route(
            "/compose/{id}/secret-manager",
            get(secret_manager::get_compose)
                .put(secret_manager::put_compose)
                .delete(secret_manager::delete_compose),
        )
        .route("/compose/{id}/secret-manager/secrets", get(secret_manager::secrets_compose))
        .route("/compose/{id}/secret-manager/import", post(secret_manager::import_compose))
        // Certificates
        .route(
            "/certificates",
            get(certificate::list_certificates).post(certificate::upload_certificate),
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
        .route("/registry/{id}/test-connection", post(registry::test_registry_connection))
        // SSH Keys
        .route("/ssh-keys", get(ssh_key::list_ssh_keys).post(ssh_key::create_ssh_key))
        .route("/ssh-keys/generate", post(ssh_key::generate_ssh_key))
        .route(
            "/ssh-keys/{id}",
            get(ssh_key::get_ssh_key)
                .patch(ssh_key::update_ssh_key)
                .delete(ssh_key::delete_ssh_key),
        )
        // API Keys
        .route("/api-keys", get(api_key::list_api_keys).post(api_key::create_api_key))
        .route("/api-keys/check-expiry", post(api_key::check_api_key_expiry))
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
        .route("/notifications/email-providers", get(notification::get_email_providers))
        // Alert history (P13.S04, NTF-029)
        .route("/notifications/alerts", get(notification_alerts::list_alerts))
        .route("/notifications/alerts/{id}", get(notification_alerts::get_alert))
        .route("/notifications/alerts/{id}/close", post(notification_alerts::close_alert))
        // Event routing rules and coverage report (P13.S04, NTF-031)
        .route(
            "/notifications/routes",
            get(notification_alerts::list_routes).post(notification_alerts::create_route),
        )
        .route(
            "/notifications/routes/{id}",
            get(notification_alerts::get_route)
                .patch(notification_alerts::update_route)
                .delete(notification_alerts::delete_route),
        )
        .route("/notifications/routing/coverage", get(notification_alerts::routing_coverage))
        // Weekly digest settings, preview, and manual trigger (P13.S04, NTF-030)
        .route(
            "/notifications/digest/settings",
            get(notification_alerts::get_digest_settings)
                .patch(notification_alerts::update_digest_settings),
        )
        .route("/notifications/digest/preview", get(notification_alerts::preview_weekly_digest))
        .route("/notifications/digest/send", post(notification_alerts::send_weekly_digest_now))
        .route(
            "/notifications/{id}",
            get(notification::get_notification)
                .patch(notification::update_notification)
                .delete(notification::delete_notification),
        )
        .route("/notifications/{id}/test", post(notification::test_notification))
        // Test every channel at once (notifications-git task 10 / B17)
        .route("/notifications/test-all", post(notification::test_all_notifications))
        // Per-channel notification CRUD
        .route("/notifications/slack", post(notification::create_slack))
        .route("/notifications/slack/{id}", patch(notification::update_slack))
        .route("/notifications/slack/{id}/test", post(notification::test_slack))
        .route("/notifications/discord", post(notification::create_discord))
        .route("/notifications/discord/{id}", patch(notification::update_discord))
        .route("/notifications/discord/{id}/test", post(notification::test_discord))
        .route("/notifications/telegram", post(notification::create_telegram))
        .route(
            "/notifications/telegram/{id}",
            get(notification::get_telegram).patch(notification::update_telegram),
        )
        .route("/notifications/telegram/{id}/test", post(notification::test_telegram))
        .route("/notifications/email", post(notification::create_email))
        .route("/notifications/email/{id}", patch(notification::update_email))
        .route("/notifications/email/{id}/test", post(notification::test_email))
        .route("/notifications/resend", post(notification::create_resend))
        .route("/notifications/resend/{id}", patch(notification::update_resend))
        .route("/notifications/resend/{id}/test", post(notification::test_resend))
        .route("/notifications/gotify", post(notification::create_gotify))
        .route("/notifications/gotify/{id}", patch(notification::update_gotify))
        .route("/notifications/gotify/{id}/test", post(notification::test_gotify))
        .route("/notifications/ntfy", post(notification::create_ntfy))
        .route("/notifications/ntfy/{id}", patch(notification::update_ntfy))
        .route("/notifications/ntfy/{id}/test", post(notification::test_ntfy))
        .route("/notifications/mattermost", post(notification::create_mattermost))
        .route("/notifications/mattermost/{id}", patch(notification::update_mattermost))
        .route("/notifications/mattermost/{id}/test", post(notification::test_mattermost))
        .route("/notifications/pushover", post(notification::create_pushover))
        .route("/notifications/pushover/{id}", patch(notification::update_pushover))
        .route("/notifications/pushover/{id}/test", post(notification::test_pushover))
        .route("/notifications/custom", post(notification::create_custom))
        .route("/notifications/custom/{id}", patch(notification::update_custom))
        .route("/notifications/custom/{id}/test", post(notification::test_custom))
        .route("/notifications/lark", post(notification::create_lark))
        .route("/notifications/lark/{id}", patch(notification::update_lark))
        .route("/notifications/lark/{id}/test", post(notification::test_lark))
        .route("/notifications/teams", post(notification::create_teams))
        .route("/notifications/teams/{id}", patch(notification::update_teams))
        .route("/notifications/teams/{id}/test", post(notification::test_teams))
        // Backups
        .route("/backups", get(backup::list_backups).post(backup::create_backup))
        .route(
            "/backups/{id}",
            get(backup::get_backup).patch(backup::update_backup).delete(backup::delete_backup),
        )
        .route("/backups/{id}/restore", post(backup::restore_backup))
        .route("/backups/{id}/restore-with-logs", post(backup::restore_with_logs))
        .route("/backups/{id}/restore-plan", get(backup::restore_plan))
        .route("/backups/{id}/files", get(backup::list_backup_files))
        .route("/backups/{id}/download-url", get(backup::download_url))
        .route("/backups/{id}/executions", get(backup::list_backup_executions))
        .route("/backups/{id}/manual/postgres", post(backup::manual_backup_postgres))
        .route("/backups/{id}/manual/mysql", post(backup::manual_backup_mysql))
        .route("/backups/{id}/manual/mariadb", post(backup::manual_backup_mariadb))
        .route("/backups/{id}/manual/mongo", post(backup::manual_backup_mongo))
        .route("/backups/{id}/manual/libsql", post(backup::manual_backup_libsql))
        .route("/backups/{id}/manual/clickhouse", post(backup::manual_backup_clickhouse))
        .route("/backups/{id}/manual/sqlite", post(backup::manual_backup_sqlite))
        .route("/backups/{id}/manual/postgis", post(backup::manual_backup_postgis))
        .route("/backups/{id}/manual/timescaledb", post(backup::manual_backup_timescaledb))
        .route("/backups/{id}/manual/compose", post(backup::manual_backup_compose))
        .route("/backups/{id}/manual/webserver", post(backup::manual_backup_webserver))
        .route(
            "/backups/{id}/manual/service-database",
            post(backup::manual_backup_service_database),
        )
        .route("/backups/{id}/restore/compose", post(backup::restore_compose_volume))
        .route("/backups/{id}/restore/webserver", post(backup::restore_webserver))
        .route("/backups/{id}/restore/clickhouse", post(backup::restore_clickhouse))
        .route("/backups/{id}/restore/sqlite", post(backup::restore_sqlite))
        // Schedules
        .route("/schedules", get(schedule::list_schedules).post(schedule::create_schedule))
        .route(
            "/schedules/{id}",
            get(schedule::get_schedule)
                .patch(schedule::update_schedule)
                .delete(schedule::delete_schedule),
        )
        .route("/schedules/{id}/run", post(schedule::run_schedule_manually))
        // The history of the runs of a schedule (OBS-022).
        .route("/schedules/{id}/executions", get(schedule::list_executions))
        // Automation (P20): procedures, scripted actions, automation
        // schedules, repos, resource syncs, signed webhooks, batch runs
        // and config-as-code export/import/copy.
        .route(
            "/automation/procedures",
            get(automation::list_procedures).post(automation::create_procedure),
        )
        .route(
            "/automation/procedures/{id}",
            get(automation::get_procedure)
                .patch(automation::update_procedure)
                .delete(automation::delete_procedure),
        )
        .route("/automation/procedures/{id}/run", post(automation::run_procedure))
        .route("/automation/actions", get(automation::list_actions).post(automation::create_action))
        .route(
            "/automation/actions/{id}",
            get(automation::get_action)
                .patch(automation::update_action)
                .delete(automation::delete_action),
        )
        .route("/automation/actions/{id}/run", post(automation::run_action))
        .route("/automation/runs", get(automation::list_runs))
        .route("/automation/runs/{id}", get(automation::get_run))
        .route("/automation/runs/{id}/cancel", post(automation::cancel_run))
        .route("/automation/batch/preview", post(automation::batch_preview))
        .route("/automation/batch/run", post(automation::batch_run))
        .route(
            "/automation/schedules",
            get(automation::list_automation_schedules).post(automation::create_automation_schedule),
        )
        .route(
            "/automation/schedules/{id}",
            patch(automation::update_automation_schedule)
                .delete(automation::delete_automation_schedule),
        )
        .route("/automation/repos", get(automation::list_repos).post(automation::create_repo))
        .route(
            "/automation/repos/{id}",
            patch(automation::update_repo).delete(automation::delete_repo),
        )
        .route("/automation/repos/{id}/run", post(automation::run_repo))
        .route("/automation/syncs", get(automation::list_syncs).post(automation::create_sync))
        .route(
            "/automation/syncs/{id}",
            patch(automation::update_sync).delete(automation::delete_sync),
        )
        .route("/automation/syncs/{id}/preview", post(automation::preview_sync))
        .route("/automation/syncs/{id}/apply", post(automation::apply_sync))
        .route("/automation/syncs/{id}/commit-back", post(automation::commit_back_sync))
        .route("/automation/syncs/{id}/run", post(automation::run_sync))
        .route(
            "/automation/webhooks",
            get(automation::list_webhooks).post(automation::create_webhook),
        )
        .route("/automation/webhooks/{id}", delete(automation::delete_webhook))
        .route("/config/export", post(automation::export_config))
        .route("/config/import", post(automation::import_config))
        .route("/config/copy", post(automation::copy_config))
        .route("/config/types", get(automation::config_types))
        // Settings
        .route("/settings", get(settings::get_settings).patch(settings::update_settings))
        .route(
            "/settings/instance-variables",
            get(instance_variable::list).post(instance_variable::create),
        )
        .route(
            "/settings/instance-variables/{id}",
            patch(instance_variable::update).delete(instance_variable::delete),
        )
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
        // Where the panel answers: its domain, the nip.io name it is offered
        // at without one, and the addresses it was reached at before
        // (DOM-015, DOM-017).
        .route(
            "/settings/panel-domain",
            get(panel_domain::get_panel_domain).post(panel_domain::set_panel_domain),
        )
        .route("/settings/panel-domain/{host}", delete(panel_domain::remove_panel_address))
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
            get(settings::read_traefik_file)
                .post(settings::update_traefik_file)
                .delete(settings::delete_traefik_file),
        )
        .route("/settings/traefik-directories", get(settings::read_directories))
        .route(
            "/settings/traefik-ports",
            get(settings::get_traefik_ports).post(settings::update_traefik_ports),
        )
        .route("/settings/version", get(settings::get_oxploy_version))
        .route("/settings/feature-maturity", get(feature_maturity::get_feature_maturity))
        .route("/settings/proxy-version/check", post(proxy_ops::check_proxy_versions))
        .route("/settings/certificates/check-expiry", post(acme::check_certificate_expiry))
        .route("/settings/update-data", post(update::get_update_data))
        .route("/settings/update-server", post(update::update_server))
        .route("/settings/update-status", get(update::get_update_status))
        .route("/settings/changelog", get(update::get_changelog))
        .route(
            "/settings/auto-update",
            get(update::get_auto_update).put(update::update_auto_update),
        )
        // J-37 probe exemption (reasoned): GET-only, performs a single DB
        // ping and returns no state or secrets — same probe convention as
        // /health. Left without its own governor because it shares the
        // authenticated settings router (and its 10 MiB body limit); the
        // lenient /health limit above covers the public probe surface.
        .route("/settings/health", get(settings::health_check))
        .route("/settings/infrastructure-health", get(settings::check_infrastructure_health))
        .route("/settings/gpu/setup", post(settings::setup_gpu))
        .route("/settings/gpu/status", get(settings::check_gpu_status))
        .route("/settings/cloud", get(settings::is_cloud))
        .route("/settings/release-tag", get(settings::get_release_tag))
        .route("/settings/cloud-ips", get(settings::get_cloud_ips))
        .route(
            "/settings/builds-concurrency",
            get(settings::get_builds_concurrency).post(settings::update_builds_concurrency),
        )
        .route(
            "/settings/deployment-queue-limit",
            get(settings::get_deployment_queue_limit)
                .post(settings::update_deployment_queue_limit)
                .patch(settings::patch_deployment_queue_limit),
        )
        .route("/settings/requests/active", get(settings::have_activate_requests))
        .route("/settings/requests/toggle", post(settings::toggle_requests))
        .route("/settings/stats-logs", get(settings::read_stats_logs))
        .route("/settings/stats", get(settings::read_stats))
        .route(
            "/settings/log-cleanup",
            get(settings::get_log_cleanup_status).post(settings::update_log_cleanup),
        )
        .route("/settings/openapi", get(settings::get_open_api_document))
        .route(
            "/settings/registration",
            get(settings::get_registration_settings).put(settings::set_registration_settings),
        )
        .route(
            "/settings/passkeys",
            get(settings::get_passkey_settings).put(settings::set_passkey_settings),
        )
        .route(
            "/settings/step-up",
            get(step_up::get_step_up_settings).put(step_up::set_step_up_settings),
        )
        // Whether the MCP server exposes write tools (PLT-017, P16.S06)
        .route("/settings/mcp", get(mcp::get_mcp_settings).put(mcp::set_mcp_settings))
        .route(
            "/settings/api-ip-allowlist",
            get(settings::get_api_ip_allowlist).put(settings::set_api_ip_allowlist),
        )
        .route("/settings/oauth", get(oauth_settings::list_providers))
        .route(
            "/settings/oauth/{provider}",
            get(oauth_settings::get_provider)
                .put(oauth_settings::upsert_provider)
                .delete(oauth_settings::delete_provider),
        )
        // Monitoring
        .route("/monitoring/host", get(monitoring::host_stats))
        .route("/monitoring/fleet", get(metrics::fleet))
        .route("/monitoring/alert-thresholds", get(monitoring::get_alert_thresholds))
        .route("/monitoring/alert-thresholds", put(monitoring::update_alert_thresholds))
        .route("/monitoring/test-alert", post(monitoring::test_alert))
        .route("/monitoring/access-logs", get(monitoring::get_access_logs))
        .route("/monitoring/access-logs/summary", get(monitoring::get_access_logs_summary))
        // Admin
        // (admin/setup lives in the rate-limited public routes below)
        // User administration (auth-org task 8)
        .route("/admin/users/{id}/ban", post(admin::ban_user))
        .route("/admin/users/{id}/unban", post(admin::unban_user))
        .route("/admin/users/{id}/force-password-reset", post(admin::force_password_reset))
        .route("/admin/users/{id}/sign-out", post(admin::sign_out_user))
        .route("/admin/users/{id}/sso-identities", get(admin::list_sso_identities))
        .route("/admin/users/{id}/sso-identities/{identity_id}", delete(admin::unlink_sso_identity))
        .route("/admin/users/{id}/impersonate", post(admin::impersonate_user))
        .route("/admin/impersonation/stop", post(admin::stop_impersonation))
        // AI gateway (P26 AIX-001)
        .route(
            "/projects/{id}/ai-gateway/providers",
            get(ai_gateway::list_providers).post(ai_gateway::create_provider),
        )
        .route(
            "/projects/{id}/ai-gateway/providers/{provider_id}",
            delete(ai_gateway::delete_provider),
        )
        .route(
            "/projects/{id}/ai-gateway/keys",
            get(ai_gateway::list_keys).post(ai_gateway::create_key),
        )
        .route("/projects/{id}/ai-gateway/keys/{key_id}", delete(ai_gateway::delete_key))
        .route("/projects/{id}/ai-gateway/keys/{key_id}/usage", get(ai_gateway::key_usage))
        .route("/ai-gateway/v1/chat/completions", post(ai_gateway_proxy::v1_chat_completions))
        .route("/ai-gateway/v1/embeddings", post(ai_gateway_proxy::v1_embeddings))
        .route("/ai-gateway/v1/responses", post(ai_gateway_proxy::v1_responses))
        .route(
            "/ai-gateway/v1/messages",
            post(ai_gateway_proxy::v1_messages)
                .layer(DefaultBodyLimit::max(ai_gateway_proxy::MAX_MESSAGES_BODY)),
        )
        .route(
            "/ai-gateway/v1/messages/count_tokens",
            post(ai_gateway_proxy::v1_count_tokens)
                .layer(DefaultBodyLimit::max(ai_gateway_proxy::MAX_MESSAGES_BODY)),
        )
        // AI assistant / agents (P26 AIX-002/003/007/008/009)
        .route("/projects/{id}/ai-assistant/chat", post(ai_assistant::chat))
        .route("/projects/{id}/ai-assistant/actions", get(ai_assistant::list_actions))
        .route(
            "/projects/{id}/ai-assistant/actions/{action_id}/approve",
            post(ai_assistant::approve_action),
        )
        .route(
            "/projects/{id}/ai-assistant/actions/{action_id}/reject",
            post(ai_assistant::reject_action),
        )
        .route(
            "/projects/{id}/ai-assistant/skills",
            get(ai_assistant::list_skills).put(ai_assistant::upsert_skill),
        )
        .route("/projects/{id}/ai-assistant/setup", get(ai_assistant::setup_info))
        .route(
            "/projects/{id}/ai-agents/workflows",
            get(ai_agents::list_workflows).post(ai_agents::create_workflow),
        )
        .route(
            "/projects/{id}/ai-agents/workflows/{workflow_id}/runs",
            get(ai_agents::list_runs).post(ai_agents::run_workflow),
        )
        .route("/projects/{id}/ai-agents/runs/{run_id}", get(ai_agents::get_run))
        .route(
            "/projects/{id}/ai-agents/mcp-servers",
            get(ai_agents::list_mcp_servers).post(ai_agents::create_mcp_server),
        )
        .route(
            "/projects/{id}/ai-agents/mcp-servers/{server_id}/invoke",
            post(ai_agents::invoke_mcp_tool),
        )
        // Sandboxes (P26 AIX-004/005/006)
        .route(
            "/projects/{id}/sandboxes",
            get(sandboxes::list_sandboxes).post(sandboxes::create_sandbox),
        )
        .route("/projects/{id}/sandboxes/{sandbox_id}", get(sandboxes::get_sandbox))
        .route("/projects/{id}/sandboxes/{sandbox_id}/exec", post(sandboxes::exec_sandbox))
        .route("/projects/{id}/sandboxes/{sandbox_id}/stop", post(sandboxes::stop_sandbox))
        .route(
            "/projects/{id}/sandboxes/{sandbox_id}/files",
            get(sandboxes::list_files).put(sandboxes::write_file),
        )
        .route("/projects/{id}/sandboxes/{sandbox_id}/files/read", get(sandboxes::read_file))
        .route(
            "/projects/{id}/sandboxes/{sandbox_id}/snapshots",
            get(sandboxes::list_snapshots).post(sandboxes::create_snapshot),
        )
        .route(
            "/projects/{id}/sandboxes/{sandbox_id}/snapshots/{name}/restore",
            post(sandboxes::restore_snapshot),
        )
        .route("/projects/{id}/sandboxes/{sandbox_id}/preview", post(sandboxes::create_preview))
        .route("/sandbox-preview/{preview_id}/{token}", any(sandboxes::access_preview))
        .route("/sandbox-preview/{preview_id}/{token}/{*rest}", any(sandboxes::access_preview))
        // AI
        .route("/ai", get(ai::list_ai).post(ai::create_ai))
        .route("/ai/{id}", get(ai::get_ai).patch(ai::update_ai).delete(ai::delete_ai))
        .route("/ai/models", get(ai::get_ai_models))
        .route("/ai/test-connection", get(ai::test_ai_connection))
        .route("/ai/analyze-logs", post(ai::analyze_logs))
        .route("/ai/suggest-variants", post(ai::suggest_variants))
        .route("/ai/enabled", get(ai::list_enabled_ai))
        .route("/ai/custom-providers", get(ai::get_custom_providers).put(ai::save_custom_providers))
        // Cluster
        .route("/cluster/status", get(cluster::cluster_status))
        .route("/cluster/join", post(cluster::join_cluster))
        .route("/cluster/leave", post(cluster::leave_cluster))
        .route("/cluster/nodes", post(cluster::update_node))
        .route("/cluster/nodes/{node_id}", delete(cluster::remove_node))
        .route("/cluster/join-tokens", get(cluster::join_tokens))
        .route("/cluster/add-node", post(cluster::add_node))
        .route("/cluster/add-manager", post(cluster::add_manager))
        // Swarm
        .route("/swarm/services", get(swarm::list_swarm_services))
        .route("/swarm/nodes", get(swarm::list_swarm_nodes))
        .route("/swarm/deploy", post(swarm::deploy_swarm_service))
        .route("/swarm/nodes/{node_id}", get(swarm::get_node_info))
        .route("/swarm/nodes/{node_id}/apps", get(swarm::get_node_apps))
        .route("/swarm/apps/{service_id}", get(swarm::get_app_info))
        .route("/swarm/apps/{service_id}/stats", get(swarm::get_app_stats))
        // Services and tasks (DCK-020): one service, its removal, its tasks.
        .route(
            "/swarm/services/{name}",
            get(swarm_resources::inspect_service).delete(swarm_resources::remove_service),
        )
        .route("/swarm/services/{name}/tasks", get(swarm_resources::list_service_tasks))
        .route("/swarm/tasks", get(swarm_resources::list_tasks))
        .route("/swarm/tasks/{id}", get(swarm_resources::inspect_task))
        // Stacks: what a stack holds, and its removal (DCK-020).
        .route("/swarm/stacks", get(swarm_resources::list_stacks))
        .route(
            "/swarm/stacks/{name}",
            get(swarm_resources::inspect_stack).delete(swarm_resources::remove_stack),
        )
        // Secrets (DCK-019). Docker never gives the data back.
        .route(
            "/swarm/secrets",
            get(swarm_resources::list_secrets).post(swarm_resources::create_secret),
        )
        .route(
            "/swarm/secrets/{id}",
            get(swarm_resources::inspect_secret)
                .patch(swarm_resources::update_secret)
                .delete(swarm_resources::delete_secret),
        )
        .route("/swarm/secrets/{id}/rotate", post(swarm_resources::rotate_secret))
        // Configs (DCK-019).
        .route(
            "/swarm/configs",
            get(swarm_resources::list_configs).post(swarm_resources::create_config),
        )
        .route(
            "/swarm/configs/{id}",
            get(swarm_resources::inspect_config)
                .patch(swarm_resources::update_config)
                .delete(swarm_resources::delete_config),
        )
        .route("/swarm/configs/{id}/rotate", post(swarm_resources::rotate_config))
        // Tags
        .route("/tags", get(tag::list_tags).post(tag::create_tag))
        .route("/tags/{id}", get(tag::get_tag).patch(tag::update_tag).delete(tag::delete_tag))
        .route("/tags/{id}/assign", post(tag::assign_tag))
        .route("/tags/{id}/unassign", post(tag::unassign_tag))
        .route("/tags/{id}/bulk-assign", post(tag::bulk_assign_tag))
        // The resource-agnostic API (PLT-009, PLT-010, PLT-013): one deploy by resource id or
        // by tag, the list of what it takes, and one search.
        .route("/deploy", post(resources::deploy))
        .route("/resources", get(resources::list_resources))
        .route("/search", get(resources::search))
        // Git Providers
        .route(
            "/git-providers",
            get(git_provider::list_git_providers).post(git_provider::create_git_provider),
        )
        .route(
            "/git-providers/{id}",
            get(git_provider::get_git_provider)
                .patch(git_provider::update_git_provider)
                .delete(git_provider::delete_git_provider),
        )
        .route("/git-providers/{id}/test", post(git_provider::test_git_provider))
        .route("/git-providers/{id}/toggle-share", post(git_provider::toggle_share))
        // The webhook delivery history (P10.S05, GIT-019)
        .route("/webhook-deliveries", get(webhook_delivery::list_webhook_deliveries))
        // GitHub
        .route("/github/installations", get(github::list_github_installations))
        .route("/github/repositories", get(github::list_repositories))
        .route("/github/{id}/branches", get(github::list_branches))
        // A file of a repository, for a form to find what it holds (GIT-020)
        .route("/github/{id}/file", get(github::read_file))
        // The GitHub account of a provider (P10.S06, GIT-022)
        .route(
            "/github/{id}/account",
            get(git_provider_account::read)
                .post(git_provider_account::create)
                .patch(git_provider_account::update)
                .delete(git_provider_account::delete),
        )
        // GitHub App manifest flow (P10.S02)
        .route("/github/{id}/manifest", post(github_manifest::start_manifest))
        .route("/github/{id}/manifest/install", get(github_manifest::install_url))
        .route("/github/{id}/permissions", get(github_manifest::app_permissions))
        .route("/github/manifest/{id}/callback", get(github_manifest::manifest_callback))
        .route("/github/manifest/{id}/installed", get(github_manifest::manifest_installed))
        .route("/github/refresh-token", post(github::refresh_github_token))
        // What a git URL is (P10.S04, GIT-015)
        .route("/repositories/detect", get(repository_detect::detect_repository))
        // GitLab
        .route("/gitlab/repositories", get(gitlab::list_repositories))
        .route("/gitlab/{id}/branches", get(gitlab::list_branches))
        .route("/gitlab/{id}/file", get(gitlab::read_file))
        // The GitLab account of a provider (P10.S06, GIT-022)
        .route(
            "/gitlab/{id}/account",
            get(git_provider_account::read)
                .post(git_provider_account::create)
                .patch(git_provider_account::update)
                .delete(git_provider_account::delete),
        )
        .route("/gitlab/access-token", post(gitlab::get_access_token))
        .route("/gitlab/refresh-token", post(gitlab::refresh_token))
        // Bitbucket
        .route("/bitbucket/repositories", get(bitbucket::list_repositories))
        .route("/bitbucket/{id}/branches", get(bitbucket::list_branches))
        .route("/bitbucket/{id}/file", get(bitbucket::read_file))
        // The Bitbucket account of a provider (P10.S06, GIT-022)
        .route(
            "/bitbucket/{id}/account",
            get(git_provider_account::read)
                .post(git_provider_account::create)
                .patch(git_provider_account::update)
                .delete(git_provider_account::delete),
        )
        .route("/bitbucket/access-token", post(bitbucket::get_access_token))
        .route("/bitbucket/refresh-token", post(bitbucket::refresh_token))
        .route("/azure/{id}/projects", get(azure::list_projects))
        .route("/azure/{id}/repositories", get(azure::list_repositories))
        .route("/azure/{id}/branches", get(azure::list_branches))
        .route("/azure/{id}/file", get(azure::read_file))
        .route(
            "/azure/{id}/account",
            get(git_provider_account::read)
                .post(git_provider_account::create)
                .patch(git_provider_account::update)
                .delete(git_provider_account::delete),
        )
        // Gitea
        .route("/gitea/repositories", get(gitea::list_repositories))
        .route("/gitea/{id}/branches", get(gitea::list_branches))
        .route("/gitea/{id}/file", get(gitea::read_file))
        // The Gitea account of a provider (P10.S06, GIT-022)
        .route(
            "/gitea/{id}/account",
            get(git_provider_account::read)
                .post(git_provider_account::create)
                .patch(git_provider_account::update)
                .delete(git_provider_account::delete),
        )
        .route("/gitea/access-token", post(gitea::get_access_token))
        .route("/gitea/refresh-token", post(gitea::refresh_token))
        // Destinations
        .route(
            "/destinations",
            get(destination::list_destinations).post(destination::create_destination),
        )
        .route(
            "/destinations/{id}",
            get(destination::get_destination)
                .patch(destination::update_destination)
                .delete(destination::delete_destination),
        )
        .route("/destinations/{id}/test", post(destination::test_destination))
        // Pre-save connectivity test (databases-backups task 13)
        .route("/destinations/test", post(destination::test_destination_unsaved))
        // Importers (P18.S06): preview reads the source; import creates here and never writes there.
        .route("/imports/preview", post(import_source::preview))
        .route("/imports", post(import_source::import))
        .merge(npm_registry::management_routes())
        .merge(devtools::routes())
        .merge(project_groups::routes())
        .merge(plugins::management_routes())
        // Emergency export (BAK-024): a password-protected zip streamed as the response
        .route("/export/{kind}/{id}", post(export::export_resource))
        // Patches
        .route("/patches", get(patch::list_patches).post(patch::create_patch))
        .route("/patches/clean-repos", post(patch::clean_patch_repos))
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
        // Databases: one router for every engine (P07.S02), mounted under the engine's name.
        // What the one page of a database needs to know about every engine (P17.S05).
        .route("/database-engines", get(database::describe_engines))
        // Clone and move-between-servers are mounted for the fourteen engines a transfer can
        // carry: the six with a table of their own, and eight whose rows are in `engine_database`.
        .nest("/postgres", database::routes::<PostgresStore>())
        .route("/postgres/{id}/clone", post(transfer::clone_postgres))
        .route("/postgres/{id}/move-server", post(transfer::move_postgres_server))
        .nest("/mysql", database::routes::<MysqlStore>())
        .route("/mysql/{id}/clone", post(transfer::clone_mysql))
        .route("/mysql/{id}/move-server", post(transfer::move_mysql_server))
        .nest("/mariadb", database::routes::<MariadbStore>())
        .route("/mariadb/{id}/clone", post(transfer::clone_mariadb))
        .route("/mariadb/{id}/move-server", post(transfer::move_mariadb_server))
        .nest("/mongo", database::routes::<MongoStore>())
        .route("/mongo/{id}/clone", post(transfer::clone_mongo))
        .route("/mongo/{id}/move-server", post(transfer::move_mongo_server))
        .nest("/redis", database::routes::<RedisStore>())
        .route("/redis/{id}/clone", post(transfer::clone_redis))
        .route("/redis/{id}/move-server", post(transfer::move_redis_server))
        .nest("/libsql", database::routes::<LibsqlStore>())
        .route("/libsql/{id}/clone", post(transfer::clone_libsql))
        .route("/libsql/{id}/move-server", post(transfer::move_libsql_server))
        .nest("/keydb", database::routes::<KeydbStore>())
        .route("/keydb/{id}/clone", post(transfer::clone_engine_database::<KeydbStore>))
        .route("/keydb/{id}/move-server", post(transfer::move_engine_database_server::<KeydbStore>))
        .nest("/dragonfly", database::routes::<DragonflyStore>())
        .route("/dragonfly/{id}/clone", post(transfer::clone_engine_database::<DragonflyStore>))
        .route(
            "/dragonfly/{id}/move-server",
            post(transfer::move_engine_database_server::<DragonflyStore>),
        )
        .nest("/clickhouse", database::routes::<ClickhouseStore>())
        .route("/clickhouse/{id}/clone", post(transfer::clone_engine_database::<ClickhouseStore>))
        .route(
            "/clickhouse/{id}/move-server",
            post(transfer::move_engine_database_server::<ClickhouseStore>),
        )
        .nest("/sqlite", database::routes::<SqliteStore>())
        .route("/sqlite/{id}/clone", post(transfer::clone_engine_database::<SqliteStore>))
        .route(
            "/sqlite/{id}/move-server",
            post(transfer::move_engine_database_server::<SqliteStore>),
        )
        .nest("/valkey", database::routes::<ValkeyStore>())
        .route("/valkey/{id}/clone", post(transfer::clone_engine_database::<ValkeyStore>))
        .route(
            "/valkey/{id}/move-server",
            post(transfer::move_engine_database_server::<ValkeyStore>),
        )
        .nest("/postgis", database::routes::<PostgisStore>())
        .route("/postgis/{id}/clone", post(transfer::clone_engine_database::<PostgisStore>))
        .route(
            "/postgis/{id}/move-server",
            post(transfer::move_engine_database_server::<PostgisStore>),
        )
        .nest("/timescaledb", database::routes::<TimescaledbStore>())
        .route("/timescaledb/{id}/clone", post(transfer::clone_engine_database::<TimescaledbStore>))
        .route(
            "/timescaledb/{id}/move-server",
            post(transfer::move_engine_database_server::<TimescaledbStore>),
        )
        .nest("/cassandra", database::routes::<CassandraStore>())
        .nest("/scylla", database::routes::<ScylladbStore>())
        .nest("/rustfs", database::routes::<RustfsStore>())
        .route("/rustfs/{id}/clone", post(transfer::clone_engine_database::<RustfsStore>))
        .route(
            "/rustfs/{id}/move-server",
            post(transfer::move_engine_database_server::<RustfsStore>),
        )
        // Resource transfers (clone and move between servers — P05.S09)
        .route("/transfers", get(transfer::list_transfers))
        .route("/transfers/clone", post(transfer::clone_resource))
        .route("/transfers/move", post(transfer::move_resource))
        .route("/transfers/{id}", get(transfer::get_transfer))
        .route("/transfers/{id}/logs", get(transfer::read_transfer_logs))
        .route("/transfers/{id}/resume", post(transfer::resume_transfer))
        .route("/transfers/{id}/cancel", post(transfer::cancel_transfer))
        // Mounts
        .route("/mounts", get(mount::list_mounts).post(mount::create_mount))
        .route("/mounts/bulk", post(mount::bulk_create_mounts))
        .route("/mounts/bulk-delete", post(mount::bulk_delete_mounts))
        .route("/mounts/application/{id}/named", get(mount::list_named_by_app))
        .route("/mounts/service/{service_type}/{service_id}", get(mount::list_by_service))
        .route(
            "/mounts/{id}",
            get(mount::get_mount).patch(mount::update_mount).delete(mount::delete_mount),
        )
        // Ports
        .route("/ports", get(port::list_ports).post(port::create_port))
        .route(
            "/ports/{id}",
            get(port::get_port).patch(port::update_port).delete(port::delete_port),
        )
        // Security
        .route("/security", get(security::list_security).post(security::create_security))
        .route(
            "/security/{id}",
            get(security::get_security)
                .patch(security::update_security)
                .delete(security::delete_security),
        )
        .route("/security/{id}/generate-config", post(security::generate_security_config))
        // Redirects
        .route("/redirects", get(redirects::list_redirects).post(redirects::create_redirect))
        .route(
            "/redirects/{id}",
            get(redirects::get_redirect)
                .patch(redirects::update_redirect)
                .delete(redirects::delete_redirect),
        )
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
            "/volume-backups/{id}/executions",
            get(volume_backups::list_volume_backup_executions),
        )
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
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024))
        .with_state(state.clone())
        // Formerly cloud-gated enterprise routes (SCIM, forward-auth,
        // license, whitelabel): shipped to every build by IAM-025 / P14.S02.
        // They carry their own body limit (J-41: previously merged AFTER the
        // 10 MiB layer above, so they had NO body limit at all).
        .merge(build_enterprise_routes(state))
        // Billing (Stripe): the one remaining feature gate, held for the
        // P19.S01 decision (O-2). The webhook is unauthenticated — it gets
        // the public-webhook treatment (rate limit + tight body limit, J-41).
        .merge(build_billing_routes(state))
        .merge(build_billing_webhook_routes(state, rate_limit))
        // File upload routes get a larger body limit (100 MB).
        .merge(
            Router::new()
                .route("/docker/containers/{id}/upload", post(docker::upload_file_to_container))
                .layer(DefaultBodyLimit::max(100 * 1024 * 1024))
                .with_state(state.clone()),
        )
        // An application's zip upload (SRC-006): the `max_upload_size_mb`
        // setting refuses the bytes as they arrive, so the route's own limit
        // only needs to sit above the largest value that setting accepts.
        .merge(
            Router::new()
                .route("/applications/{id}/upload", post(application::upload))
                .layer(DefaultBodyLimit::max(
                    (oxploy_infra::upload::MAX_UPLOAD_SIZE_MB_CAP as usize + 16) * 1024 * 1024,
                ))
                .with_state(state.clone()),
        )
        // A dump imported into a database (P07.S05), with the body limit of a dump.
        .merge(database_import_routes(state))
        // Public CI deploy-by-token (apps-builds task 7): the opaque
        // per-application refresh token is the credential, no session.
        // Rate-limited like the other credential-checking endpoints
        // (CLAUDE.md hard rule 13; judge apps-builds round 8, finding 4).
        .merge(build_deploy_token_routes(state, rate_limit))
        // Public incoming threshold-alert receiver (notifications-git task
        // 10 / B9): external monitors post here; rate-limited, body-limited.
        .merge(build_notification_receiver_routes(state, rate_limit))
        // Public git-provider webhooks + initial admin setup: unauthenticated
        // entry points, rate-limited with the auth-routes governor profile
        // (CLAUDE.md hard rule 13) so they cannot be flooded (CPU-burning
        // argon2 hashing on admin/setup, signature checks + log flood on
        // webhooks).
        .merge(build_public_webhook_routes(state, rate_limit))
        // Public whitelabel branding reads (login page): GET-only, one DB
        // read (or one file read), so the lenient /health governor profile
        // is enough (J-37 convention).
        .merge(build_whitelabel_public_routes(rate_limit))
        // Where the metrics agents of the servers push what they read: the
        // token of a server is the credential, no session.
        .merge(build_agent_ingest_routes(state, rate_limit))
        .merge(build_mesh_public_routes(state))
}

/// Mesh and federation routes whose credential is not a session: the
/// agent enroll/connect (its server token or a single-use onboarding key),
/// worker enrollment (its token), the federation agent (a grant token),
/// and the activator proxy (gated by the application's own config).
fn build_mesh_public_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/agent-transport/enroll", post(agent_transport::enroll))
        .route("/agent-transport/connect", get(agent_transport::connect))
        .route("/cluster/enroll", post(placement::enroll_worker))
        .route("/federation/agent/snapshot", get(federation::agent_snapshot))
        .route("/federation/agent/{kind}/{id}/{action}", post(federation::agent_action))
        .route("/activator/{id}", axum::routing::any(policies::proxy_root))
        .route("/activator/{id}/", axum::routing::any(policies::proxy_root))
        .route("/activator/{id}/{*path}", axum::routing::any(policies::proxy_path))
        .with_state(state.clone())
}

/// Where the metrics agents push what they read (`agent::ingest`).
///
/// The token of the server is the credential, checked before the batch is
/// read. Rate limited per IP, as every endpoint that checks a credential
/// is. The limit leaves room for the backlog batches that several agents
/// behind one address send when the panel comes back: an agent posts once
/// per interval, and at most a handful of batches after an outage.
fn build_agent_ingest_routes(state: &AppState, rate_limit: bool) -> Router<AppState> {
    let routes = Router::new()
        .route("/agent/servers/{id}/metrics", post(agent::ingest))
        .layer(DefaultBodyLimit::max(agent::MAX_BATCH_BYTES));

    if !rate_limit {
        return routes.with_state(state.clone());
    }
    #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
    let governor_conf = std::sync::Arc::new(
        tower_governor::governor::GovernorConfigBuilder::default()
            .per_second(4)
            .burst_size(60)
            .key_extractor(crate::extractors::ClientIpKey)
            .finish()
            .expect("agent-ingest rate-limit config"),
    );
    routes.layer(tower_governor::GovernorLayer::new(governor_conf)).with_state(state.clone())
}

/// Public whitelabel routes (IAM-028): branding read + logo/favicon files
/// for the login page, no session. Ships in every build (the cloud gate is
/// gone — IAM-025 / P14.S02).
fn build_whitelabel_public_routes(rate_limit: bool) -> Router<AppState> {
    let routes = Router::new()
        .route("/whitelabel/public", get(whitelabel::public_whitelabel))
        .route("/whitelabel/logo", get(whitelabel::serve_logo))
        .route("/whitelabel/favicon", get(whitelabel::serve_favicon));

    if !rate_limit {
        return routes;
    }
    #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
    let governor_conf = std::sync::Arc::new(
        tower_governor::governor::GovernorConfigBuilder::default()
            .per_second(30)
            .burst_size(60)
            .key_extractor(crate::extractors::ClientIpKey)
            .finish()
            .expect("whitelabel-public rate-limit config"),
    );
    routes.layer(tower_governor::GovernorLayer::new(governor_conf))
}

/// Public, unauthenticated webhook + admin-setup routes.
///
/// Rate limited (same governor profile as the auth routes) because these
/// endpoints are reachable without any credential.
fn build_public_webhook_routes(state: &AppState, rate_limit: bool) -> Router<AppState> {
    let routes = Router::new()
        .route("/admin/setup", post(admin::admin_setup))
        .route("/github/webhook", post(github::github_webhook))
        .route("/gitlab/webhook", post(gitlab::gitlab_webhook))
        .route("/bitbucket/webhook", post(bitbucket::bitbucket_webhook))
        .route("/gitea/webhook", post(gitea::gitea_webhook))
        .route("/azure/webhook", post(azure::azure_webhook))
        .route("/soft-serve/webhook", post(manual_webhook::soft_serve_webhook))
        .route("/automation-webhooks/{id}/trigger", post(automation::trigger_webhook))
        .layer(DefaultBodyLimit::max(1024 * 1024));

    if rate_limit {
        #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
        let governor_conf = std::sync::Arc::new(
            tower_governor::governor::GovernorConfigBuilder::default()
                .per_second(2)
                .burst_size(5)
                .key_extractor(crate::extractors::ClientIpKey)
                .finish()
                .expect("public-webhook rate-limit config"),
        );
        routes.layer(tower_governor::GovernorLayer::new(governor_conf)).with_state(state.clone())
    } else {
        routes.with_state(state.clone())
    }
}

/// Public notification receiver routes.
///
/// Bearer-authenticated (`OXPLOY_THRESHOLD_RECEIVER_TOKEN`, fail-closed —
/// see `notification::require_receiver_token`) and rate-limited per IP
/// (CLAUDE.md hard rule 13) and body-size limited.
fn build_notification_receiver_routes(state: &AppState, rate_limit: bool) -> Router<AppState> {
    let routes = Router::new()
        .route("/notifications/receiver/threshold", post(notification::receive_threshold_alert))
        .layer(DefaultBodyLimit::max(16 * 1024));

    if rate_limit {
        #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
        let governor_conf = std::sync::Arc::new(
            tower_governor::governor::GovernorConfigBuilder::default()
                .per_second(1)
                .burst_size(5)
                .key_extractor(crate::extractors::ClientIpKey)
                .finish()
                .expect("notification-receiver rate-limit config"),
        );
        routes.layer(tower_governor::GovernorLayer::new(governor_conf)).with_state(state.clone())
    } else {
        routes.with_state(state.clone())
    }
}

/// Public deploy-by-token routes.
///
/// Rate limited (same governor profile as the auth routes) because the
/// refresh token is a bearer credential open to brute-force probing.
fn build_deploy_token_routes(state: &AppState, rate_limit: bool) -> Router<AppState> {
    let routes = Router::new()
        .route("/deploy/{refresh_token}", post(application::deploy_by_token))
        .route("/compose-deploy/{refresh_token}", post(compose::deploy_by_token))
        .layer(DefaultBodyLimit::max(1024 * 1024));

    if rate_limit {
        #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
        let governor_conf = std::sync::Arc::new(
            tower_governor::governor::GovernorConfigBuilder::default()
                .per_second(2)
                .burst_size(5)
                .key_extractor(crate::extractors::ClientIpKey)
                .finish()
                .expect("deploy-token rate-limit config"),
        );
        routes.layer(tower_governor::GovernorLayer::new(governor_conf)).with_state(state.clone())
    } else {
        routes.with_state(state.clone())
    }
}

/// Formerly cloud-gated enterprise routes, now in every build (IAM-025 /
/// P14.S02, decision D-02: self-hosted users get the whole product).
///
/// J-41: the router is merged AFTER the main router's 10 MiB
/// `DefaultBodyLimit` (which therefore does not apply to it), so it applies
/// its own body limit — the every-route-limited rule holds. Stripe billing
/// is the one feature still gated; see [`build_billing_routes`] and
/// [`build_billing_webhook_routes`].
fn build_enterprise_routes(state: &AppState) -> Router<AppState> {
    Router::new()
        // SCIM 2.0 provisioning providers (admin) + protocol surface
        .route("/scim/providers", get(scim::list_providers).post(scim::create_provider))
        .route("/scim/providers/{id}", delete(scim::delete_provider))
        .route("/scim/v2/Users", get(scim::scim_list_users).post(scim::scim_create_user))
        .route(
            "/scim/v2/Users/{id}",
            get(scim::scim_get_user).put(scim::scim_put_user).delete(scim::scim_delete_user),
        )
        // Groups map to organization roles (P14.S07)
        .route("/scim/v2/Groups", get(scim::scim_list_groups).post(scim::scim_create_group))
        .route(
            "/scim/v2/Groups/{id}",
            get(scim::scim_get_group).patch(scim::scim_patch_group).delete(scim::scim_delete_group),
        )
        // The auth service of the local host (P09.S04)
        .route("/sso/forward-auth", get(sso::get_forward_auth))
        // License
        .route("/license", get(license::get_license))
        .route("/license/activate", post(license::activate_license))
        .route("/license", delete(license::deactivate_license))
        .route("/license/features", get(license::get_license_features))
        // Whitelabel (the public branding reads for the login page live in
        // build_whitelabel_public_routes below)
        .route(
            "/whitelabel",
            get(whitelabel::get_whitelabel)
                .put(whitelabel::update_whitelabel)
                .delete(whitelabel::reset_whitelabel),
        )
        .route("/whitelabel/logo", post(whitelabel::upload_logo).delete(whitelabel::delete_logo))
        .route(
            "/whitelabel/favicon",
            post(whitelabel::upload_favicon).delete(whitelabel::delete_favicon),
        )
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024))
        .with_state(state.clone())
}

/// Stripe billing routes — the only surviving feature gate, held for the
/// P19.S01 decision (O-2). Route bodies live in [`billing`].
#[cfg(feature = "billing")]
fn build_billing_routes(state: &AppState) -> Router<AppState> {
    billing::routes(state)
}

/// Billing is compiled out without the feature: the routes do not exist.
#[cfg(not(feature = "billing"))]
fn build_billing_routes(_state: &AppState) -> Router<AppState> {
    Router::new()
}

/// Unauthenticated Stripe webhook entry point (J-41/J-42): rate-limited and
/// body-limited like the other public webhook routes (`Stripe-Signature`
/// verification + JSON parsing burn CPU; signature failures must not be
/// floodable). Compiled out without the `billing` feature.
#[cfg(feature = "billing")]
fn build_billing_webhook_routes(state: &AppState, rate_limit: bool) -> Router<AppState> {
    billing::webhook_routes(state, rate_limit)
}

/// Billing webhook is compiled out without the feature.
#[cfg(not(feature = "billing"))]
fn build_billing_webhook_routes(_state: &AppState, _rate_limit: bool) -> Router<AppState> {
    Router::new()
}

/// Build the WebSocket router.
pub fn build_ws_router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/ws/terminal", get(ws::terminal_ws))
        .route("/ws/listen-deployment/{id}", get(ws::deployment_logs_ws))
        .route("/ws/docker-container-logs/{id}", get(ws::container_logs_ws))
        .route("/ws/compose-service-logs/{id}", get(ws::compose_service_logs_ws))
        .route("/ws/docker-container-terminal/{id}", get(ws::container_terminal_ws))
        .route("/ws/terminals/{id}", get(ws::terminal_session_ws))
        .route("/ws/listen-docker-stats-monitoring/{id}", get(ws::container_stats_ws))
        .route("/ws/drawer-logs", get(ws::drawer_logs_ws))
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Shell quoting for in-container `sh -c` commands
// ---------------------------------------------------------------------------

/// Quote a word for a POSIX `sh -c` command string (single-quote style).
///
/// Wraps `s` in single quotes, escaping embedded single quotes with the
/// standard `'\''` sequence. The result is always exactly one shell word —
/// no metacharacter (`"`, `$`, backtick, `;`, whitespace, ...) inside `s`
/// can break out.
/// Validate a user-supplied port (DB `i32`) into `u16` instead of truncating.
/// Normalize an `env_vars` request field into the stored `KEY=VALUE` lines.
pub(crate) fn normalized_env(value: &serde_json::Value) -> Result<String, crate::error::ApiError> {
    oxploy_domain::env::normalize_env_input(value).map_err(|e| crate::error::ApiError::Validation {
        fields: std::collections::HashMap::from([("env_vars".to_owned(), vec![e.to_string()])]),
    })
}

pub(crate) fn valid_port(port: i32) -> Result<u16, crate::error::ApiError> {
    u16::try_from(port).map_err(|_| {
        crate::error::ApiError::BadRequest(format!("port {port} is out of range 0-65535"))
    })
}

/// Validate a pagination param (wire `i64`) into `u32` instead of truncating.
pub(crate) fn valid_page(v: i64, name: &str) -> Result<u32, crate::error::ApiError> {
    u32::try_from(v).map_err(|_| {
        crate::error::ApiError::BadRequest(format!("{name} must be a non-negative integer"))
    })
}

#[must_use]
pub(crate) fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Double single quotes for embedding a value inside a single-quoted SQL
/// string literal (the PostgreSQL/MySQL `''` doubling rule).
#[must_use]
pub(crate) fn sql_quote(s: &str) -> String {
    s.replace('\'', "''")
}

/// Remove a container, where one is there to remove.
///
/// # Errors
///
/// [`ApiError::Upstream`] when the daemon has the container and did not remove it.
pub(crate) async fn remove_container_if_present(
    docker: &oxploy_infra::docker::DockerClient,
    name: &str,
) -> Result<(), crate::error::ApiError> {
    match docker.remove_container(name, true).await {
        Ok(())
        | Err(oxploy_infra::error::InfraError::Docker(
            bollard::errors::Error::DockerResponseServerError { status_code: 404, .. },
        )) => Ok(()),
        Err(error) => {
            tracing::warn!(container = %name, %error, "the container could not be removed");
            Err(crate::error::ApiError::Upstream(format!(
                "the container {name} could not be removed: {error}"
            )))
        }
    }
}

/// Tear down a database-engine container by `app_name` on its owning server
/// during DELETE (J-4 fix, run 6; P03.S03): resolves [`ServerContext`] for
/// `server_id` and never falls back to local on remote resolution failure.
///
/// The directory under `data_dir` that the deploy wrote the database's config file and init
/// scripts to goes with the container (P07.S04), and the TLS listener of an engine that has one
/// with it (P07.S22).
///
/// # Errors
///
/// [`ApiError::Upstream`] when the server cannot be reached or a container stays. The caller
/// keeps the row then, so the delete can be asked for again.
pub(crate) async fn remove_engine_container(
    state: &AppState,
    engine: oxploy_infra::databases::Engine,
    server_id: Option<&str>,
    app_name: &str,
    data_dir: &str,
) -> Result<(), crate::error::ApiError> {
    let ctx = state.resolve_server(server_id).await.map_err(|e| {
        crate::error::ApiError::Upstream(format!(
            "the server of the container {app_name} cannot be reached: {e}"
        ))
    })?;
    let mut gone = vec![app_name.to_owned()];
    if engine.tls_listener().is_some() {
        gone.push(oxploy_infra::databases::tls_listener_name(app_name));
    }
    for container in gone {
        remove_container_if_present(ctx.docker(), &container).await?;
    }
    let files_dir = std::path::Path::new(data_dir).join("databases").join(app_name);
    if let Err(e) = ctx.remove_dir_all_if_exists(&files_dir).await {
        tracing::warn!(
            directory = %files_dir.display(),
            error = %e,
            "failed to remove the files of a database during delete (continuing)"
        );
    }
    Ok(())
}

/// J-22 fix (run 6): validate an app/compose name via
/// `oxploy_domain::validate_app_name` BEFORE it becomes a docker CLI argv
/// token (`docker compose -p <name>`, `docker stack rm <name>`,
/// `-p --evil` style flag injection). Violations are a 400.
pub(crate) fn validate_name_arg(name: &str) -> Result<(), crate::error::ApiError> {
    oxploy_domain::validate_app_name(name).map_err(|e| {
        crate::error::ApiError::BadRequest(match e {
            oxploy_domain::DomainError::ReservedAppName(_) => e.to_string(),
            _ => format!(
                "{e} (allowed: lowercase letters, digits, '-', '.', starting with a letter or digit)"
            ),
        })
    })
}

/// Build a single-field 422 `ApiError::Validation`.
pub(crate) fn field_validation_error(field: &str, message: String) -> crate::error::ApiError {
    crate::error::ApiError::Validation {
        fields: std::iter::once((field.to_owned(), vec![message])).collect(),
    }
}

/// The 422 that answers a pause or an unpause where Docker cannot keep it:
/// a Swarm server, or a Swarm stack (RUN-036). `verb` is `pause` or `unpause`.
pub(crate) fn pause_not_on_swarm(verb: &str) -> crate::error::ApiError {
    field_validation_error(
        "runtime_target",
        format!(
            "{}ing is not supported on Docker Swarm: a Swarm service has no paused state; switch the target server to the standalone runtime to {verb} it",
            verb.to_ascii_lowercase()
        ),
    )
}

/// Validate a CPU limit or reservation string at save time (422 on invalid).
/// Blank strings clear the stored value (`Ok(None)`).
pub(crate) fn validate_cpu_limit(
    field: &str,
    raw: String,
) -> Result<Option<String>, crate::error::ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    oxploy_domain::swarm::parse_cpu_nano_cpus(trimmed)
        .map_err(|msg| field_validation_error(field, msg))?;
    Ok(Some(trimmed.to_owned()))
}

/// Validate a memory limit or reservation string at save time (422 on invalid).
/// Blank strings clear the stored value (`Ok(None)`).
pub(crate) fn validate_memory_limit(
    field: &str,
    raw: String,
) -> Result<Option<String>, crate::error::ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    oxploy_domain::swarm::parse_memory_bytes(trimmed)
        .map_err(|msg| field_validation_error(field, msg))?;
    Ok(Some(trimmed.to_owned()))
}

/// Normalize and validate a Swarm JSON column at save time (422 on malformed
/// JSON or schema violation).
pub(crate) fn validate_swarm_json_field<T>(
    field: &str,
    raw: serde_json::Value,
    parse: fn(&serde_json::Value) -> Result<T, String>,
) -> Result<Option<serde_json::Value>, crate::error::ApiError> {
    let normalized = oxploy_domain::swarm::normalize_swarm_json_input(raw)
        .map_err(|msg| field_validation_error(field, msg))?;
    if let Some(ref val) = normalized {
        parse(val).map_err(|msg| field_validation_error(field, msg))?;
    }
    Ok(normalized)
}

/// Validate a shell-word container command string at save time (422 on
/// unbalanced quotes or trailing backslash). Blank strings clear the stored
/// value (`Ok(None)`).
pub(crate) fn validate_command(
    field: &str,
    raw: String,
) -> Result<Option<String>, crate::error::ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    oxploy_domain::command::parse_command(trimmed)
        .map_err(|err| field_validation_error(field, err.to_string()))?;
    Ok(Some(trimmed.to_owned()))
}

/// Validate and normalize a container `args` input at save time (422 on
/// unbalanced quotes, trailing backslash, or non-string array items). Accepts
/// either a shell-word string or a JSON array of strings; empty input clears
/// the stored value (`Ok(None)`).
pub(crate) fn validate_args(
    field: &str,
    raw: serde_json::Value,
) -> Result<Option<serde_json::Value>, crate::error::ApiError> {
    let parsed = oxploy_domain::command::parse_args_json(&raw)
        .map_err(|err| field_validation_error(field, err.to_string()))?;
    if parsed.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::json!(parsed)))
}

#[cfg(test)]
mod name_validation_tests {
    use super::validate_name_arg;

    /// J-22: names that would smuggle docker CLI flags / shell metachars are
    /// rejected with a 400 before reaching any argv.
    #[test]
    fn flag_injection_and_metachar_names_are_rejected() {
        for bad in ["--evil", "-flag", "app;rm -rf /", "a b", "App", "app_v2", "", "a/b", "$x"] {
            let err = validate_name_arg(bad).expect_err("name should be rejected");
            assert!(matches!(err, crate::error::ApiError::BadRequest(_)), "got {err:?}");
        }
    }

    /// J-22: docker-safe slugs pass unchanged.
    #[test]
    fn docker_safe_slugs_are_accepted() {
        for good in ["my-app", "app.v2", "web", "a1-b2.c3", "f2b-app"] {
            assert!(validate_name_arg(good).is_ok(), "{good:?} should pass");
        }
    }
}

/// Escape a value for embedding inside a double-quoted JavaScript string
/// (mongosh `--eval` payloads).
#[must_use]
pub(crate) fn js_quote(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Constant-time byte comparison for secret material (legacy plaintext
/// deploy-token fallback during the lazy hash migration).
#[must_use]
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut result: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        result |= x ^ y;
    }
    result == 0
}

#[cfg(test)]
mod shell_quote_tests {
    use super::{constant_time_eq, js_quote, sh_quote, sql_quote};

    #[test]
    fn sh_quote_plain() {
        assert_eq!(sh_quote("abc123"), "'abc123'");
    }

    #[test]
    fn sh_quote_round_trips_adversarial_passwords() {
        for pw in [
            "\"; rm -rf /; #",
            "$(rm -rf /)",
            "`reboot`",
            "a'b'c",
            "a\\b",
            "a b\tc\nd",
            "';#",
            ")); cat /etc/passwd #",
        ] {
            let quoted = sh_quote(pw);
            // The escaped payload is one shell word: strip the outer quotes
            // and undo the escape sequence — must reproduce the input.
            let inner = quoted[1..quoted.len() - 1].to_owned();
            assert_eq!(inner.replace("'\\''", "'"), pw, "round-trip failed for {pw:?}");
        }
    }

    #[test]
    fn sql_quote_doubles_single_quotes_only() {
        assert_eq!(sql_quote("pa'ss"), "pa''ss");
        assert_eq!(sql_quote("\"; rm -rf /"), "\"; rm -rf /");
    }

    #[test]
    fn js_quote_escapes_backslash_and_double_quote() {
        assert_eq!(js_quote("a\"b"), "a\\\"b");
        assert_eq!(js_quote("a\\b"), "a\\\\b");
    }

    /// Lazy deploy-token migration decision: a legacy plaintext row matches
    /// the presented raw token; an already-hashed row must NOT (hashes are
    /// never equal to the raw token), so hashed rows don't false-positive.
    #[test]
    fn legacy_token_fallback_matches_plaintext_only() {
        let raw = "01JABCDEFGH";
        let stored_plaintext = raw.to_owned();
        let stored_hash = oxploy_auth::hash_session_token(raw);

        assert!(constant_time_eq(stored_plaintext.as_bytes(), raw.as_bytes()));
        assert!(!constant_time_eq(stored_hash.as_bytes(), raw.as_bytes()));
        assert!(!constant_time_eq(b"other", raw.as_bytes()));
    }
}

// ---------------------------------------------------------------------------
// Stripe webhook signature verification (J-42)
// ---------------------------------------------------------------------------

/// Pure Stripe `Stripe-Signature` verification, kept feature-independent so
/// the default test gates cover it even though `billing.rs` sits behind the
/// `billing` feature (the only gate left — IAM-025 / P14.S02).
///
/// Stripe signs `"{timestamp}.{raw_body}"` with HMAC-SHA256 using the
/// webhook endpoint secret and sends
/// `Stripe-Signature: t=<ts>,v1=<hex>[,v1=<hex>...]`. Fails CLOSED: any
/// missing header element, unparsable value, timestamp drift, or signature
/// mismatch rejects the request.
#[cfg_attr(not(feature = "billing"), allow(dead_code))]
pub(crate) mod stripe_signature {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    type HmacSha256 = Hmac<Sha256>;

    /// Maximum allowed clock drift between the header timestamp and now.
    pub const MAX_TOLERANCE_SECS: i64 = 300;

    /// Errors for webhook signature verification — all fail closed.
    #[derive(Debug, PartialEq, Eq)]
    pub enum SignatureError {
        /// The header is absent or has no `v1=` element.
        MissingSignature,
        /// The header has no `t=` element or it is not a valid integer.
        MissingTimestamp,
        /// `t=` is further from now than [`MAX_TOLERANCE_SECS`].
        StaleTimestamp,
        /// The HMAC does not match (constant-time comparison failed).
        Mismatch,
    }

    /// Verify a `Stripe-Signature` header value against the raw request body.
    pub fn verify(
        header: &str,
        raw_body: &[u8],
        secret: &[u8],
        now_unix: i64,
    ) -> Result<(), SignatureError> {
        let mut timestamp: Option<i64> = None;
        let mut signatures: Vec<Vec<u8>> = Vec::new();

        for pair in header.split(',') {
            let Some((key, value)) = pair.split_once('=') else { continue };
            let key = key.trim();
            let value = value.trim();
            if key == "t" {
                timestamp = value.parse().ok();
            } else if key == "v1"
                && let Ok(bytes) = hex::decode(value)
            {
                signatures.push(bytes);
            }
        }

        let timestamp = timestamp.ok_or(SignatureError::MissingTimestamp)?;
        if (now_unix - timestamp).abs() > MAX_TOLERANCE_SECS {
            return Err(SignatureError::StaleTimestamp);
        }
        if signatures.is_empty() {
            return Err(SignatureError::MissingSignature);
        }

        let payload = format!("{timestamp}.");
        let mut mac = HmacSha256::new_from_slice(secret).map_err(|_| SignatureError::Mismatch)?;
        mac.update(payload.as_bytes());
        mac.update(raw_body);
        // `verify_slice` is constant-time; try every provided v1 (Stripe
        // may send multiple during secret rotation).
        for signature in &signatures {
            if mac.clone().verify_slice(signature).is_ok() {
                return Ok(());
            }
        }
        Err(SignatureError::Mismatch)
    }
}

#[cfg(test)]
mod stripe_signature_tests {
    use super::stripe_signature::{self, SignatureError};
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    fn sign(secret: &[u8], timestamp: i64, body: &[u8]) -> String {
        let mut mac = HmacSha256::new_from_slice(secret).expect("hmac key");
        mac.update(format!("{timestamp}.").as_bytes());
        mac.update(body);
        format!("t={timestamp},v1={}", hex::encode(mac.finalize().into_bytes()))
    }

    type HmacSha256 = Hmac<Sha256>;

    const SECRET: &[u8] = b"whsec_test_secret";
    const BODY: &[u8] = br#"{"id":"evt_1","type":"invoice.paid"}"#;
    const NOW: i64 = 1_800_000_000;

    #[test]
    fn valid_signature_is_accepted() {
        let header = sign(SECRET, NOW, BODY);
        assert_eq!(stripe_signature::verify(&header, BODY, SECRET, NOW), Ok(()));
    }

    #[test]
    fn tampered_body_is_rejected() {
        let header = sign(SECRET, NOW, BODY);
        assert_eq!(
            stripe_signature::verify(&header, b"{}", SECRET, NOW),
            Err(SignatureError::Mismatch)
        );
    }

    #[test]
    fn wrong_secret_is_rejected() {
        let header = sign(b"whsec_other", NOW, BODY);
        assert_eq!(
            stripe_signature::verify(&header, BODY, SECRET, NOW),
            Err(SignatureError::Mismatch)
        );
    }

    #[test]
    fn stale_timestamp_is_rejected() {
        let header = sign(SECRET, NOW - 3600, BODY);
        assert_eq!(
            stripe_signature::verify(&header, BODY, SECRET, NOW),
            Err(SignatureError::StaleTimestamp)
        );
    }

    #[test]
    fn missing_v1_is_rejected() {
        assert_eq!(
            stripe_signature::verify(&format!("t={NOW}"), BODY, SECRET, NOW),
            Err(SignatureError::MissingSignature)
        );
        assert_eq!(
            stripe_signature::verify("", BODY, SECRET, NOW),
            Err(SignatureError::MissingTimestamp)
        );
    }

    #[test]
    fn multiple_v1_signatures_allow_rotation() {
        let rotated = sign(b"whsec_new", NOW, BODY);
        let current = sign(SECRET, NOW, BODY);
        let header = format!("{current},{rotated}");
        assert_eq!(stripe_signature::verify(&header, BODY, b"whsec_new", NOW), Ok(()));
    }
}
