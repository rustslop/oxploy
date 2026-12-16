//! The OpenAPI document of the panel's HTTP surface, built from the `utoipa` annotations on
//! the handlers of [`crate::routers`] and [`crate::ws`].
//!
//! [`openapi_json`] is the one document behind `GET /api/openapi.json`, `GET
//! /api/v1/settings/openapi` and `oxploy openapi`. `tests/openapi_routes_tests.rs` lists every
//! route of the router that has no annotation yet.

use axum::Json;
use axum::Router;
use axum::extract::{FromRequestParts, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use oxploy_domain::permissions::{Action, ResourceType};
use utoipa::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerUi};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Every operation of the API. The paths are served under `/api/v1`, and the few routes served
/// from the root name a server of their own.
#[derive(Debug, OpenApi)]
#[openapi(
    info(
        title = "Oxploy API",
        description = "The HTTP API of the panel. Every error is RFC 9457 problem+json. Swagger UI over this document is at `/api/docs`."
    ),
    servers((url = "/api/v1", description = "The REST API of the panel.")),
    tags(
        (name = "docs", description = "The OpenAPI document of the panel."),
        (name = "auth", description = "Authentication endpoints: login, logout, 2FA enrollment/verification, password reset."),
        (name = "user", description = "User management endpoints."),
        (name = "passkey", description = "WebAuthn passkey endpoints: register, sign in, list, rename, and remove (IAM-021, P14.S08)."),
        (name = "oauth_settings", description = "Per-provider social OAuth settings management and public discovery (IAM-015)."),
        (name = "organization", description = "Organization management endpoints."),
        (name = "sso", description = "SSO (Single Sign-On) provider management and sign-in flows (OIDC and SAML 2.0)."),
        (name = "step_up", description = "Step-up confirmation: a session proves again with its password or a 2FA"),
        (name = "cli_login", description = "Sign-in of the CLI approved in a browser (IAM-036)."),
        (name = "health", description = "Health check endpoints."),
        (name = "panel_domain", description = "The panel's own addresses (DOM-015, DOM-017), and the ask endpoint of"),
        (name = "groups", description = "Groups of an organization: permissions and capabilities held for their"),
        (name = "env_vars", description = "Environment variables one by one, for an application and for a compose"),
        (name = "service_user", description = "Service users: accounts that own API keys and cannot sign in (IAM-034)."),
        (name = "project", description = "Project management endpoints."),
        (name = "dependencies", description = "Dependency edges between the services of a project (APP-022, P05.S12)."),
        (name = "compose_policy", description = "The compose policy of a project (CMP-021, P06.S07)."),
        (name = "edge", description = "Edge rules, settings, dry run, hits, cache purge and the signature catalogue (P25.S01/S02/S04)."),
        (name = "access_gate", description = "The sign-in gate in front of an application (P25.S03, EDG-005/EDG-006)."),
        (name = "delivery", description = "Per-domain delivery profiles with their check (P25.S04, EDG-007/EDG-008)."),
        (name = "environment", description = "Environment management endpoints."),
        (name = "server", description = "Server management endpoints."),
        (name = "metrics", description = "The history of containers and the fleet (OBS-009, OBS-010; P12.S02)."),
        (name = "agent", description = "The metrics agent of a server (OBS-006, OBS-007, OBS-008; P12.S01)."),
        (name = "mesh", description = "Outbound agent transport, WireGuard mesh, placement, network policies, scale-to-zero and Postgres clusters (P21)."),
        (name = "federation", description = "Federation between panels: peers, grants and promotion bundles (P21.S03)."),
        (name = "log_drain", description = "The log drain of a server (OBS-014, OBS-015, OBS-016, OBS-017; P12.S04)."),
        (name = "traffic", description = "Traffic analytics (OBS-019; P12.S06): the access log of the proxy of a"),
        (name = "telemetry_provider", description = "Telemetry providers (OBS-018; P12.S05)."),
        (name = "observability", description = "Application observability (P23): OTLP/Sentry/analytics ingest and per-project explorers for traces, errors, uptime, status pages, alarms, revenue and requests."),
        (name = "app-services", description = "Application services (P24): per-project email, KV, blob, feature flags and SDK token."),
        (name = "cloudflare_tunnel", description = "The Cloudflare Tunnel of a server (DNS-008, P09.S09; DNS-015, P09.S30)."),
        (name = "server_ca", description = "The internal CA of a server (DNS-009, P09.S10)."),
        (name = "proxy_ops", description = "Proxy operations of a server (P09.S02, P09.S11)."),
        (name = "proxy_discovery", description = "Routers an existing Traefik holds, and importing them (PRX-021)."),
        (name = "acme", description = "Traefik ACME certificate and snapshot management endpoints (P09.S07:"),
        (name = "forward_auth", description = "Forward auth (P09.S04, PRX-018): the auth service of a server, and the"),
        (name = "server_security", description = "The security tools of a server (SRV-006 to SRV-009)."),
        (name = "registry", description = "Registry management endpoints."),
        (name = "server_host", description = "The host views of a server and its server-wide container actions"),
        (name = "server_health", description = "Per-server health checks, disk thresholds, and Docker cleanup execution"),
        (name = "terminals", description = "Named terminal sessions and the run of a command through the API"),
        (name = "cloud", description = "Cloud providers (CLD-001 to CLD-007; P11.S07, P11.S08): the tokens that"),
        (name = "server_transfer", description = "Moving a server from one Oxploy instance to another (SRV-022, P11.S09)."),
        (name = "application", description = "Application management endpoints."),
        (name = "ci_token", description = "CI tokens (BLD-026, P05.S15)."),
        (name = "preset", description = "Build presets (BLD-024, P05.S15): what a repository says about how to"),
        (name = "app_health", description = "The health monitor of an application (OBS-023; P12.S07)."),
        (name = "manual_webhook", description = "Manual webhook secrets (P10.S04, GIT-014 and GIT-021; P10.S10, GIT-026)."),
        (name = "transfer", description = "Resource clone and cross-server move endpoints (P05.S09: APP-005, APP-006, DBS-024)."),
        (name = "adopt", description = "Adopt a container as a managed application (APP-021, P05.S11)."),
        (name = "image_update", description = "Image update checks (APP-020, P05.S11)."),
        (name = "preview_deployment", description = "Preview deployment endpoints (PR-based preview environments)."),
        (name = "patch", description = "Application/compose patch endpoints."),
        (name = "compose", description = "Compose management endpoints."),
        (name = "compose_discovery", description = "Compose projects found on a server, and adopting one (CMP-022, P06.S07)."),
        (name = "compose_databases", description = "The database services of a compose, and the backup one request schedules"),
        (name = "deployment", description = "Deployment management endpoints."),
        (name = "task", description = "The task history and saved tasks (JOB-017, JOB-018, P02.S08)."),
        (name = "builder", description = "Builders: the machines builds run on (BLD-022, P05.S14)."),
        (name = "build", description = "Builds as a resource (BLD-019, BLD-020, BLD-021, BLD-023, P05.S13)."),
        (name = "docker", description = "Docker operations endpoints."),
        (name = "docker_image", description = "Docker image operations endpoints."),
        (name = "network", description = "Managed Docker network endpoints (DB-backed)."),
        (name = "overview", description = "Overview aggregates and views (admin Overview page feed)."),
        (name = "domain", description = "Domain management endpoints."),
        (name = "managed_dns", description = "Managed DNS (P09.S08): the zones a provider's token reaches, the records"),
        (name = "dns_provider", description = "DNS provider endpoints (proxy-domains task 6)."),
        (name = "vault_provider", description = "Vault / secrets-manager provider endpoints (proxy-domains task 9)."),
        (name = "secret_manager", description = "The vault provider an application or a compose is linked to (P15.S05, SEC-009)."),
        (name = "certificate", description = "Certificate management endpoints."),
        (name = "ssh_key", description = "SSH key management endpoints."),
        (name = "api_key", description = "API key management endpoints."),
        (name = "notification", description = "Notification management endpoints."),
        (name = "notification_alerts", description = "Alert history, event routing rules, coverage reporting, and weekly digest"),
        (name = "backup", description = "Backup management endpoints."),
        (name = "schedule", description = "Schedule management endpoints."),
        (name = "automation", description = "Automation (P20): procedures, scripted actions, automation schedules, repo resources, resource syncs, signed webhooks, batch runs and config-as-code export/import/copy."),
        (name = "settings", description = "Platform settings endpoints."),
        (name = "instance_variable", description = "The variables of the whole instance (P15.S06, ENV-011)."),
        (name = "monitoring", description = "Monitoring endpoints."),
        (name = "admin", description = "Admin setup and management endpoints."),
        (name = "ai", description = "AI provider configuration endpoints."),
        (name = "cluster", description = "Docker Swarm cluster management endpoints."),
        (name = "swarm", description = "Docker Swarm service management endpoints."),
        (name = "swarm_resources", description = "The secrets, configs and stacks of a Swarm, and what is read and removed"),
        (name = "tag", description = "Tag management endpoints."),
        (name = "resources", description = "The resource-agnostic API (PLT-009, PLT-010, PLT-013): one deploy by resource id or by tag, the list of what it takes, and one search across projects, applications, compose, databases and servers."),
        (name = "git_provider", description = "Git provider configuration endpoints."),
        (name = "webhook_delivery", description = "The webhook delivery history (GIT-019, P10.S05)."),
        (name = "github", description = "GitHub-specific webhook and token endpoints."),
        (name = "git_provider_account", description = "The account of a git provider (P10.S06, GIT-022)."),
        (name = "github_manifest", description = "The GitHub App manifest flow (P10.S02, GIT-010) and what GitHub says a"),
        (name = "repository_detect", description = "What a git URL is: a public repository and its default branch (GIT-015)."),
        (name = "gitlab", description = "The GitLab account of a git provider (GIT-022)."),
        (name = "bitbucket", description = "The Bitbucket account of a git provider (GIT-022)."),
        (name = "gitea", description = "The Gitea account of a git provider (GIT-022)."),
        (name = "destination", description = "S3 backup destination endpoints."),
        (name = "export", description = "Emergency export (BAK-024, P08.S06)."),
        (name = "rollbacks", description = "Rollback management endpoints."),
        (name = "database", description = "The one router every engine's databases are served through (P07.S02)."),
        (name = "database_admin", description = "What a database server holds inside it: logical databases, users and their privileges"),
        (name = "mount", description = "Volume/file mount configuration endpoints."),
        (name = "port", description = "Port publication configuration endpoints."),
        (name = "security", description = "Basic-auth security entry endpoints."),
        (name = "redirects", description = "URL redirect rule endpoints."),
        (name = "volume_backups", description = "Volume backup configuration endpoints."),
        (name = "custom_role", description = "Custom role management endpoints."),
        (name = "audit_log", description = "Audit log management endpoints."),
        (name = "templates", description = "One-click template marketplace endpoints."),
        (name = "scim", description = "SCIM 2.0 provisioning (ships in every build — the cloud gate is gone,"),
        (name = "license", description = "License key management endpoints."),
        (name = "whitelabel", description = "Whitelabeling settings endpoints (IAM-028, P14.S09)."),
        (name = "ws", description = "WebSocket streams of terminals, logs and container statistics."),
        (name = "mcp", description = "The MCP server of the panel (PLT-017): `POST /mcp` answers JSON-RPC over Streamable HTTP with tools read from this document, and `GET` and `PUT /settings/mcp` read and turn the toggle that exposes its write tools."),
        (name = "billing", description = "Billing and subscription endpoints."),
        (name = "imports", description = "Importers for external panel instances (REL-007, REL-008)."),
        (name = "prometheus", description = "GET /metrics`: what the panel measures of itself, in the Prometheus text"),
    ),
    components(schemas(crate::error::ProblemJson)),
    paths(
        crate::docs::openapi_json_route,

        crate::routers::mcp::mcp_post,
        crate::routers::mcp::mcp_get,
        crate::routers::mcp::mcp_delete,

        crate::routers::auth::register,
        crate::routers::auth::login,
        crate::routers::auth::logout,
        crate::routers::auth::forgot_password,
        crate::routers::auth::reset_password,

        crate::routers::user::change_password,

        crate::routers::auth::send_verification,
        crate::routers::auth::verify_email,
        crate::routers::auth::enroll_2fa,
        crate::routers::auth::verify_2fa,
        crate::routers::auth::challenge_2fa,
        crate::routers::auth::disable_2fa,
        crate::routers::auth::generate_backup_codes,

        crate::routers::passkey::passkey_status,
        crate::routers::passkey::register_start,
        crate::routers::passkey::register_finish,
        crate::routers::passkey::login_start,
        crate::routers::passkey::login_finish,

        crate::routers::oauth_settings::list_public_providers,

        crate::routers::auth::oauth_authorize,
        crate::routers::auth::oauth_callback,

        crate::routers::import_source::preview,
        crate::routers::import_source::import,

        crate::routers::organization::accept_invitation,
        crate::routers::organization::get_invitation_by_token,
        crate::routers::organization::accept_invitation_by_token,
        crate::routers::organization::decline_invitation_by_token,

        crate::routers::sso::sso_login,
        crate::routers::sso::sso_callback,
        crate::routers::sso::saml_metadata,
        crate::routers::sso::saml_acs,

        crate::routers::step_up::step_up,

        crate::routers::cli_login::start,
        crate::routers::cli_login::poll,
        crate::routers::cli_login::request,
        crate::routers::cli_login::approve,
        crate::routers::cli_login::deny,

        crate::routers::health::health,
        crate::routers::health::ready,

        crate::routers::panel_domain::tls_ask,

        crate::routers::user::get_current_user,
        crate::routers::user::delete_own_account,
        crate::routers::user::check_account_deletion,
        crate::routers::user::request_account_deletion,
        crate::routers::user::get_permissions,
        crate::routers::user::list_sessions,

        crate::routers::passkey::list_passkeys,
        crate::routers::passkey::rename_passkey,
        crate::routers::passkey::delete_passkey,

        crate::routers::user::list_bookmarks,
        crate::routers::user::toggle_bookmark,
        crate::routers::user::revoke_session,
        crate::routers::user::update_profile,
        crate::routers::user::create_user_with_credentials,
        crate::routers::user::list_users,
        crate::routers::user::create_user,
        crate::routers::user::get_user,
        crate::routers::user::update_user,
        crate::routers::user::delete_user,

        crate::routers::organization::list_organizations,
        crate::routers::organization::create_organization,
        crate::routers::organization::list_my_organizations,

        crate::routers::groups::get_capability_matrix,
        crate::routers::groups::list_groups,
        crate::routers::groups::create_group,

        crate::routers::env_vars::list_organization,
        crate::routers::env_vars::create_organization,
        crate::routers::env_vars::bulk_organization,
        crate::routers::env_vars::import_organization,
        crate::routers::env_vars::export_organization,
        crate::routers::env_vars::update_organization_variable,
        crate::routers::env_vars::delete_organization_variable,

        crate::routers::groups::get_group,
        crate::routers::groups::update_group,
        crate::routers::groups::delete_group,
        crate::routers::groups::add_group_members,
        crate::routers::groups::remove_group_member,

        crate::routers::service_user::list_service_users,
        crate::routers::service_user::create_service_user,
        crate::routers::service_user::get_service_user,
        crate::routers::service_user::update_service_user,
        crate::routers::service_user::delete_service_user,
        crate::routers::service_user::list_service_user_keys,
        crate::routers::service_user::create_service_user_key,

        crate::routers::organization::get_organization,
        crate::routers::organization::update_organization,
        crate::routers::organization::delete_organization,
        crate::routers::organization::set_default_organization,
        crate::routers::organization::activate_organization,
        crate::routers::organization::transfer_ownership,
        crate::routers::organization::preview_organization_deletion,
        crate::routers::organization::list_members,
        crate::routers::organization::update_member_role,
        crate::routers::organization::update_member_permissions,
        crate::routers::organization::remove_member,
        crate::routers::organization::list_invitations,
        crate::routers::organization::invite_member,
        crate::routers::organization::remove_invitation,

        crate::routers::sso::list_providers,
        crate::routers::sso::create_provider,
        crate::routers::sso::get_provider,
        crate::routers::sso::update_provider,
        crate::routers::sso::delete_provider,
        crate::routers::sso::get_enforce_sso,
        crate::routers::sso::set_enforce_sso,
        crate::routers::sso::get_trusted_origins,
        crate::routers::sso::set_trusted_origins,

        crate::routers::project::list_projects,
        crate::routers::project::create_project,
        crate::routers::project::get_project,
        crate::routers::project::update_project,
        crate::routers::project::delete_project,
        crate::routers::project::duplicate_project,

        crate::routers::dependencies::list_project,
        crate::routers::dependencies::add,
        crate::routers::dependencies::remove,

        crate::routers::compose_policy::get_policy,
        crate::routers::compose_policy::update_policy,
        crate::routers::edge::list_rules,
        crate::routers::edge::create_rule,
        crate::routers::edge::get_rule,
        crate::routers::edge::update_rule,
        crate::routers::edge::delete_rule,
        crate::routers::edge::evaluate_rules_endpoint,
        crate::routers::edge::validate_rule_endpoint,
        crate::routers::edge::get_settings,
        crate::routers::edge::update_settings,
        crate::routers::edge::list_hits,
        crate::routers::edge::purge_cache,
        crate::routers::edge::list_signatures,
        crate::routers::access_gate::get_gate,
        crate::routers::access_gate::put_gate,
        crate::routers::access_gate::remove_gate,
        crate::routers::access_gate::sign_out,
        crate::routers::edge::entry,
        crate::routers::edge::gate_return,
        crate::routers::edge::gate_handoff,
        crate::routers::edge::gate_sign_out,
        crate::routers::edge::challenge_issue,
        crate::routers::edge::challenge_solve,
        crate::routers::delivery::get_delivery,
        crate::routers::delivery::update_delivery,

        crate::routers::project::project_home_stats,
        crate::routers::project::search_projects,
        crate::routers::project::get_onboarding_status,
        crate::routers::project::complete_onboarding,
        crate::routers::project::list_projects_for_permissions,

        crate::routers::environment::list_environments,
        crate::routers::environment::create_environment,
        crate::routers::environment::duplicate_environment,
        crate::routers::environment::update_environment,
        crate::routers::environment::delete_environment,
        crate::routers::environment::search_environments,

        crate::routers::server::list_servers,
        crate::routers::server::create_server,
        crate::routers::server::count,
        crate::routers::server::get_server,
        crate::routers::server::update_server,
        crate::routers::server::delete_server,
        crate::routers::server::test_connection,

        crate::routers::env_vars::list_server,
        crate::routers::env_vars::create_server,
        crate::routers::env_vars::bulk_server,
        crate::routers::env_vars::import_server,
        crate::routers::env_vars::export_server,
        crate::routers::env_vars::update_server_variable,
        crate::routers::env_vars::delete_server_variable,

        crate::routers::server::validate,
        crate::routers::server::get_server_metrics,

        crate::routers::metrics::container_histories,
        crate::routers::metrics::container_history,

        crate::routers::server::get_server_time,
        crate::routers::server::get_default_command,
        crate::routers::server::with_ssh_key,
        crate::routers::server::setup,
        crate::routers::server::setup_with_logs,

        crate::routers::agent::status,
        crate::routers::agent::uninstall,
        crate::routers::agent::install,
        crate::routers::agent::upgrade,
        crate::routers::agent::rotate_token,
        crate::routers::agent::revoke_token,

        crate::routers::agent_transport::status,
        crate::routers::agent_transport::set_transport,
        crate::routers::agent_transport::issue_onboarding_key,
        crate::routers::agent_transport::rotate_all_tokens,
        crate::routers::mesh::status,
        crate::routers::mesh::preflight,
        crate::routers::mesh::enable,
        crate::routers::mesh::disable,
        crate::routers::mesh::service_dns_list,
        crate::routers::mesh::service_dns_apply,
        crate::routers::federation::promote_bundle,
        crate::routers::federation::list_peers,
        crate::routers::federation::create_peer,
        crate::routers::federation::delete_peer,
        crate::routers::federation::sync_peer_endpoint,
        crate::routers::federation::remote_action,
        crate::routers::federation::list_grants,
        crate::routers::federation::create_grant,
        crate::routers::federation::revoke_grant,
        crate::routers::federation::promote_import,
        crate::routers::placement::issue_enrollment_token,
        crate::routers::placement::list_workers,
        crate::routers::placement::get_placement,
        crate::routers::placement::put_placement,
        crate::routers::placement::apply_placement,
        crate::routers::placement::delete_placement,
        crate::routers::policies::list_policies,
        crate::routers::policies::create_policy,
        crate::routers::policies::test_policy,
        crate::routers::policies::delete_policy,
        crate::routers::policies::put_scale,
        crate::routers::policies::scale_tick,
        crate::routers::policies::wake,
        crate::routers::pg_clusters::create_cluster,
        crate::routers::pg_clusters::get_cluster,
        crate::routers::pg_clusters::setup_replication,
        crate::routers::pg_clusters::failover,
        crate::routers::pg_clusters::auto_failover_check,
        crate::routers::pg_clusters::delete_cluster,

        crate::routers::log_drain::status,
        crate::routers::log_drain::save,
        crate::routers::log_drain::remove,

        crate::routers::traffic::server_status,
        crate::routers::traffic::update_server,

        crate::routers::telemetry_provider::list,
        crate::routers::telemetry_provider::create,
        crate::routers::telemetry_provider::types,
        crate::routers::telemetry_provider::test,
        crate::routers::telemetry_provider::server_status,
        crate::routers::telemetry_provider::one,
        crate::routers::telemetry_provider::update,
        crate::routers::telemetry_provider::remove,
        crate::routers::telemetry_provider::test_saved,
        crate::routers::telemetry_provider::deploy,
        crate::routers::telemetry_provider::remove_on_server,
        crate::routers::observability::get_settings,
        crate::routers::observability::update_settings,
        crate::routers::app_services::get_settings,
        crate::routers::app_services::update_settings,
        crate::routers::app_services::generate_dkim,
        crate::routers::app_services::send_email_management,
        crate::routers::app_services::sdk_send_email,
        crate::routers::app_services::list_messages,
        crate::routers::app_services::list_message_events,
        crate::routers::app_services::record_email_event,
        crate::routers::app_services::kv_list_management,
        crate::routers::app_services::blob_list_management,
        crate::routers::app_services::list_flags,
        crate::routers::app_services::create_flag,
        crate::routers::app_services::update_flag,
        crate::routers::app_services::delete_flag,
        crate::routers::app_services::sdk_kv_list,
        crate::routers::app_services::sdk_kv_get,
        crate::routers::app_services::sdk_kv_put,
        crate::routers::app_services::sdk_kv_delete,
        crate::routers::app_services::sdk_kv_incr,
        crate::routers::app_services::sdk_blob_list,
        crate::routers::app_services::sdk_blob_put,
        crate::routers::app_services::sdk_blob_get,
        crate::routers::app_services::sdk_blob_delete,
        crate::routers::app_services::sdk_flags_snapshot,
        crate::routers::app_services::track_open,
        crate::routers::app_services::track_click,
        crate::routers::observability::traces,
        crate::routers::observability::metrics,
        crate::routers::observability::logs,
        crate::routers::observability::list_dashboards,
        crate::routers::observability::create_dashboard,
        crate::routers::observability::delete_dashboard,
        crate::routers::observability::errors,
        crate::routers::observability::update_error_group,
        crate::routers::observability::list_error_rules,
        crate::routers::observability::create_error_rule,
        crate::routers::observability::delete_error_rule,
        crate::routers::observability::analytics_report,
        crate::routers::observability::replays,
        crate::routers::observability::list_monitors,
        crate::routers::observability::create_monitor,
        crate::routers::observability::update_monitor,
        crate::routers::observability::delete_monitor,
        crate::routers::observability::check_monitor,
        crate::routers::observability::list_cron_monitors,
        crate::routers::observability::create_cron_monitor,
        crate::routers::observability::delete_cron_monitor,
        crate::routers::observability::list_alarms,
        crate::routers::observability::silence_alarm,
        crate::routers::observability::list_status_pages,
        crate::routers::observability::create_status_page,
        crate::routers::observability::get_status_page,
        crate::routers::observability::update_status_page,
        crate::routers::observability::delete_status_page,
        crate::routers::observability::create_incident,
        crate::routers::observability::update_incident,
        crate::routers::observability::revenue_report,
        crate::routers::observability::request_report,
        crate::routers::observability_ingest::otlp_ingest,
        crate::routers::observability_ingest::sentry_envelope,
        crate::routers::observability_ingest::sentry_store,
        crate::routers::observability_ingest::analytics_collect,
        crate::routers::observability_ingest::analytics_script,
        crate::routers::observability_ingest::replay_ingest,
        crate::routers::observability_ingest::agent_logs,
        crate::routers::observability_ingest::request_logs_ingest,
        crate::routers::observability_ingest::cron_checkin,
        crate::routers::observability_ingest::revenue_webhook,
        crate::routers::observability_ingest::public_status,
        crate::routers::observability_ingest::sentry_envelope_canonical,
        crate::routers::observability_ingest::sentry_store_canonical,

        crate::routers::server::security,
        crate::routers::server::public_ip,
        crate::routers::server::build_servers,
        crate::routers::server::setup_server,
        crate::routers::server::get_builds_concurrency,
        crate::routers::server::update_builds_concurrency,
        crate::routers::server::get_deployment_queue_limit,
        crate::routers::server::update_deployment_queue_limit,
        crate::routers::server::get_server_proxy,
        crate::routers::server::switch_server_proxy,
        crate::routers::server::get_server_wildcard_domain,
        crate::routers::server::update_server_wildcard_domain,

        crate::routers::cloudflare_tunnel::status,
        crate::routers::cloudflare_tunnel::enable,
        crate::routers::cloudflare_tunnel::disable,
        crate::routers::cloudflare_tunnel::update,

        crate::routers::server_ca::status,
        crate::routers::server_ca::download,
        crate::routers::server_ca::generate,
        crate::routers::server_ca::rotate,

        crate::routers::proxy_ops::get_server_proxy_version,
        crate::routers::proxy_ops::upgrade_server_proxy,
        crate::routers::proxy_ops::get_server_proxy_overview,
        crate::routers::proxy_ops::reconcile_server_proxy,

        crate::routers::proxy_discovery::discover_routers,
        crate::routers::proxy_discovery::import_routers,

        crate::routers::acme::list_acme_certificates,
        crate::routers::acme::delete_acme_certificates,
        crate::routers::acme::delete_acme_certificate,
        crate::routers::acme::list_acme_snapshots,
        crate::routers::acme::create_acme_snapshot,
        crate::routers::acme::restore_acme_snapshot,
        crate::routers::acme::delete_acme_snapshot,

        crate::routers::forward_auth::get_forward_auth,
        crate::routers::forward_auth::remove_forward_auth,
        crate::routers::forward_auth::deploy_forward_auth,

        crate::routers::proxy_ops::get_panel_port,
        crate::routers::proxy_ops::set_panel_port,

        crate::routers::server::check_server_prerequisites,
        crate::routers::server::sysbox_status,
        crate::routers::server::install_sysbox,

        crate::routers::server_security::fail2ban_status,
        crate::routers::server_security::configure_fail2ban,
        crate::routers::server_security::set_fail2ban_enabled,
        crate::routers::server_security::ban_ip,
        crate::routers::server_security::unban_ip,
        crate::routers::server_security::exposed_ports,
        crate::routers::server_security::ssh_security,
        crate::routers::server_security::update_ssh_settings,
        crate::routers::server_security::remove_authorized_key,
        crate::routers::server_security::pending_updates,
        crate::routers::server_security::update_package,
        crate::routers::server_security::update_all_packages,
        crate::routers::server_security::automatic_security_updates,
        crate::routers::server_security::configure_automatic_security_updates,
        crate::routers::server_security::reboot_server,
        crate::routers::server_security::read_job_logs,
        crate::routers::server_security::server_activity,
        crate::routers::server_security::terminal_controls,
        crate::routers::server_security::update_terminal_controls,

        crate::routers::registry::server_registries,
        crate::routers::registry::attach_server_registries,

        crate::routers::server_security::disconnect_session,

        crate::routers::server_host::act_on_all_containers,
        crate::routers::server_host::processes,
        crate::routers::server_host::log_units,
        crate::routers::server_host::unit_logs,

        crate::routers::server_health::get_health,
        crate::routers::server_health::update_health,
        crate::routers::server_health::check_now,
        crate::routers::server_health::list_cleanup_executions,
        crate::routers::server_health::run_cleanup,

        crate::routers::terminals::list_terminals,
        crate::routers::terminals::create_terminal,
        crate::routers::terminals::execute,
        crate::routers::terminals::get_terminal,
        crate::routers::terminals::delete_terminal,

        crate::routers::cloud::list_tokens,
        crate::routers::cloud::create_token,
        crate::routers::cloud::get_token,
        crate::routers::cloud::update_token,
        crate::routers::cloud::delete_token,
        crate::routers::cloud::validate_token,
        crate::routers::cloud::list_regions,
        crate::routers::cloud::list_sizes,
        crate::routers::cloud::list_images,
        crate::routers::cloud::list_ssh_keys,
        crate::routers::cloud::create_cloud_server,
        crate::routers::cloud::list_init_scripts,
        crate::routers::cloud::create_init_script,
        crate::routers::cloud::get_init_script,
        crate::routers::cloud::update_init_script,
        crate::routers::cloud::delete_init_script,
        crate::routers::cloud::server_cloud,
        crate::routers::cloud::retry_provision,
        crate::routers::cloud::read_provision_logs,

        crate::routers::server_transfer::import_check,
        crate::routers::server_transfer::import,
        crate::routers::server_transfer::import_status,
        crate::routers::server_transfer::get_transfer,
        crate::routers::server_transfer::start_transfer,
        crate::routers::server_transfer::read_logs,

        crate::routers::application::list_applications,
        crate::routers::application::create_application,
        crate::routers::application::search,

        crate::routers::ci_token::list_ci_tokens,
        crate::routers::ci_token::create_ci_token,
        crate::routers::ci_token::revoke_ci_token,

        crate::routers::preset::detect_preset,

        crate::routers::ci_token::register_image,

        crate::routers::application::get_application,
        crate::routers::application::update_application,
        crate::routers::application::delete_application,

        crate::routers::traffic::application_traffic,

        crate::routers::app_health::status,
        crate::routers::app_health::update,
        crate::routers::app_health::remove,
        crate::routers::app_health::results,

        crate::routers::application::deploy,
        crate::routers::application::stop,
        crate::routers::application::start,
        crate::routers::application::pause,
        crate::routers::application::unpause,
        crate::routers::application::redeploy,
        crate::routers::application::reload,
        crate::routers::application::list_servers,
        crate::routers::application::add_server,
        crate::routers::application::get_environment,
        crate::routers::application::save_environment,

        crate::routers::env_vars::list_application,
        crate::routers::env_vars::create_application,
        crate::routers::env_vars::bulk_application,
        crate::routers::env_vars::import_application,
        crate::routers::env_vars::export_application,

        crate::routers::preset::prefill_application_env,

        crate::routers::env_vars::update_application_variable,
        crate::routers::env_vars::delete_application_variable,

        crate::routers::application::save_build_type,
        crate::routers::application::save_github_provider,
        crate::routers::application::save_gitlab_provider,
        crate::routers::application::save_bitbucket_provider,
        crate::routers::application::save_gitea_provider,
        crate::routers::application::save_docker_provider,
        crate::routers::application::save_git_provider,
        crate::routers::application::save_dockerfile_provider,
        crate::routers::application::disconnect_git_provider,
        crate::routers::application::mark_running,
        crate::routers::application::cancel_deployment,
        crate::routers::application::clean_queues,
        crate::routers::application::clear_deployments,
        crate::routers::application::kill_build,
        crate::routers::application::refresh_token,

        crate::routers::manual_webhook::manual_webhooks,
        crate::routers::manual_webhook::set_manual_webhook_secret,
        crate::routers::manual_webhook::delete_manual_webhook_secret,

        crate::routers::application::read_traefik_config,
        crate::routers::application::update_traefik_config,
        crate::routers::application::read_app_monitoring,
        crate::routers::application::read_logs,
        crate::routers::application::move_application,

        crate::routers::transfer::clone_application,
        crate::routers::transfer::move_application_server,

        crate::routers::dependencies::list_application,
        crate::routers::dependencies::add_application,
        crate::routers::dependencies::remove_application,

        crate::routers::application::deploy_nginx_quickstart,

        crate::routers::adopt::adopt_container,

        crate::routers::image_update::run_now,

        crate::routers::preview_deployment::preview_deploy,
        crate::routers::preview_deployment::destroy_preview_deploy,
        crate::routers::preview_deployment::redeploy_preview_deploy,

        crate::routers::patch::list_application_patches,
        crate::routers::patch::ensure_application_repo,
        crate::routers::patch::read_application_repo_directories,
        crate::routers::patch::read_application_repo_file,
        crate::routers::patch::save_application_file_as_patch,
        crate::routers::patch::mark_application_file_for_deletion,

        crate::routers::compose::list_composes,
        crate::routers::compose::create_compose,
        crate::routers::compose::search,

        crate::routers::compose_discovery::discover,
        crate::routers::compose_discovery::adopt_project,

        crate::routers::compose::get_compose,
        crate::routers::compose::update_compose,
        crate::routers::compose::delete_compose,

        crate::routers::traffic::compose_traffic,

        crate::routers::compose::deploy,
        crate::routers::compose::stop,
        crate::routers::compose::start,
        crate::routers::compose::pause,
        crate::routers::compose::unpause,
        crate::routers::compose::start_service,
        crate::routers::compose::stop_service,
        crate::routers::compose::restart_service,
        crate::routers::compose::run_service,

        crate::routers::compose_databases::list_service_databases,
        crate::routers::compose_databases::schedule_service_database_backup,

        crate::routers::compose::commit,
        crate::routers::compose::redeploy,
        crate::routers::compose::cancel_deployment,
        crate::routers::compose::clean_queues,
        crate::routers::compose::clear_deployments,
        crate::routers::compose::kill_build,
        crate::routers::compose::refresh_token,
        crate::routers::compose::disconnect_git_provider,
        crate::routers::compose::read_logs,
        crate::routers::compose::move_compose,

        crate::routers::transfer::clone_compose,
        crate::routers::transfer::move_compose_server,
        crate::routers::transfer::move_compose_stateless,

        crate::routers::dependencies::list_compose,
        crate::routers::dependencies::add_compose,
        crate::routers::dependencies::remove_compose,

        crate::routers::compose::load_services,
        crate::routers::compose::load_mounts_by_service,
        crate::routers::compose::fetch_source_type,
        crate::routers::compose::get_converted_compose,
        crate::routers::compose::randomize_compose,
        crate::routers::compose::isolated_deployment,
        crate::routers::compose::get_default_command,
        crate::routers::compose::get_environment,
        crate::routers::compose::save_environment,

        crate::routers::env_vars::list_compose,
        crate::routers::env_vars::create_compose,
        crate::routers::env_vars::bulk_compose,
        crate::routers::env_vars::import_compose,
        crate::routers::env_vars::export_compose,

        crate::routers::preset::prefill_compose_env,

        crate::routers::env_vars::update_compose_variable,
        crate::routers::env_vars::delete_compose_variable,

        crate::routers::patch::list_compose_patches,
        crate::routers::patch::ensure_compose_repo,
        crate::routers::patch::read_compose_repo_directories,
        crate::routers::patch::read_compose_repo_file,
        crate::routers::patch::save_compose_file_as_patch,
        crate::routers::patch::mark_compose_file_for_deletion,

        crate::routers::compose::templates,
        crate::routers::compose::get_tags,
        crate::routers::compose::refresh_templates,
        crate::routers::compose::process_template,
        crate::routers::compose::preview_template,
        crate::routers::compose::deploy_template,
        crate::routers::compose::template_generated_values,
        crate::routers::compose::import_compose,
        crate::routers::compose::ai_suggest,
        crate::routers::compose::ai_deploy,

        crate::routers::deployment::list_deployments,
        crate::routers::deployment::queue_list,

        crate::routers::task::list_tasks,
        crate::routers::task::get_task,
        crate::routers::task::cancel_task,
        crate::routers::task::list_templates,
        crate::routers::task::create_template,
        crate::routers::task::get_template,
        crate::routers::task::delete_template,
        crate::routers::task::run_template,

        crate::routers::builder::list_builders,
        crate::routers::builder::create_builder,
        crate::routers::builder::get_builder,
        crate::routers::builder::update_builder,
        crate::routers::builder::delete_builder,

        crate::routers::build::list_builds,
        crate::routers::build::create_build,
        crate::routers::build::get_build,
        crate::routers::build::update_build,
        crate::routers::build::delete_build,
        crate::routers::build::deploy_build,
        crate::routers::build::list_versions,
        crate::routers::build::monthly_stats,
        crate::routers::build::read_run_logs,

        crate::routers::deployment::list_by_type,
        crate::routers::deployment::list_centralized,
        crate::routers::deployment::list_by_application,
        crate::routers::deployment::list_by_compose,
        crate::routers::deployment::list_by_server,
        crate::routers::deployment::get_deployment,
        crate::routers::deployment::remove_deployment,
        crate::routers::deployment::kill_process,
        crate::routers::deployment::read_logs,

        crate::routers::docker::list_containers,
        crate::routers::docker::inspect_container,
        crate::routers::docker::get_config,
        crate::routers::docker::remove_container,
        crate::routers::docker::start_container,
        crate::routers::docker::stop_container,
        crate::routers::docker::restart_container,
        crate::routers::docker::pause_container,
        crate::routers::docker::unpause_container,
        crate::routers::docker::kill_container,
        crate::routers::docker::get_containers_by_app_name,
        crate::routers::docker::get_containers_by_app_label,
        crate::routers::docker::get_stack_containers,
        crate::routers::docker::get_service_containers,
        crate::routers::docker::list_images,
        crate::routers::docker::list_networks,
        crate::routers::docker::list_volumes,

        crate::routers::docker_image::get_image_config,
        crate::routers::docker_image::remove_image,
        crate::routers::docker_image::get_build_cache,
        crate::routers::docker_image::get_image_history,
        crate::routers::docker_image::prune_buildx,

        crate::routers::docker::get_events,
        crate::routers::docker::server_health,
        crate::routers::docker::explore_container_list,
        crate::routers::docker::explore_container_read,
        crate::routers::docker::explore_container_write,
        crate::routers::docker::explore_container_delete,
        crate::routers::docker::get_volume_config,
        crate::routers::docker::get_volume_size,
        crate::routers::docker::delete_volume,
        crate::routers::docker::explore_volume_list,
        crate::routers::docker::explore_volume_read,
        crate::routers::docker::explore_volume_write,
        crate::routers::docker::explore_volume_delete,

        crate::routers::network::list_networks,
        crate::routers::network::create_network,
        crate::routers::network::sync_networks,
        crate::routers::network::resync_networks,
        crate::routers::network::import_network,
        crate::routers::network::prune_networks,
        crate::routers::network::inspect_network,
        crate::routers::network::remove_network,
        crate::routers::network::recreate_network,
        crate::routers::network::connect_network,
        crate::routers::network::disconnect_network,

        crate::routers::overview::overview,
        crate::routers::overview::services,
        crate::routers::overview::backups,
        crate::routers::overview::domains,

        crate::routers::domain::list_domains,
        crate::routers::domain::create_domain,
        crate::routers::domain::detect_cdn_provider,
        crate::routers::domain::validate_domain,
        crate::routers::domain::can_generate_traefik_me_domains,
        crate::routers::domain::generate_traefik_me_domain_route,
        crate::routers::domain::toggle_domain,
        crate::routers::domain::set_primary_domain,
        crate::routers::domain::unset_primary_domain,

        crate::routers::managed_dns::domain_connect_url,

        crate::routers::domain::get_domain,
        crate::routers::domain::update_domain,
        crate::routers::domain::delete_domain,

        crate::routers::dns_provider::list_dns_providers,
        crate::routers::dns_provider::create_dns_provider,
        crate::routers::dns_provider::get_dns_provider,
        crate::routers::dns_provider::update_dns_provider,
        crate::routers::dns_provider::delete_dns_provider,
        crate::routers::dns_provider::test_dns_provider_connection,
        crate::routers::dns_provider::list_dns_zones,

        crate::routers::managed_dns::sync_dns_zones,
        crate::routers::managed_dns::get_managed_dns,
        crate::routers::managed_dns::update_dns_record,

        crate::routers::dns_provider::list_dns_records,
        crate::routers::dns_provider::create_dns_record,
        crate::routers::dns_provider::delete_dns_record,

        crate::routers::vault_provider::list_vault_providers,
        crate::routers::vault_provider::create_vault_provider,
        crate::routers::vault_provider::get_vault_provider,
        crate::routers::vault_provider::update_vault_provider,
        crate::routers::vault_provider::delete_vault_provider,
        crate::routers::vault_provider::test_vault_provider_connection,
        crate::routers::vault_provider::list_vault_secret_names,

        crate::routers::secret_manager::get_application,
        crate::routers::secret_manager::put_application,
        crate::routers::secret_manager::delete_application,
        crate::routers::secret_manager::secrets_application,
        crate::routers::secret_manager::import_application,
        crate::routers::secret_manager::get_compose,
        crate::routers::secret_manager::put_compose,
        crate::routers::secret_manager::delete_compose,
        crate::routers::secret_manager::secrets_compose,
        crate::routers::secret_manager::import_compose,

        crate::routers::certificate::list_certificates,
        crate::routers::certificate::upload_certificate,
        crate::routers::certificate::get_certificate,
        crate::routers::certificate::update_certificate,
        crate::routers::certificate::delete_certificate,

        crate::routers::registry::list_registries,
        crate::routers::registry::create_registry,
        crate::routers::registry::get_registry,
        crate::routers::registry::update_registry,
        crate::routers::registry::delete_registry,
        crate::routers::registry::test_registry_connection,

        crate::routers::ssh_key::list_ssh_keys,
        crate::routers::ssh_key::create_ssh_key,
        crate::routers::ssh_key::generate_ssh_key,
        crate::routers::ssh_key::get_ssh_key,
        crate::routers::ssh_key::update_ssh_key,
        crate::routers::ssh_key::delete_ssh_key,

        crate::routers::api_key::list_api_keys,
        crate::routers::api_key::create_api_key,
        crate::routers::api_key::check_api_key_expiry,
        crate::routers::api_key::get_api_key,
        crate::routers::api_key::update_api_key,
        crate::routers::api_key::delete_api_key,
        crate::routers::api_key::revoke_api_key,

        crate::routers::notification::list_notifications,
        crate::routers::notification::create_notification,
        crate::routers::notification::list_channels,
        crate::routers::notification::list_events,
        crate::routers::notification::get_email_providers,

        crate::routers::notification_alerts::list_alerts,
        crate::routers::notification_alerts::get_alert,
        crate::routers::notification_alerts::close_alert,
        crate::routers::notification_alerts::list_routes,
        crate::routers::notification_alerts::create_route,
        crate::routers::notification_alerts::get_route,
        crate::routers::notification_alerts::update_route,
        crate::routers::notification_alerts::delete_route,
        crate::routers::notification_alerts::routing_coverage,
        crate::routers::notification_alerts::get_digest_settings,
        crate::routers::notification_alerts::update_digest_settings,
        crate::routers::notification_alerts::preview_weekly_digest,
        crate::routers::notification_alerts::send_weekly_digest_now,

        crate::routers::notification::get_notification,
        crate::routers::notification::update_notification,
        crate::routers::notification::delete_notification,
        crate::routers::notification::test_notification,
        crate::routers::notification::test_all_notifications,
        crate::routers::notification::create_slack,
        crate::routers::notification::update_slack,
        crate::routers::notification::test_slack,
        crate::routers::notification::create_discord,
        crate::routers::notification::update_discord,
        crate::routers::notification::test_discord,
        crate::routers::notification::create_telegram,
        crate::routers::notification::get_telegram,
        crate::routers::notification::update_telegram,
        crate::routers::notification::test_telegram,
        crate::routers::notification::create_email,
        crate::routers::notification::update_email,
        crate::routers::notification::test_email,
        crate::routers::notification::create_resend,
        crate::routers::notification::update_resend,
        crate::routers::notification::test_resend,
        crate::routers::notification::create_gotify,
        crate::routers::notification::update_gotify,
        crate::routers::notification::test_gotify,
        crate::routers::notification::create_ntfy,
        crate::routers::notification::update_ntfy,
        crate::routers::notification::test_ntfy,
        crate::routers::notification::create_mattermost,
        crate::routers::notification::update_mattermost,
        crate::routers::notification::test_mattermost,
        crate::routers::notification::create_pushover,
        crate::routers::notification::update_pushover,
        crate::routers::notification::test_pushover,
        crate::routers::notification::create_custom,
        crate::routers::notification::update_custom,
        crate::routers::notification::test_custom,
        crate::routers::notification::create_lark,
        crate::routers::notification::update_lark,
        crate::routers::notification::test_lark,
        crate::routers::notification::create_teams,
        crate::routers::notification::update_teams,
        crate::routers::notification::test_teams,

        crate::routers::backup::list_backups,
        crate::routers::backup::create_backup,
        crate::routers::backup::get_backup,
        crate::routers::backup::update_backup,
        crate::routers::backup::delete_backup,
        crate::routers::backup::restore_backup,
        crate::routers::backup::restore_with_logs,
        crate::routers::backup::restore_plan,
        crate::routers::backup::list_backup_files,
        crate::routers::backup::download_url,
        crate::routers::backup::list_backup_executions,
        crate::routers::backup::manual_backup_postgres,
        crate::routers::backup::manual_backup_mysql,
        crate::routers::backup::manual_backup_mariadb,
        crate::routers::backup::manual_backup_mongo,
        crate::routers::backup::manual_backup_libsql,
        crate::routers::backup::manual_backup_clickhouse,
        crate::routers::backup::manual_backup_sqlite,
        crate::routers::backup::manual_backup_postgis,
        crate::routers::backup::manual_backup_timescaledb,
        crate::routers::backup::manual_backup_compose,
        crate::routers::backup::manual_backup_webserver,
        crate::routers::backup::manual_backup_service_database,
        crate::routers::backup::restore_compose_volume,
        crate::routers::backup::restore_webserver,
        crate::routers::backup::restore_clickhouse,
        crate::routers::backup::restore_sqlite,

        crate::routers::schedule::list_schedules,
        crate::routers::schedule::create_schedule,
        crate::routers::schedule::get_schedule,
        crate::routers::schedule::update_schedule,
        crate::routers::schedule::delete_schedule,
        crate::routers::schedule::run_schedule_manually,
        crate::routers::schedule::list_executions,

        crate::routers::automation::list_procedures,
        crate::routers::automation::create_procedure,
        crate::routers::automation::get_procedure,
        crate::routers::automation::update_procedure,
        crate::routers::automation::delete_procedure,
        crate::routers::automation::run_procedure,
        crate::routers::automation::list_actions,
        crate::routers::automation::create_action,
        crate::routers::automation::get_action,
        crate::routers::automation::update_action,
        crate::routers::automation::delete_action,
        crate::routers::automation::run_action,
        crate::routers::automation::list_runs,
        crate::routers::automation::get_run,
        crate::routers::automation::cancel_run,
        crate::routers::automation::batch_preview,
        crate::routers::automation::batch_run,
        crate::routers::automation::list_automation_schedules,
        crate::routers::automation::create_automation_schedule,
        crate::routers::automation::update_automation_schedule,
        crate::routers::automation::delete_automation_schedule,
        crate::routers::automation::list_repos,
        crate::routers::automation::create_repo,
        crate::routers::automation::update_repo,
        crate::routers::automation::delete_repo,
        crate::routers::automation::run_repo,
        crate::routers::automation::list_syncs,
        crate::routers::automation::create_sync,
        crate::routers::automation::update_sync,
        crate::routers::automation::delete_sync,
        crate::routers::automation::preview_sync,
        crate::routers::automation::apply_sync,
        crate::routers::automation::commit_back_sync,
        crate::routers::automation::run_sync,
        crate::routers::automation::list_webhooks,
        crate::routers::automation::create_webhook,
        crate::routers::automation::delete_webhook,
        crate::routers::automation::trigger_webhook,
        crate::routers::automation::export_config,
        crate::routers::automation::import_config,
        crate::routers::automation::copy_config,
        crate::routers::automation::config_types,

        crate::routers::settings::get_settings,
        crate::routers::settings::update_settings,

        crate::routers::instance_variable::list,
        crate::routers::instance_variable::create,
        crate::routers::instance_variable::update,
        crate::routers::instance_variable::delete,

        crate::routers::settings::get_enterprise_status,
        crate::routers::settings::list_build_types,
        crate::routers::settings::reload_server,
        crate::routers::settings::clean_unused_images,
        crate::routers::settings::clean_unused_volumes,
        crate::routers::settings::clean_stopped_containers,
        crate::routers::settings::clean_docker_builder,
        crate::routers::settings::clean_docker_prune,
        crate::routers::settings::clean_all,
        crate::routers::settings::clean_monitoring,
        crate::routers::settings::clean_all_deployment_queue,
        crate::routers::settings::get_docker_disk_usage,
        crate::routers::settings::update_docker_cleanup,
        crate::routers::settings::save_ssh_private_key,
        crate::routers::settings::clean_ssh_private_key,
        crate::routers::settings::assign_domain_server,

        crate::routers::panel_domain::get_panel_domain,
        crate::routers::panel_domain::set_panel_domain,
        crate::routers::panel_domain::remove_panel_address,

        crate::routers::settings::get_server_ip,
        crate::routers::settings::update_server_ip,
        crate::routers::settings::reload_traefik,
        crate::routers::settings::toggle_dashboard,
        crate::routers::settings::read_traefik_config,
        crate::routers::settings::update_traefik_config,
        crate::routers::settings::read_webserver_traefik_config,
        crate::routers::settings::update_webserver_traefik_config,
        crate::routers::settings::read_middleware_traefik_config,
        crate::routers::settings::update_middleware_traefik_config,
        crate::routers::settings::read_traefik_env,
        crate::routers::settings::write_traefik_env,
        crate::routers::settings::have_traefik_dashboard_port_enabled,
        crate::routers::settings::read_traefik_file,
        crate::routers::settings::update_traefik_file,
        crate::routers::settings::delete_traefik_file,
        crate::routers::settings::read_directories,
        crate::routers::settings::get_traefik_ports,
        crate::routers::settings::update_traefik_ports,
        crate::routers::settings::get_oxploy_version,
        crate::routers::feature_maturity::get_feature_maturity,

        crate::routers::proxy_ops::check_proxy_versions,

        crate::routers::acme::check_certificate_expiry,

        crate::routers::update::get_update_data,
        crate::routers::update::update_server,
        crate::routers::update::get_update_status,
        crate::routers::update::get_changelog,
        crate::routers::update::get_auto_update,
        crate::routers::update::update_auto_update,
        crate::routers::settings::health_check,
        crate::routers::settings::check_infrastructure_health,
        crate::routers::settings::setup_gpu,
        crate::routers::settings::check_gpu_status,
        crate::routers::settings::is_cloud,
        crate::routers::settings::get_release_tag,
        crate::routers::settings::get_cloud_ips,
        crate::routers::settings::get_builds_concurrency,
        crate::routers::settings::update_builds_concurrency,
        crate::routers::settings::get_deployment_queue_limit,
        crate::routers::settings::update_deployment_queue_limit,
        crate::routers::settings::patch_deployment_queue_limit,
        crate::routers::settings::have_activate_requests,
        crate::routers::settings::toggle_requests,
        crate::routers::settings::read_stats_logs,
        crate::routers::settings::read_stats,
        crate::routers::settings::get_log_cleanup_status,
        crate::routers::settings::update_log_cleanup,
        crate::routers::settings::get_open_api_document,
        crate::routers::settings::get_registration_settings,
        crate::routers::settings::set_registration_settings,
        crate::routers::settings::get_passkey_settings,
        crate::routers::settings::set_passkey_settings,

        crate::routers::step_up::get_step_up_settings,
        crate::routers::step_up::set_step_up_settings,

        crate::routers::mcp::get_mcp_settings,
        crate::routers::mcp::set_mcp_settings,

        crate::routers::settings::get_api_ip_allowlist,
        crate::routers::settings::set_api_ip_allowlist,

        crate::routers::oauth_settings::list_providers,
        crate::routers::oauth_settings::get_provider,
        crate::routers::oauth_settings::upsert_provider,
        crate::routers::oauth_settings::delete_provider,

        crate::routers::monitoring::host_stats,

        crate::routers::metrics::fleet,

        crate::routers::monitoring::get_alert_thresholds,
        crate::routers::monitoring::update_alert_thresholds,
        crate::routers::monitoring::test_alert,
        crate::routers::monitoring::get_access_logs,
        crate::routers::monitoring::get_access_logs_summary,

        crate::routers::admin::ban_user,
        crate::routers::admin::unban_user,
        crate::routers::admin::force_password_reset,
        crate::routers::admin::impersonate_user,
        crate::routers::admin::stop_impersonation,

        crate::routers::ai::list_ai,
        crate::routers::ai::create_ai,
        crate::routers::ai::get_ai,
        crate::routers::ai::update_ai,
        crate::routers::ai::delete_ai,
        crate::routers::ai::get_ai_models,
        crate::routers::ai::test_ai_connection,
        crate::routers::ai::analyze_logs,
        crate::routers::ai::suggest_variants,
        crate::routers::ai::list_enabled_ai,
        crate::routers::ai_gateway::create_provider,
        crate::routers::ai_gateway::list_providers,
        crate::routers::ai_gateway::delete_provider,
        crate::routers::ai_gateway::create_key,
        crate::routers::ai_gateway::list_keys,
        crate::routers::ai_gateway::delete_key,
        crate::routers::ai_gateway::key_usage,
        crate::routers::ai_gateway::v1_chat_completions,
        crate::routers::ai_gateway::v1_embeddings,
        crate::routers::ai_gateway::v1_responses,
        crate::routers::ai_assistant::chat,
        crate::routers::ai_assistant::list_actions,
        crate::routers::ai_assistant::approve_action,
        crate::routers::ai_assistant::reject_action,
        crate::routers::ai_assistant::list_skills,
        crate::routers::ai_assistant::upsert_skill,
        crate::routers::ai_assistant::setup_info,
        crate::routers::ai_agents::create_workflow,
        crate::routers::ai_agents::list_workflows,
        crate::routers::ai_agents::run_workflow,
        crate::routers::ai_agents::list_runs,
        crate::routers::ai_agents::get_run,
        crate::routers::ai_agents::create_mcp_server,
        crate::routers::ai_agents::list_mcp_servers,
        crate::routers::sandboxes::create_sandbox,
        crate::routers::sandboxes::list_sandboxes,
        crate::routers::sandboxes::get_sandbox,
        crate::routers::sandboxes::exec_sandbox,
        crate::routers::sandboxes::stop_sandbox,
        crate::routers::sandboxes::create_preview,
        crate::routers::sandboxes::access_preview,
        crate::routers::ai::get_custom_providers,
        crate::routers::ai::save_custom_providers,

        crate::routers::cluster::cluster_status,
        crate::routers::cluster::join_cluster,
        crate::routers::cluster::leave_cluster,
        crate::routers::cluster::update_node,
        crate::routers::cluster::remove_node,
        crate::routers::cluster::join_tokens,
        crate::routers::cluster::add_node,
        crate::routers::cluster::add_manager,

        crate::routers::swarm::list_swarm_services,
        crate::routers::swarm::list_swarm_nodes,
        crate::routers::swarm::deploy_swarm_service,
        crate::routers::swarm::get_node_info,
        crate::routers::swarm::get_node_apps,
        crate::routers::swarm::get_app_info,
        crate::routers::swarm::get_app_stats,

        crate::routers::swarm_resources::inspect_service,
        crate::routers::swarm_resources::remove_service,
        crate::routers::swarm_resources::list_service_tasks,
        crate::routers::swarm_resources::list_tasks,
        crate::routers::swarm_resources::inspect_task,
        crate::routers::swarm_resources::list_stacks,
        crate::routers::swarm_resources::inspect_stack,
        crate::routers::swarm_resources::remove_stack,
        crate::routers::swarm_resources::list_secrets,
        crate::routers::swarm_resources::create_secret,
        crate::routers::swarm_resources::inspect_secret,
        crate::routers::swarm_resources::update_secret,
        crate::routers::swarm_resources::delete_secret,
        crate::routers::swarm_resources::rotate_secret,
        crate::routers::swarm_resources::list_configs,
        crate::routers::swarm_resources::create_config,
        crate::routers::swarm_resources::inspect_config,
        crate::routers::swarm_resources::update_config,
        crate::routers::swarm_resources::delete_config,
        crate::routers::swarm_resources::rotate_config,

        crate::routers::tag::list_tags,
        crate::routers::tag::create_tag,
        crate::routers::tag::get_tag,
        crate::routers::tag::update_tag,
        crate::routers::tag::delete_tag,
        crate::routers::tag::assign_tag,
        crate::routers::tag::unassign_tag,
        crate::routers::tag::bulk_assign_tag,

        crate::routers::git_provider::list_git_providers,
        crate::routers::git_provider::create_git_provider,
        crate::routers::git_provider::get_git_provider,
        crate::routers::git_provider::update_git_provider,
        crate::routers::git_provider::delete_git_provider,
        crate::routers::git_provider::test_git_provider,
        crate::routers::git_provider::toggle_share,

        crate::routers::webhook_delivery::list_webhook_deliveries,

        crate::routers::github::list_github_installations,
        crate::routers::github::list_repositories,
        crate::routers::github::list_branches,
        crate::routers::github::read_file,

        crate::routers::git_provider_account::read,
        crate::routers::git_provider_account::create,
        crate::routers::git_provider_account::update,
        crate::routers::git_provider_account::delete,

        crate::routers::github_manifest::start_manifest,
        crate::routers::github_manifest::install_url,
        crate::routers::github_manifest::app_permissions,
        crate::routers::github_manifest::manifest_callback,
        crate::routers::github_manifest::manifest_installed,

        crate::routers::github::refresh_github_token,

        crate::routers::repository_detect::detect_repository,

        crate::routers::gitlab::list_repositories,
        crate::routers::gitlab::list_branches,
        crate::routers::gitlab::read_file,
        crate::routers::gitlab::get_access_token,
        crate::routers::gitlab::refresh_token,

        crate::routers::bitbucket::list_repositories,
        crate::routers::bitbucket::list_branches,
        crate::routers::bitbucket::read_file,
        crate::routers::bitbucket::get_access_token,
        crate::routers::bitbucket::refresh_token,

        crate::routers::gitea::list_repositories,
        crate::routers::gitea::list_branches,
        crate::routers::gitea::read_file,
        crate::routers::gitea::get_access_token,
        crate::routers::gitea::refresh_token,

        crate::routers::destination::list_destinations,
        crate::routers::destination::create_destination,
        crate::routers::destination::get_destination,
        crate::routers::destination::update_destination,
        crate::routers::destination::delete_destination,
        crate::routers::destination::test_destination,
        crate::routers::destination::test_destination_unsaved,

        crate::routers::export::export_resource,

        crate::routers::patch::list_patches,
        crate::routers::patch::create_patch,
        crate::routers::patch::clean_patch_repos,
        crate::routers::patch::get_patch,
        crate::routers::patch::update_patch,
        crate::routers::patch::delete_patch,
        crate::routers::patch::apply_single_patch,
        crate::routers::patch::toggle_patch_enabled,
        crate::routers::patch::ensure_repo,
        crate::routers::patch::read_repo_directories,
        crate::routers::patch::read_repo_file,
        crate::routers::patch::save_file_as_patch,
        crate::routers::patch::mark_file_for_deletion,

        crate::routers::rollbacks::list_rollbacks,
        crate::routers::rollbacks::create_rollback,
        crate::routers::rollbacks::get_rollback,
        crate::routers::rollbacks::delete_rollback,
        crate::routers::rollbacks::restore_rollback,

        crate::routers::preview_deployment::list_preview_deployments,
        crate::routers::preview_deployment::create_preview_deployment,
        crate::routers::preview_deployment::get_preview_deployment,
        crate::routers::preview_deployment::delete_preview_deployment,

        crate::routers::database::list,
        crate::routers::database::create,
        crate::routers::database::search,
        crate::routers::database::get_database,
        crate::routers::database::delete,
        crate::routers::database::deploy,
        crate::routers::database::major_upgrade,
        crate::routers::database::stop,
        crate::routers::database::start,
        crate::routers::database::rebuild,
        crate::routers::database::reload,
        crate::routers::database::change_password,
        crate::routers::database::change_status,
        crate::routers::database::save_environment,
        crate::routers::database::save_connection,
        crate::routers::database::stats,
        crate::routers::database::read_logs,
        crate::routers::database::move_database,
        crate::routers::database::update,
        crate::routers::database::flush,
        crate::routers::database::download_ca,
        crate::routers::database::connection,
        crate::routers::database::describe_engines,

        crate::routers::database_admin::list_databases,
        crate::routers::database_admin::create_database,
        crate::routers::database_admin::drop_database,
        crate::routers::database_admin::list_users,
        crate::routers::database_admin::create_user,
        crate::routers::database_admin::grant,
        crate::routers::database_admin::drop_user,
        crate::routers::database_admin::query_stats,

        crate::routers::transfer::clone_postgres,
        crate::routers::transfer::move_postgres_server,
        crate::routers::transfer::clone_mysql,
        crate::routers::transfer::move_mysql_server,
        crate::routers::transfer::clone_mariadb,
        crate::routers::transfer::move_mariadb_server,
        crate::routers::transfer::clone_mongo,
        crate::routers::transfer::move_mongo_server,
        crate::routers::transfer::clone_redis,
        crate::routers::transfer::move_redis_server,
        crate::routers::transfer::clone_libsql,
        crate::routers::transfer::move_libsql_server,
        crate::routers::transfer::clone_engine_database,
        crate::routers::transfer::move_engine_database_server,
        crate::routers::transfer::list_transfers,
        crate::routers::transfer::clone_resource,
        crate::routers::transfer::move_resource,
        crate::routers::transfer::get_transfer,
        crate::routers::transfer::read_transfer_logs,
        crate::routers::transfer::resume_transfer,
        crate::routers::transfer::cancel_transfer,

        crate::routers::mount::list_mounts,
        crate::routers::mount::create_mount,
        crate::routers::mount::bulk_create_mounts,
        crate::routers::mount::bulk_delete_mounts,
        crate::routers::mount::list_named_by_app,
        crate::routers::mount::list_by_service,
        crate::routers::mount::get_mount,
        crate::routers::mount::update_mount,
        crate::routers::mount::delete_mount,

        crate::routers::port::list_ports,
        crate::routers::port::create_port,
        crate::routers::port::get_port,
        crate::routers::port::update_port,
        crate::routers::port::delete_port,

        crate::routers::security::list_security,
        crate::routers::security::create_security,
        crate::routers::security::get_security,
        crate::routers::security::update_security,
        crate::routers::security::delete_security,
        crate::routers::security::generate_security_config,

        crate::routers::redirects::list_redirects,
        crate::routers::redirects::create_redirect,
        crate::routers::redirects::get_redirect,
        crate::routers::redirects::update_redirect,
        crate::routers::redirects::delete_redirect,
        crate::routers::redirects::generate_redirect_config,

        crate::routers::volume_backups::list_volume_backups,
        crate::routers::volume_backups::create_volume_backup,
        crate::routers::volume_backups::get_volume_backup,
        crate::routers::volume_backups::update_volume_backup,
        crate::routers::volume_backups::delete_volume_backup,
        crate::routers::volume_backups::run_volume_backup_manually,
        crate::routers::volume_backups::restore_volume_backup_with_logs,

        crate::routers::custom_role::list_roles,
        crate::routers::custom_role::create_role,
        crate::routers::custom_role::get_statements,
        crate::routers::custom_role::update_role,
        crate::routers::custom_role::delete_role,
        crate::routers::custom_role::members_by_role,
        crate::routers::custom_role::get_role_permissions,
        crate::routers::custom_role::update_role_permissions,

        crate::routers::audit_log::list_audit_logs,
        crate::routers::audit_log::export_audit_logs,
        crate::routers::audit_log::get_audit_log,

        crate::routers::templates::list_templates,
        crate::routers::templates::get_template,
        crate::routers::templates::preview_template,
        crate::routers::templates::deploy_template,

        crate::routers::scim::list_providers,
        crate::routers::scim::create_provider,
        crate::routers::scim::delete_provider,
        crate::routers::scim::scim_list_users,
        crate::routers::scim::scim_create_user,
        crate::routers::scim::scim_get_user,
        crate::routers::scim::scim_put_user,
        crate::routers::scim::scim_delete_user,
        crate::routers::scim::scim_list_groups,
        crate::routers::scim::scim_create_group,
        crate::routers::scim::scim_get_group,
        crate::routers::scim::scim_patch_group,
        crate::routers::scim::scim_delete_group,

        crate::routers::sso::get_forward_auth,

        crate::routers::license::get_license,
        crate::routers::license::activate_license,
        crate::routers::license::deactivate_license,
        crate::routers::license::get_license_features,

        crate::routers::whitelabel::get_whitelabel,
        crate::routers::whitelabel::update_whitelabel,
        crate::routers::whitelabel::upload_logo,
        crate::routers::whitelabel::upload_favicon,
        crate::routers::whitelabel::delete_logo,
        crate::routers::whitelabel::delete_favicon,
        crate::routers::whitelabel::reset_whitelabel,

        crate::routers::docker::upload_file_to_container,

        crate::routers::application::upload,

        crate::routers::database::import,
        crate::routers::database::import_logical,

        crate::routers::application::deploy_by_token,

        crate::routers::compose::deploy_by_token,

        crate::routers::notification::receive_threshold_alert,

        crate::routers::admin::admin_setup,

        crate::routers::github::github_webhook,

        crate::routers::gitlab::gitlab_webhook,

        crate::routers::bitbucket::bitbucket_webhook,

        crate::routers::gitea::gitea_webhook,

        crate::routers::manual_webhook::soft_serve_webhook,

        crate::routers::whitelabel::public_whitelabel,
        crate::routers::whitelabel::serve_logo,
        crate::routers::whitelabel::serve_favicon,

        crate::routers::agent::ingest,

        crate::routers::agent_transport::enroll,
        crate::routers::agent_transport::connect,
        crate::routers::placement::enroll_worker,
        crate::routers::federation::agent_snapshot,
        crate::routers::federation::agent_action,
        crate::routers::policies::proxy_root,
        crate::routers::policies::proxy_path,

        crate::routers::resources::deploy,
        crate::routers::resources::list_resources,
        crate::routers::resources::search,

        crate::ws::terminal_ws,
        crate::ws::deployment_logs_ws,
        crate::ws::container_logs_ws,
        crate::ws::compose_service_logs_ws,
        crate::ws::container_terminal_ws,
        crate::ws::terminal_session_ws,
        crate::ws::container_stats_ws,
        crate::ws::drawer_logs_ws,

        crate::routers::prometheus::metrics,
    )
)]
pub struct ApiDoc;

/// The routes that exist only with the `billing` feature.
#[cfg(feature = "billing")]
#[derive(Debug, OpenApi)]
#[openapi(paths(
    crate::routers::billing::get_subscription,
    crate::routers::billing::list_plans,
    crate::routers::billing::create_checkout,
    crate::routers::billing::create_portal,
    crate::routers::billing::list_invoices,
    crate::routers::billing::handle_webhook,
))]
struct BillingDoc;

/// A router that is mounted once per database engine, each under its own slug: [`openapi_json`]
/// copies each of the paths of [`MOUNTED`] from the first slug to the others. The third column
/// keeps the id of a copy apart from the id of its source.
const MOUNTS: [(&str, &str, &str); 13] = [
    ("/postgres", "/mysql", "mysql"),
    ("/postgres", "/mariadb", "mariadb"),
    ("/postgres", "/mongo", "mongo"),
    ("/postgres", "/redis", "redis"),
    ("/postgres", "/libsql", "libsql"),
    ("/postgres", "/keydb", "keydb"),
    ("/postgres", "/dragonfly", "dragonfly"),
    ("/postgres", "/clickhouse", "clickhouse"),
    ("/postgres", "/sqlite", "sqlite"),
    ("/postgres", "/valkey", "valkey"),
    ("/postgres", "/postgis", "postgis"),
    ("/postgres", "/timescaledb", "timescaledb"),
    ("/postgres", "/rustfs", "rustfs"),
];

/// What follows the slug in every path [`MOUNTS`] copies: the engine router, and the import of
/// a dump into an engine.
const MOUNTED: [&str; 27] = [
    "/",
    "/search",
    "/{id}",
    "/{id}/deploy",
    "/{id}/deploy-with-logs",
    "/{id}/stop",
    "/{id}/start",
    "/{id}/rebuild",
    "/{id}/reload",
    "/{id}/change-password",
    "/{id}/change-status",
    "/{id}/save-environment",
    "/{id}/save-connection",
    "/{id}/stats",
    "/{id}/logs",
    "/{id}/move",
    "/{id}/update",
    "/{id}/flush",
    "/{id}/ca",
    "/{id}/connection",
    "/{id}/databases",
    "/{id}/databases/{name}/drop",
    "/{id}/users",
    "/{id}/users/{name}/privileges",
    "/{id}/users/{name}/drop",
    "/{id}/query-stats",
    "/{id}/import",
];

/// A handler that serves a second path. Each operation of the first path is copied to the
/// second, under an id of its own, before the mounts.
const ALIASES: [(&str, &str, &str); 24] = [
    ("/auth/force-password-reset", "/users/change-password", "users"),
    ("/sso/providers", "/forward-auth/providers", "forward_auth"),
    ("/github/{id}/account", "/gitlab/{id}/account", "gitlab"),
    ("/github/{id}/account", "/bitbucket/{id}/account", "bitbucket"),
    ("/github/{id}/account", "/gitea/{id}/account", "gitea"),
    ("/postgres/{id}/deploy", "/postgres/{id}/deploy-with-logs", "deploy_with_logs"),
    ("/keydb/{id}/clone", "/dragonfly/{id}/clone", "dragonfly"),
    ("/keydb/{id}/clone", "/clickhouse/{id}/clone", "clickhouse"),
    ("/keydb/{id}/clone", "/sqlite/{id}/clone", "sqlite"),
    ("/keydb/{id}/clone", "/valkey/{id}/clone", "valkey"),
    ("/keydb/{id}/clone", "/postgis/{id}/clone", "postgis"),
    ("/keydb/{id}/clone", "/timescaledb/{id}/clone", "timescaledb"),
    ("/keydb/{id}/clone", "/rustfs/{id}/clone", "rustfs"),
    ("/keydb/{id}/move-server", "/dragonfly/{id}/move-server", "dragonfly"),
    ("/keydb/{id}/move-server", "/clickhouse/{id}/move-server", "clickhouse"),
    ("/keydb/{id}/move-server", "/sqlite/{id}/move-server", "sqlite"),
    ("/keydb/{id}/move-server", "/valkey/{id}/move-server", "valkey"),
    ("/keydb/{id}/move-server", "/postgis/{id}/move-server", "postgis"),
    ("/keydb/{id}/move-server", "/timescaledb/{id}/move-server", "timescaledb"),
    ("/keydb/{id}/move-server", "/rustfs/{id}/move-server", "rustfs"),
    (
        "/postgres/{id}/databases/{database}/import",
        "/postgis/{id}/databases/{database}/import",
        "postgis",
    ),
    (
        "/postgres/{id}/databases/{database}/import",
        "/timescaledb/{id}/databases/{database}/import",
        "timescaledb",
    ),
    (
        "/postgres/{id}/databases/{database}/import",
        "/mysql/{id}/databases/{database}/import",
        "mysql",
    ),
    (
        "/postgres/{id}/databases/{database}/import",
        "/mariadb/{id}/databases/{database}/import",
        "mariadb",
    ),
];

/// The document with the version of this build, every mount and alias of a router, and an id
/// of its own for every operation.
///
/// Errors only when the document does not serialize, which no value in it can cause.
pub fn openapi_json() -> Result<serde_json::Value, serde_json::Error> {
    let mut doc = ApiDoc::openapi();
    env!("CARGO_PKG_VERSION").clone_into(&mut doc.info.version);
    #[cfg(feature = "billing")]
    doc.merge(BillingDoc::openapi());
    let mut document = serde_json::to_value(doc)?;
    add_security_schemes(&mut document);
    describe_responses(&mut document);
    for (from, to, slug) in ALIASES {
        copy_path(&mut document, from, to, slug);
    }
    for (from, to, slug) in MOUNTS {
        for sub in MOUNTED {
            let source = if sub == "/" { from.to_owned() } else { format!("{from}{sub}") };
            let target = if sub == "/" { to.to_owned() } else { format!("{to}{sub}") };
            copy_path(&mut document, &source, &target, slug);
        }
    }
    Ok(document)
}

/// Give every response of every operation a description.
///
/// The OpenAPI schema requires one, and most annotations name only a status and a body, which
/// `utoipa` publishes with no description at all: a schema validator (Spectral's `oas3-schema`)
/// rejects the document outright for it (1,465 responses when this was added, P16.S01). An
/// annotation that states a description keeps its own; the rest take the text of their status.
fn describe_responses(document: &mut serde_json::Value) {
    let Some(paths) = document.get_mut("paths").and_then(serde_json::Value::as_object_mut) else {
        return;
    };
    for item in paths.values_mut() {
        for method in ["get", "post", "put", "patch", "delete", "options", "head", "trace"] {
            let Some(operation) = item.get_mut(method).and_then(serde_json::Value::as_object_mut)
            else {
                continue;
            };
            let Some(responses) =
                operation.get_mut("responses").and_then(serde_json::Value::as_object_mut)
            else {
                continue;
            };
            for (code, response) in responses.iter_mut() {
                if let Some(response) = response.as_object_mut()
                    && !response.contains_key("description")
                {
                    response.insert("description".to_owned(), status_text(code).into());
                }
            }
        }
    }
}

/// The words for a status code, as `description` of a response that has none.
fn status_text(code: &str) -> String {
    match code {
        "200" => "OK",
        "201" => "Created",
        "202" => "Accepted",
        "204" => "No Content",
        "400" => "Bad Request",
        "401" => "Unauthorized",
        "403" => "Forbidden",
        "404" => "Not Found",
        "409" => "Conflict",
        "422" => "Unprocessable Entity",
        "429" => "Too Many Requests",
        "500" => "Internal Server Error",
        "501" => "Not Implemented",
        "502" => "Bad Gateway",
        "503" => "Service Unavailable",
        other => return format!("Status {other}"),
    }
    .to_owned()
}

/// Copy every operation of `from` to `to`, where nothing is served yet, and give each the id
/// of a copy: the id of its source, then `slug`.
fn copy_path(document: &mut serde_json::Value, from: &str, to: &str, slug: &str) {
    let Some(mut item) = document["paths"].get(from).cloned() else {
        return;
    };
    if document["paths"].get(to).is_some_and(|target| !target.is_null()) {
        return;
    }
    for method in ["get", "post", "put", "patch", "delete", "options", "head", "trace"] {
        let Some(op) = item.get_mut(method).and_then(serde_json::Value::as_object_mut) else {
            continue;
        };
        if let Some(id) = op.get("operationId").and_then(serde_json::Value::as_str) {
            op.insert("operationId".to_owned(), format!("{id}_{slug}").into());
        }
    }
    if let Some(paths) = document.get_mut("paths").and_then(serde_json::Value::as_object_mut) {
        paths.insert(to.to_owned(), item);
    }
}

/// The two ways a request proves who it is, for the `security` of the operations that take one.
fn add_security_schemes(document: &mut serde_json::Value) {
    let schemes = serde_json::json!({
        "sessionCookie": {"type": "apiKey", "in": "cookie", "name": "__Host-oxploy_session"},
        "bearerAuth": {"type": "http", "scheme": "bearer"}
    });
    if let Some(root) = document.as_object_mut() {
        let components =
            root.entry("components").or_insert_with(|| serde_json::json!({})).as_object_mut();
        if let Some(components) = components {
            components.insert("securitySchemes".to_owned(), schemes);
        }
    }
}

/// `GET /api/openapi.json` and the files of Swagger UI under `/api/docs`, for a principal that
/// may read the settings: the document and the metrics describe the whole instance.
pub fn routes(state: AppState) -> Router<AppState> {
    let swagger =
        Router::from(SwaggerUi::new("/api/docs").config(Config::from("/api/openapi.json")))
            .route_layer(axum::middleware::from_fn_with_state(
                state.clone(),
                require_settings_read,
            ));
    Router::new()
        .route(
            "/api/openapi.json",
            get(openapi_json_route)
                .route_layer(axum::middleware::from_fn(crate::error::shape_problem_json)),
        )
        .merge(swagger)
        .with_state(state)
}

/// `GET /api/openapi.json`.
#[utoipa::path(
    get,
    path = "/api/openapi.json",
    operation_id = "docs_openapi_json_route",
    tag = "docs",
    servers((url = "/")),
    responses((status = OK, description = "The OpenAPI document.")),
)]
async fn openapi_json_route(auth: AuthUser) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let document = openapi_json()
        .map_err(|e| ApiError::Internal(format!("the OpenAPI document does not serialize: {e}")))?;
    Ok(Json(document))
}

/// The gate of the files of Swagger UI: the same principal as the document.
async fn require_settings_read(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let (mut parts, body) = req.into_parts();
    let auth = AuthUser::from_request_parts(&mut parts, &state).await?;
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    Ok(next.run(Request::from_parts(parts, body)).await)
}
