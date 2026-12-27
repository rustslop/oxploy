//! Every scenario the runner knows.
//!
//! After `doctor` and `smoke` come the twelve scenarios of P01.S03, each
//! with its own file, in the order its table lists them, and then the
//! scenarios of the plans after it. A scenario for a feature that is not
//! built yet is registered with [`Scenario::waiting`], which names the plan
//! step that enables it.

pub mod access_gate;
pub mod access_log_toggle;
pub mod acme_management;
pub mod adopt_container;
pub mod ai_assistant;
pub mod ai_gateway;
pub mod ai_suggest_bundled;
pub mod ai_workflow;
pub mod app_bad_healthcheck_keeps_old;
pub mod app_container_options;
pub mod app_crash_reports_error;
pub mod app_custom_command;
pub mod app_deploy_hooks;
pub mod app_git_dockerfile;
pub mod app_git_heroku;
pub mod app_git_nixpacks;
pub mod app_git_paketo;
pub mod app_git_railpack;
pub mod app_health_monitor;
pub mod app_image_deploy;
pub mod app_limits_applied;
pub mod app_redeploy_zero_downtime;
pub mod app_rollback;
pub mod app_stop_start_delete;
pub mod app_zip_upload;
pub mod attack_mode;
pub mod automation_schedules;
pub mod backup_engines;
pub mod backup_history;
pub mod backup_options;
pub mod backup_restore_engines;
pub mod backup_restore_newest;
pub mod backup_restore_postgis;
pub mod backup_restore_postgres;
pub mod backup_rotation;
pub mod backup_safety_net;
pub mod certificate_update;
pub mod cli_everyday;
pub mod cli_login;
pub mod cloudflared_lifecycle;
pub mod compose_adopt;
pub mod compose_cascade_magic;
pub mod compose_content_default_raw;
pub mod compose_converted_raw_path;
pub mod compose_converted_stored_suffix;
pub mod compose_delete_confirm;
pub mod compose_delete_stack_volumes;
pub mod compose_delete_unreachable;
pub mod compose_deploy_log_path;
pub mod compose_empty_create_raw;
pub mod compose_git_magic;
pub mod compose_github_deploy;
pub mod compose_github_patch_repo;
pub mod compose_implicit_volumes;
pub mod compose_move;
pub mod compose_options;
pub mod compose_policy;
pub mod compose_raw_with_domain;
pub mod compose_remote_stop_start;
pub mod compose_service_ops;
pub mod compose_token_magic;
pub mod compose_workflow;
pub mod container_cpu_usage;
pub mod container_metrics_history;
pub mod crash_recovery;
pub mod cron_catchup;
pub mod db_admin;
pub mod db_config;
pub mod db_engines_extra;
pub mod db_import;
pub mod db_lifecycle;
pub mod db_major_upgrade;
pub mod db_new_engines_everywhere;
pub mod db_postgres_persistence;
pub mod db_tls;
pub mod delivery_profiles;
pub mod deploy_cancel;
pub mod doctor;
pub mod domain_basic;
pub mod domain_certificate;
pub mod domain_custom_plain_http;
pub mod domain_options;
pub mod domain_routing_options;
pub mod domain_toggle;
pub mod edge_cache;
pub mod edge_rules;
pub mod emergency_export;
pub mod env_flags;
pub mod federation;
pub mod flags_sdk;
pub mod forward_auth;
pub mod general_webhooks;
pub mod git_options;
pub mod global_variables;
pub mod jump_host;
pub mod kv_blob;
pub mod log_drains;
pub mod log_search;
pub mod multi_node_placement;
pub mod network_isolation;
pub mod network_policy;
pub mod notification_on_deploy;
pub mod otel_ingest;
pub mod panel_metrics;
pub mod panel_routes;
pub mod password_health;
pub mod patch_workflow;
pub mod pause_unpause;
pub mod postgres_failover;
pub mod postgres_pitr;
pub mod procedures;
pub mod provision_matrix;
pub mod proxy_container_name;
pub mod proxy_none;
pub mod proxy_ops;
pub mod proxy_port_overrides;
pub mod proxy_reconcile;
pub mod proxy_switch_routes;
pub mod proxy_switch_traffic;
pub mod proxy_watchdog;
pub mod queue_api;
pub mod queue_concurrency;
pub mod rbac_denied;
pub mod registry_cleanup;
pub mod repo_resource;
pub mod resource_sync;
pub mod restart_loop;
pub mod restore_plan;
pub mod saml_keycloak;
pub mod sandbox_isolation;
pub mod sandbox_isolation_firecracker;
pub mod scale_to_zero;
pub mod schedule_history;
pub mod scripted_actions;
pub mod sentry_ingest;
pub mod service_db_backup;
pub mod service_dependencies;
pub mod session_replay;
pub mod setup_token;
pub mod smoke;
pub mod soak;
pub mod ssh_pool;
pub mod status_reconcile;
pub mod step_up;
pub mod steps;
pub mod task_history;
pub mod telemetry_provider;
pub mod template_bundled_deploy;
pub mod template_coolify_uptime_kuma;
pub mod traefik_discovery;
pub mod traffic_trusted_proxies;
pub mod transactional_email;
pub mod two_node_agent_metrics;
pub mod two_node_agent_transport;
pub mod two_node_app_deploy;
pub mod two_node_backup_restore;
pub mod two_node_build_server;
pub mod two_node_compose_deploy;
pub mod two_node_db;
pub mod two_node_domain;
pub mod two_node_multi_destination;
pub mod two_node_smoke;
pub mod two_node_streams;
pub mod two_node_validate;
pub mod two_node_volume_copy;
pub mod update_from_previous;
pub mod uptime_status_page;
pub mod vault_secret_deploy;
pub mod volume_backup_restore;
pub mod volume_backup_schedule;
pub mod web_analytics;
pub mod webserver_restore_logs;
pub mod wireguard_mesh;

pub mod app_build_options;
pub mod app_github_deploy;
pub mod app_github_patch_repo;
pub mod build_cache_remote;
pub mod build_resource;
pub mod db_browser_nosql;
pub mod db_browser_sql;
pub mod devtools_groups_credentials;
pub mod devtools_importers;
pub mod image_auto_update;
pub mod image_scan;
pub mod npm_registry;
pub mod plugin_sample;
pub mod preview_deploy_log_path;
pub mod preview_fork_blocked;
pub mod preview_fork_head;
pub mod preview_fork_manual;
pub mod preview_git_source_branch;
pub mod preview_git_source_closed;
pub mod preview_git_source_webhook;
pub mod preview_lifecycle;
pub mod preview_public_no_mounts;
pub mod preview_public_no_secrets;
pub mod preview_status_own;
pub mod preview_teardown_race;
pub mod real_host;
pub mod server_bulk_actions;
pub mod server_health_jobs;
pub mod server_host_logs;
pub mod server_patching;
pub mod server_registries;
pub mod server_security_tools;
pub mod swarm_resources;
pub mod swarm_service_update_auth;
pub mod terminal_controls;
pub mod terminal_execute_bounds;
pub mod terminal_resize;
pub mod terminal_sessions;
pub mod terminal_ws;
pub mod two_node_resource_move;
use crate::runner::Scenario;

/// Every scenario, in the order `just e2e` runs them.
#[must_use]
pub fn all() -> Vec<Scenario> {
    vec![
        Scenario::runnable(
            "doctor",
            "Bring a clean environment up, install the product in it, create its admin, and tear it down",
            doctor::run,
        ),
        Scenario::runnable(
            "smoke",
            "Every check of the old smoke script, in one clean environment",
            smoke::run,
        ),
        Scenario::runnable(
            "app_image_deploy",
            "Docker image app deploys, gets a domain, and answers through the proxy",
            app_image_deploy::run,
        ),
        Scenario::runnable(
            "app_git_dockerfile",
            "Public Git repo with a Dockerfile builds and serves",
            app_git_dockerfile::run,
        ),
        Scenario::runnable(
            "app_git_nixpacks",
            "Same repo without a Dockerfile, using Nixpacks",
            app_git_nixpacks::run,
        ),
        Scenario::runnable(
            "app_redeploy_zero_downtime",
            "A request loop sees no failures during a redeploy",
            app_redeploy_zero_downtime::run,
        ),
        Scenario::runnable(
            "app_limits_applied",
            "CPU and memory limits appear on the running task",
            app_limits_applied::run,
        ),
        Scenario::runnable(
            "app_stop_start_delete",
            "Lifecycle works and delete leaves no Docker objects",
            app_stop_start_delete::run,
        ),
        Scenario::runnable(
            "compose_raw_with_domain",
            "Raw compose deploys and routes",
            compose_raw_with_domain::run,
        ),
        Scenario::runnable(
            "db_postgres_persistence",
            "Data survives a redeploy",
            db_postgres_persistence::run,
        ),
        Scenario::runnable(
            "backup_restore_postgres",
            "Backup to MinIO, drop data, restore, data is back",
            backup_restore_postgres::run,
        ),
        Scenario::runnable(
            "notification_on_deploy",
            "A deploy reaches the webhook sink",
            notification_on_deploy::run,
        ),
        Scenario::runnable(
            "crash_recovery",
            "Killing the server mid-deploy leaves no stuck state and the queue resumes",
            crash_recovery::run,
        ),
        Scenario::runnable(
            "rbac_denied",
            "A restricted member gets 404 on another project",
            rbac_denied::run,
        ),
        Scenario::two_nodes(
            "two_node_smoke",
            "The two-node topology: a remote node on the test network, registered over the API, and which node holds a service",
            two_node_smoke::run,
        ),
        Scenario::runnable(
            "compose_options",
            "Raw mode deploys byte-identical, fresh volumes need a confirm, build command runs",
            compose_options::run,
        ),
        Scenario::runnable(
            "compose_service_ops",
            "Restart, stop and start one service; per-service logs; on Swarm too",
            compose_service_ops::run,
        ),
        Scenario::runnable(
            "template_coolify_uptime_kuma",
            "Coolify uptime-kuma template deploys with its domain, redeploy keeps values",
            template_coolify_uptime_kuma::run,
        ),
        Scenario::runnable(
            "service_db_backup",
            "Postgres service detected, backed up to S3, restored",
            service_db_backup::run,
        ),
        Scenario::runnable(
            "compose_workflow",
            "Merged files, deploy only if changed, one-off run",
            compose_workflow::run,
        ),
        Scenario::runnable(
            "compose_policy",
            "Project policy refuses privileged and host-network services",
            compose_policy::run,
        ),
        Scenario::runnable(
            "compose_adopt",
            "Discovered project adopted and redeployed under its name",
            compose_adopt::run,
        ),
        Scenario::two_nodes(
            "compose_move",
            "Move a stateless stack to another server, refuse one with volumes",
            compose_move::run,
        ),
        Scenario::runnable(
            "compose_delete_confirm",
            "Volume delete needs its confirm, then volumes are gone",
            compose_delete_confirm::run,
        ),
        Scenario::two_nodes(
            "compose_remote_stop_start",
            "Stop, start and delete a remote compose on its own server",
            compose_remote_stop_start::run,
        ),
        Scenario::runnable(
            "compose_implicit_volumes",
            "Uptime-kuma undeclared volume is declared and created",
            compose_implicit_volumes::run,
        ),
        Scenario::runnable(
            "ai_suggest_bundled",
            "Offline AI suggestion deploys the bundled template",
            ai_suggest_bundled::run,
        ),
        Scenario::runnable(
            "ai_gateway",
            "AI gateway key CRUD and budget/secret contract (P26.S01)",
            ai_gateway::run,
        ),
        Scenario::runnable(
            "ai_assistant",
            "AI assistant read-only chat and pending action approval (P26.S02)",
            ai_assistant::run,
        ),
        Scenario::runnable(
            "ai_workflow",
            "AI workflow runs enforce the allowlist and claim no work they did not do (P26.S03, P26.S08)",
            ai_workflow::run,
        ),
        Scenario::runnable(
            "sandbox_isolation",
            "Sandboxes/previews are off by default (P26.S04)",
            sandbox_isolation::run,
        ),
        Scenario::runnable(
            "sandbox_isolation_firecracker",
            "Firecracker provider reports missing KVM clearly (P26.S05)",
            sandbox_isolation_firecracker::run,
        ),
        Scenario::runnable(
            "compose_git_magic",
            "Git-backed compose gets its magic password on first deploy",
            compose_git_magic::run,
        ),
        Scenario::runnable(
            "compose_github_patch_repo",
            "Patch editor clones a private GitHub repo with its App token",
            compose_github_patch_repo::run,
        ),
        Scenario::runnable(
            "template_bundled_deploy",
            "Bundled template deploys from the stored file, no clone",
            template_bundled_deploy::run,
        ),
        Scenario::runnable(
            "compose_delete_stack_volumes",
            "Swarm stack volume delete refused, plain delete leaves volumes",
            compose_delete_stack_volumes::run,
        ),
        Scenario::two_nodes(
            "compose_delete_unreachable",
            "Delete on an unreachable server fails 502 and keeps the row",
            compose_delete_unreachable::run,
        ),
        Scenario::runnable(
            "compose_token_magic",
            "Deploy by token generates the magic password once",
            compose_token_magic::run,
        ),
        Scenario::runnable(
            "compose_converted_raw_path",
            "Converted-compose finds the deployed file of a raw compose",
            compose_converted_raw_path::run,
        ),
        Scenario::runnable(
            "compose_github_deploy",
            "Private GitHub compose deploys with its App token",
            compose_github_deploy::run,
        ),
        Scenario::runnable(
            "compose_content_default_raw",
            "Content with no source type deploys as raw",
            compose_content_default_raw::run,
        ),
        Scenario::runnable(
            "compose_deploy_log_path",
            "Token, template and import deploy logs live in the data dir",
            compose_deploy_log_path::run,
        ),
        Scenario::runnable(
            "compose_cascade_magic",
            "Cascade and schedule runs generate magic passwords",
            compose_cascade_magic::run,
        ),
        Scenario::runnable(
            "compose_converted_stored_suffix",
            "Converted-compose never suffixes a deployed file twice",
            compose_converted_stored_suffix::run,
        ),
        Scenario::runnable(
            "compose_empty_create_raw",
            "Empty create is raw and deploys the editor file",
            compose_empty_create_raw::run,
        ),
        Scenario::runnable(
            "proxy_none",
            "Setup with no proxy starts no proxy container, stores domains, and warns",
            proxy_none::run,
        ),
        Scenario::runnable(
            "domain_basic",
            "An app routes through the chosen proxy, with a redirect and basic auth, and unsupported options are refused",
            domain_basic::run,
        ),
        Scenario::runnable(
            "setup_token",
            "The setup token made the first admin; a second setup is refused and no new token is issued",
            setup_token::run,
        ),
        Scenario::runnable(
            "step_up",
            "A destructive action needs the password confirmed again, then goes through with the grant",
            step_up::run,
        ),
        Scenario::runnable(
            "cli_login",
            "A CLI sign-in completes through browser approval and hands its key over once",
            cli_login::run,
        ),
        Scenario::runnable(
            "app_custom_command",
            "A custom command and args run as written, and unbalanced quotes are rejected",
            app_custom_command::run,
        ),
        Scenario::runnable(
            "app_bad_healthcheck_keeps_old",
            "A new version that fails its health check leaves the old version serving",
            app_bad_healthcheck_keeps_old::run,
        ),
        Scenario::runnable(
            "app_crash_reports_error",
            "A container that exits at once reports error with its exit code and log tail",
            app_crash_reports_error::run,
        ),
        Scenario::runnable(
            "network_isolation",
            "Apps on separate networks cannot reach each other by name and both answer through the proxy",
            network_isolation::run,
        ),
        Scenario::runnable(
            "app_container_options",
            "Container options reach the running container, privileged ones need the admin setting, Sysbox answers over the server context",
            app_container_options::run,
        ),
        Scenario::runnable(
            "app_git_railpack",
            "Same repo without a Dockerfile, using Railpack",
            app_git_railpack::run,
        ),
        Scenario::runnable(
            "pause_unpause",
            "Pause freezes a standalone app and stack, Swarm answers 422",
            pause_unpause::run,
        ),
        Scenario::two_nodes(
            "two_node_multi_destination",
            "One app deploys to two nodes under one deployment, partial failure named, lifecycle scoped by server",
            two_node_multi_destination::run,
        ),
        Scenario::runnable(
            "db_lifecycle",
            "Every engine: create, deploy, write, redeploy, confirm, change password, delete; a LibSQL replica serves the primary's data",
            db_lifecycle::run,
        ),
        Scenario::runnable(
            "db_config",
            "A stored argument and config reach the running server, an init script runs once, a flush needs its confirm, a refused config ends the deploy in error",
            db_config::run,
        ),
        Scenario::runnable(
            "db_tls",
            "verify-full connects with the CA of the database, require fails with TLS off, and Dragonfly, ClickHouse, RustFS and LibSQL speak TLS with their probes healthy",
            db_tls::run,
        ),
        Scenario::runnable(
            "db_import",
            "A dump imports into a new database with its row counts, overwrite replaces, a cancelled import leaves nothing staged, and a stale staged dump goes at the sweep",
            db_import::run,
        ),
        Scenario::runnable(
            "db_admin",
            "A made user reaches only its own database, a per-database import lands there alone, and pg_stat_statements lists a test query once on",
            db_admin::run,
        ),
        Scenario::runnable(
            "db_engines_extra",
            "Valkey, PostGIS, TimescaleDB and RustFS start with credentials enforced and keep their data across a rebuild; a PostGIS dump imports back",
            db_engines_extra::run,
        ),
        Scenario::runnable(
            "db_new_engines_everywhere",
            "A ClickHouse and a Valkey database clone with their volume data, a ClickHouse deploy mounts its file, and a dependent application follows its Valkey",
            db_new_engines_everywhere::run,
        ),
        Scenario::runnable(
            "db_major_upgrade",
            "A PostgreSQL 15 database upgrades to 16 keeping its data, a nonexistent major fails untouched, and a mismatched image is refused by name",
            db_major_upgrade::run,
        ),
        Scenario::runnable(
            "password_health",
            "A ClickHouse my_user and a backslash password change, a MySQL first password with a backslash and a quote, and Redis healthy through a change",
            password_health::run,
        ),
        Scenario::runnable(
            "cli_everyday",
            "The everyday CLI commands answer against a real panel, signed in with oxploy login",
            cli_everyday::run,
        ),
        Scenario::two_nodes(
            "two_node_validate",
            "Server validate and prerequisites check the actual remote server over SSH: a healthy node passes, a stopped one fails, a missing server id is an error, and a key stored with its private half logs in",
            two_node_validate::run,
        ),
        Scenario::two_nodes(
            "two_node_app_deploy",
            "An application assigned to node B deploys on B and not on A, a deploy to an unreachable server fails creating nothing, and cancelling a remote build stops it",
            two_node_app_deploy::run,
        ),
        Scenario::two_nodes(
            "two_node_compose_deploy",
            "A compose stack assigned to node B deploys on B and not on A, and a stack on an unreachable server fails creating nothing",
            two_node_compose_deploy::run,
        ),
        Scenario::two_nodes(
            "two_node_db",
            "A Postgres on node B deploys, stops, starts and keeps its data only on B",
            two_node_db::run,
        ),
        Scenario::two_nodes(
            "two_node_backup_restore",
            "A Postgres on node B is backed up to S3 from B and restored there",
            two_node_backup_restore::run,
        ),
        Scenario::two_nodes(
            "two_node_streams",
            "Docker tools and WebSocket logs, stats and terminal stream from a container on node B",
            two_node_streams::run,
        ),
        Scenario::two_nodes(
            "two_node_domain",
            "A domain on node B answers through B's proxy and node A's config has no entry",
            two_node_domain::run,
        ),
        Scenario::two_nodes(
            "two_node_build_server",
            "Build on node A, run on node B through a local registry, with login on the pushing and pulling servers",
            two_node_build_server::run,
        ),
        Scenario::two_nodes(
            "ssh_pool",
            "100 sequential commands reuse one pooled SSH connection; a dead pooled connection is evicted and re-dialed",
            ssh_pool::run,
        ),
        Scenario::three_nodes(
            "jump_host",
            "A server behind a jump host validates and deploys through it",
            jump_host::run,
        ),
        Scenario::two_nodes(
            "two_node_volume_copy",
            "A 1 GB volume copies across nodes with matching checksums; an interrupted copy leaves the source untouched",
            two_node_volume_copy::run,
        ),
        Scenario::runnable(
            "queue_concurrency",
            "Three deploys on a limit-1 server run in order, and a deploy past the queue limit is refused with 429 and leaves nothing behind",
            queue_concurrency::run,
        ),
        Scenario::runnable(
            "queue_api",
            "A queued job is listed and clean-queues removes it while a running job stays; deleting a queued deployment cancels its job, a running one answers 409",
            queue_api::run,
        ),
        Scenario::runnable(
            "deploy_cancel",
            "Cancelling mid-build stops it within ten seconds, kills only that build and leaves the previous version serving; a late cancel finishes done",
            deploy_cancel::run,
        ),
        Scenario::runnable(
            "cron_catchup",
            "A backup due while the server was off runs once on boot and not again on a restart; a missed command is told of; cleanups run as jobs",
            cron_catchup::run,
        ),
        Scenario::runnable(
            "task_history",
            "Every long action is in the history with its actor; a cancelled task ends cancelled; templates run, backup and restore included",
            task_history::run,
        ),
        Scenario::runnable(
            "backup_engines",
            "MySQL, MariaDB and MongoDB dump and restore by hand and by schedule with quoted passwords, and no password on a host command line",
            backup_engines::run,
        ),
        Scenario::runnable(
            "adopt_container",
            "A container found on the server becomes a managed app keeping its settings",
            adopt_container::run,
        ),
        Scenario::runnable(
            "app_deploy_hooks",
            "Each hook output is in the log; a failing pre-deploy leaves the old version serving",
            app_deploy_hooks::run,
        ),
        Scenario::runnable(
            "app_rollback",
            "Deploy v1, then v2, then roll back: v1 serves with no build, and cleanup keeps its image",
            app_rollback::run,
        ),
        Scenario::runnable(
            "app_zip_upload",
            "A zip upload deploys and serves its page; an escaping entry is refused",
            app_zip_upload::run,
        ),
        Scenario::runnable(
            "git_options",
            "A pinned commit deploys that commit; unpinning deploys the tip",
            git_options::run,
        ),
        Scenario::runnable(
            "patch_workflow",
            "Edit a file through the API and the next deploy includes the change; traversal answers 400",
            patch_workflow::run,
        ),
        Scenario::runnable(
            "service_dependencies",
            "A cycle answers 422; redeploying a service redeploys its dependent, a failed deploy does not",
            service_dependencies::run,
        ),
        Scenario::runnable(
            "env_flags",
            "Build-time variables reach the build only, runtime variables the container only (P15.S02)",
            env_flags::run,
        ),
        Scenario::runnable(
            "global_variables",
            "Instance variables interpolate into applications and compose stacks; an unknown name fails the deploy (P15.S06)",
            global_variables::run,
        ),
        Scenario::runnable(
            "vault_secret_deploy",
            "A secret of a fake Vault reaches an application and a compose; a missing one fails the deploy (P15.S05)",
            vault_secret_deploy::run,
        ),
        Scenario::runnable(
            "status_reconcile",
            "Killing a container flips the recorded application status within a poll",
            status_reconcile::run,
        ),
        Scenario::runnable(
            "restart_loop",
            "A crash-looping app is stopped at max_restart_count and notifies once",
            restart_loop::run,
        ),
        Scenario::runnable(
            "app_git_heroku",
            "A small Python program built with the Heroku buildpacks serves its page",
            app_git_heroku::run,
        ),
        Scenario::runnable(
            "app_git_paketo",
            "A small Python program built with the Paketo buildpacks serves its page",
            app_git_paketo::run,
        ),
        Scenario::two_nodes(
            "two_node_agent_metrics",
            "The agent on node B pushes host and container metrics to the panel, loses none while the panel is down for five minutes, and a revoked token gets 401",
            two_node_agent_metrics::run,
        ),
        Scenario::two_nodes(
            "provision_matrix",
            "A remote node is provisioned through the API, validates, and a second provisioning changes nothing",
            provision_matrix::run,
        ),
        Scenario::runnable(
            "certificate_update",
            "An uploaded certificate is served, and a replaced certificate is the one served after PATCH",
            certificate_update::run,
        ),
        Scenario::runnable(
            "domain_routing_options",
            "Force HTTPS, www redirect, gzip and an added path prefix are visible in real requests",
            domain_routing_options::run,
        ),
        Scenario::runnable(
            "domain_toggle",
            "A disabled domain answers 404 and serves again, and generated domains use the server wildcard domain",
            domain_toggle::run,
        ),
        Scenario::runnable(
            "proxy_container_name",
            "The Traefik settings routes act on oxploy-traefik and read its ports and dashboard port",
            proxy_container_name::run,
        ),
        Scenario::runnable(
            "proxy_ops",
            "Proxy version and overview, a bad upgrade reverts with traffic continuing, and the panel port refuses to close",
            proxy_ops::run,
        ),
        Scenario::runnable(
            "proxy_reconcile",
            "A route file deleted by hand is written again by a proxy reconcile",
            proxy_reconcile::run,
        ),
        Scenario::runnable(
            "proxy_watchdog",
            "A stopped proxy container is restarted by the watchdog and the host routes again",
            proxy_watchdog::run,
        ),
        Scenario::runnable(
            "traefik_discovery",
            "A foreign Traefik router is listed by its container and importing it routes its host",
            traefik_discovery::run,
        ),
        Scenario::runnable(
            "domain_custom_plain_http",
            "A custom domain over plain HTTP with no certificate is accepted and routes, with no tls line written",
            domain_custom_plain_http::run,
        ),
        Scenario::runnable(
            "domain_certificate",
            "A domain naming its uploaded certificate is served with it; deleting it answers 409",
            domain_certificate::run,
        ),
        Scenario::runnable(
            "panel_routes",
            "The panel's nip.io address follows the server IP, its certificate type is stored and served, and a switch to Caddy is refused until a certificate is named",
            panel_routes::run,
        ),
        Scenario::runnable(
            "domain_options",
            "A primary domain receives the others with path and query kept, the panel domain moves, and the TLS ask endpoint knows its hosts",
            domain_options::run,
        ),
        Scenario::runnable(
            "acme_management",
            "ACME certificates are listed without keys, snapshotted, restored after corruption, deleted singly, and expiry-checked",
            acme_management::run,
        ),
        Scenario::runnable(
            "proxy_port_overrides",
            "Saving the Traefik ports pair rebinds the proxy onto them and serves there",
            proxy_port_overrides::run,
        ),
        Scenario::runnable(
            "forward_auth",
            "A protected domain redirects to sign in and, after OIDC sign-in, answers with user headers",
            forward_auth::run,
        ),
        Scenario::runnable(
            "edge_rules",
            "Edge rules block through the proxy as the dry run predicts (422 on a bad rule), and signatures block then log (P25.S01)",
            edge_rules::run,
        ),
        Scenario::runnable(
            "attack_mode",
            "Attack mode challenges with proof of work: unsolved never reaches the app, solved does, a replayed clearance fails (P25.S02)",
            attack_mode::run,
        ),
        Scenario::runnable(
            "access_gate",
            "The access gate sends anonymous visitors to sign in, 403s a user off the allow-list, and refuses a forged Access JWT (P25.S03)",
            access_gate::run,
        ),
        Scenario::runnable(
            "delivery_profiles",
            "Delivery profiles switch direct/connector/tunnel with a check, and the asset cache purges manually and on deploy (P25.S04)",
            delivery_profiles::run,
        ),
        Scenario::runnable(
            "proxy_switch_routes",
            "A preview and the auth service follow a switch of proxy with no reconcile",
            proxy_switch_routes::run,
        ),
        Scenario::two_nodes(
            "cloudflared_lifecycle",
            "A Cloudflare Tunnel connector on a remote server: enable, update and disable with a fake connector image",
            cloudflared_lifecycle::run,
        ),
        Scenario::two_nodes(
            "container_metrics_history",
            "Per-container history survives the container and the panel restarting, and a soak of readings stays under the history file's cap",
            container_metrics_history::run,
        ),
        Scenario::two_nodes(
            "soak",
            "Deploys, backups and restores loop while the panel and node B are killed at random; nothing sticks and no data is lost (P18.S04)",
            soak::run,
        ),
        Scenario::runnable(
            "update_from_previous",
            "A panel on the previous release image updates to the next image in place, healthy, with its data intact (P18.S07)",
            update_from_previous::run,
        ),
        Scenario::runnable(
            "registry_cleanup",
            "A deploy with a registry login and an SSH key leaves neither behind, by graceful stop or by kill and cancel",
            registry_cleanup::run,
        ),
        Scenario::runnable(
            "saml_keycloak",
            "Sign-in works against a real Keycloak IdP; tampered and replayed assertions are refused",
            saml_keycloak::run,
        ),
        Scenario::runnable(
            "backup_history",
            "One backup_execution row per run, with size and key; a failed run stores its error; the restore log streams live",
            backup_history::run,
        ),
        Scenario::runnable(
            "volume_backup_restore",
            "A volume backed up stopped and restored matches checksums; a failed copy still restarts its container",
            volume_backup_restore::run,
        ),
        Scenario::runnable(
            "backup_options",
            "A signed download link works and then expires; a destination keeps only the S3 flags the client reads",
            backup_options::run,
        ),
        Scenario::runnable(
            "backup_safety_net",
            "A replica holds a copy; a blocked destination raises one alert and recovery clears it",
            backup_safety_net::run,
        ),
        Scenario::runnable(
            "restore_plan",
            "The plan reports versions and refuses a newer-major dump for an older target before anything changes",
            restore_plan::run,
        ),
        Scenario::runnable(
            "postgres_pitr",
            "A restore to a moment brings back the row written before it and not the one after",
            postgres_pitr::run,
        ),
        Scenario::runnable(
            "emergency_export",
            "The password-protected archive opens only with its password and holds env and dump; a backup round-trips through Bunny",
            emergency_export::run,
        ),
        Scenario::runnable(
            "backup_restore_engines",
            "ClickHouse and SQLite dumps restore into empty databases with matching row counts",
            backup_restore_engines::run,
        ),
        Scenario::runnable(
            "volume_backup_schedule",
            "A volume backup cron runs by itself; a worker killed mid-copy leaves its container running again",
            volume_backup_schedule::run,
        ),
        Scenario::runnable(
            "webserver_restore_logs",
            "The web-server restore log streams live while the archive extracts",
            webserver_restore_logs::run,
        ),
        Scenario::runnable(
            "backup_restore_newest",
            "Web-server and compose backups restore with no file named, and a thousand-file folder answers with its newest",
            backup_restore_newest::run,
        ),
        Scenario::runnable(
            "backup_restore_postgis",
            "A PostGIS backup restores through the backup routes and its rows come back",
            backup_restore_postgis::run,
        ),
        Scenario::runnable(
            "backup_rotation",
            "Rotation keeps the keep count of dumps with their keys, over a thousand-file folder too",
            backup_rotation::run,
        ),
        Scenario::runnable(
            "app_build_options",
            "Inline Dockerfile, command overrides, custom nginx validated, source commit and debug output, each by its effect",
            app_build_options::run,
        ),
        Scenario::runnable(
            "preview_lifecycle",
            "Open, push and close a pull request: build, rebuild under one preview, zero leftovers",
            preview_lifecycle::run,
        ),
        Scenario::runnable(
            "preview_fork_blocked",
            "A non-collaborator fork PR gets no preview and a blocked comment",
            preview_fork_blocked::run,
        ),
        Scenario::runnable(
            "preview_deploy_log_path",
            "A webhook preview log stands in the data dir",
            preview_deploy_log_path::run,
        ),
        Scenario::runnable(
            "app_github_patch_repo",
            "A private GitHub app is read through its App token",
            app_github_patch_repo::run,
        ),
        Scenario::runnable(
            "app_github_deploy",
            "A private GitHub app deploys through its App token",
            app_github_deploy::run,
        ),
        Scenario::runnable(
            "preview_fork_head",
            "A collaborator fork preview builds from the pull request head",
            preview_fork_head::run,
        ),
        Scenario::runnable(
            "preview_public_no_secrets",
            "A public fork preview holds no production env",
            preview_public_no_secrets::run,
        ),
        Scenario::runnable(
            "preview_teardown_race",
            "A preview torn down mid-build leaves nothing behind",
            preview_teardown_race::run,
        ),
        Scenario::runnable(
            "preview_fork_manual",
            "A fork preview made by hand builds the head GitHub names",
            preview_fork_manual::run,
        ),
        Scenario::runnable(
            "preview_public_no_mounts",
            "A public preview mounts none of the application mounts",
            preview_public_no_mounts::run,
        ),
        Scenario::runnable(
            "preview_status_own",
            "A failed preview leaves the application status alone",
            preview_status_own::run,
        ),
        Scenario::runnable(
            "preview_git_source_branch",
            "A git-source preview redeploys on its own branch",
            preview_git_source_branch::run,
        ),
        Scenario::runnable(
            "preview_git_source_closed",
            "A closed pull request tears down git-source previews",
            preview_git_source_closed::run,
        ),
        Scenario::waiting(
            "preview_git_source_webhook",
            "A PR webhook queues a preview of a github.com git-source app through its account",
            "P05.S29",
            preview_git_source_webhook::run,
        ),
        Scenario::two_nodes(
            "two_node_resource_move",
            "An application with volume data moves from node A to node B, a cancelled move leaves the source working",
            two_node_resource_move::run,
        ),
        Scenario::runnable(
            "build_resource",
            "A multi-platform build pushes a manifest list, versions increment, stats count runs",
            build_resource::run,
        ),
        Scenario::runnable(
            "image_auto_update",
            "A new digest redeploys in redeploy mode and only alerts in notify mode",
            image_auto_update::run,
        ),
        Scenario::two_nodes(
            "server_bulk_actions",
            "Stop-all then start-all on a standalone node B restores every container",
            server_bulk_actions::run,
        ),
        Scenario::two_nodes(
            "terminal_controls",
            "Terminal controls refuse a disabled terminal and audit a live SSH terminal's connect and disconnect",
            terminal_controls::run,
        ),
        Scenario::two_nodes(
            "terminal_sessions",
            "A named SSH terminal session on node B survives reconnect with scrollback, shares output and audits an API run",
            terminal_sessions::run,
        ),
        Scenario::two_nodes(
            "terminal_resize",
            "A resize message resizes the SSH terminal and a named session's shell without being typed",
            terminal_resize::run,
        ),
        Scenario::two_nodes(
            "terminal_execute_bounds",
            "A command run through the API on node B is bounded to 64 KiB and ended when the API stops waiting",
            terminal_execute_bounds::run,
        ),
        Scenario::two_nodes(
            "swarm_resources",
            "Swarm secrets and configs are created, rotated and removed, stacks listed and removed, services and tasks read, and a node updated, all on node B",
            swarm_resources::run,
        ),
        Scenario::two_nodes(
            "build_cache_remote",
            "The build cache route answers the records of the named remote server and none of the panel host's",
            build_cache_remote::run,
        ),
        Scenario::two_nodes(
            "server_health_jobs",
            "A filled disk alerts once and queues a recorded threshold cleanup; a stopped node alerts unreachable once and alerts recovered on return",
            server_health_jobs::run,
        ),
        Scenario::two_nodes(
            "server_registries",
            "A private image pulls on node B with the registry credentials attached to that server, and no credential reaches the deploy log",
            server_registries::run,
        ),
        Scenario::three_nodes(
            "swarm_service_update_auth",
            "A secret rotation stores the registry credentials of a private-image service, and draining its node moves the task to a node that pulls the image with them",
            swarm_service_update_auth::run,
        ),
        Scenario::runnable(
            "panel_metrics",
            "GET /metrics needs a token and reports the queue depth rising under a deploy, and the three overview views answer",
            panel_metrics::run,
        ),
        Scenario::runnable(
            "procedures",
            "A two-stage procedure runs in order, a failure stops later stages, and a run cancels mid-run",
            procedures::run,
        ),
        Scenario::runnable(
            "scripted_actions",
            "A script runs in an isolated limited container, and a runaway script is killed at its limit",
            scripted_actions::run,
        ),
        Scenario::runnable(
            "resource_sync",
            "A UI TOML sync previews, applies, and a second diff is empty; a survivor arg without deletes",
            resource_sync::run,
        ),
        Scenario::runnable(
            "repo_resource",
            "A repo resource clones on the server and runs its script; a failed script fails the run with output",
            repo_resource::run,
        ),
        Scenario::runnable(
            "general_webhooks",
            "A signed webhook runs its target only for a matching branch; a bad signature is a 401",
            general_webhooks::run,
        ),
        Scenario::runnable(
            "automation_schedules",
            "A plain-English schedule is accepted, a bad one is 422, and a due schedule fires on the real running stack",
            automation_schedules::run,
        ),
        Scenario::runnable(
            "schedule_history",
            "A schedule fired by its cron leaves a row with its output at GET /schedules/{id}/executions",
            schedule_history::run,
        ),
        Scenario::two_nodes(
            "log_drains",
            "A drain started on a server forwards what opted-in containers write to a fake HTTP sink for each kind, and none removes it",
            log_drains::run,
        ),
        Scenario::two_nodes(
            "telemetry_provider",
            "A collector deployed on a server forwards metrics to a fake OTLP endpoint",
            telemetry_provider::run,
        ),
        Scenario::runnable(
            "app_health_monitor",
            "A failing app is restarted once per policy, told at the limit, and its checks are listed",
            app_health_monitor::run,
        ),
        Scenario::runnable(
            "access_log_toggle",
            "The access log toggle turns the proxy access log on and off and a request shows in the access logs",
            access_log_toggle::run,
        ),
        Scenario::runnable(
            "container_cpu_usage",
            "A busy container reads its load during it and next to nothing after it",
            container_cpu_usage::run,
        ),
        Scenario::runnable(
            "proxy_switch_traffic",
            "Traffic analytics follow a switch of proxy, the switch hour counts for both, and the request log follows",
            proxy_switch_traffic::run,
        ),
        Scenario::runnable(
            "db_browser_sql",
            "PostgreSQL and MySQL browsed and edited from the panel, a runaway query stops at its timeout, a read token cannot write, and every run is logged",
            db_browser_sql::run,
        ),
        Scenario::runnable(
            "db_browser_nosql",
            "MongoDB collections and shell and a SCAN-based Redis browser with typed values, commands and a bounded monitor; KEYS never runs",
            db_browser_nosql::run,
        ),
        Scenario::runnable(
            "npm_registry",
            "Real npm publishes and installs a scoped package from the panel registry, dist-tags move, the tokenless are refused, and an upstream package proxies",
            npm_registry::run,
        ),
        Scenario::runnable(
            "image_scan",
            "A deployed image carries a Trivy report per deployment, an old image reports its CVEs, and a screenshot appears on the deployment",
            image_scan::run,
        ),
        Scenario::runnable(
            "plugin_sample",
            "The sample plugin adds a route and a page, a plugin without http:proxy is refused, and killing it leaves the panel healthy",
            plugin_sample::run,
        ),
        Scenario::two_nodes(
            "traffic_trusted_proxies",
            "Behind a trusted proxy the visitor is the client, and failed starts warn as they should",
            traffic_trusted_proxies::run,
        ),
        Scenario::runnable(
            "otel_ingest",
            "An OTel-shaped trace is stored and viewed end to end, a wrong key refused, and ingest over budget a counted 429",
            otel_ingest::run,
        ),
        Scenario::runnable(
            "sentry_ingest",
            "A Sentry-shaped envelope groups by fingerprint, counts repeats, and its alert rule fires once in its throttle",
            sentry_ingest::run,
        ),
        Scenario::runnable(
            "web_analytics",
            "Generated analytics traffic counts in summary, funnel and vitals, with bots flagged and filtered",
            web_analytics::run,
        ),
        Scenario::runnable(
            "session_replay",
            "A replay segment stores with typed form input masked and plays back",
            session_replay::run,
        ),
        Scenario::runnable(
            "log_search",
            "A pushed log line is searchable with its secret redacted, and proxy lines group into per-route request stats",
            log_search::run,
        ),
        Scenario::runnable(
            "transactional_email",
            "A message reaches a test SMTP sink with DKIM signature, tracking gated, and a bounce updates the record",
            transactional_email::run,
        ),
        Scenario::runnable(
            "kv_blob",
            "Project token isolation for KV/blob, TTL expiry, quota 413 with no partial write, atomic increment",
            kv_blob::run,
        ),
        Scenario::runnable(
            "flags_sdk",
            "Flag change reaches client on poll, percentage rollout stable per user, SDK works end-to-end",
            flags_sdk::run,
        ),
        Scenario::runnable(
            "uptime_status_page",
            "A down monitor alarms and shows as an outage on the public page, recovery resolves both, and a late cron alerts then resolves on check-in",
            uptime_status_page::run,
        ),
        Scenario::two_nodes(
            "two_node_agent_transport",
            "P21.S01: onboarding, an outbound agent connection carrying operations, loud failure when it drops, rotation ending the old token",
            two_node_agent_transport::run,
        ),
        Scenario::three_nodes(
            "wireguard_mesh",
            "P21.S02: mesh preflight names what is missing, enable allocates addresses/keys and brings the WireGuard mesh up between node B and node C, logical names resolve across it, disable removes every config",
            wireguard_mesh::run,
        ),
        Scenario::runnable(
            "federation",
            "P21.S03: a real second panel process is synced, redeployed, stopped, restarted, logged and audited over HTTP; stale and unreachable peers keep their snapshots; revocation stops the next call at once; a promotion bundle carries the server's apps to the second panel",
            federation::run,
        ),
        Scenario::three_nodes(
            "multi_node_placement",
            "P21.S04: replicas planned over chosen Standalone nodes, two replicas on two nodes share traffic through a real mesh load balancer and fail over when one node stops, removed whole",
            multi_node_placement::run,
        ),
        Scenario::two_nodes(
            "network_policy",
            "P21.S05: allow and deny rules enforced on the node, the test endpoint explains each flow, removing the deny restores access",
            network_policy::run,
        ),
        Scenario::two_nodes(
            "scale_to_zero",
            "P21.S06: an idle app stops, the next request through the activator wakes it and succeeds",
            scale_to_zero::run,
        ),
        Scenario::two_nodes(
            "edge_cache",
            "P21.S06: a cached static asset is served while the origin is down",
            edge_cache::run,
        ),
        Scenario::three_nodes(
            "postgres_failover",
            "P21.S07: Postgres streams across B and C; killing B mid-write promotes C, loses the rows the test observed, and rejoins B read-only as a replica",
            postgres_failover::run,
        ),
        Scenario::runnable(
            "devtools_groups_credentials",
            "P22: group shared variables reach each member on its next deploy; credential detection is live, redacted, and verify does not dial DB URLs",
            devtools_groups_credentials::run,
        ),
        Scenario::runnable(
            "devtools_importers",
            "P22 importer fixtures: CapRover, Kamal, Portainer, Kubernetes and plain Docker each preview and import, listing unsupported settings",
            devtools_importers::run,
        ),
        Scenario::runnable(
            "server_security_tools",
            "P11.S03 on a real systemd host: fail2ban ban/unban changes fail2ban-client status, bad sshd settings revert, Oxploy's own key is refused, sessions and failed logins are read and a session disconnects",
            server_security_tools::run,
        ),
        Scenario::runnable(
            "server_host_logs",
            "P11.S11 on a real systemd host: the unit allow-list answers with systemd states, docker journal lines are read, and a unit off the list is refused 422",
            server_host_logs::run,
        ),
        Scenario::runnable(
            "server_patching",
            "P11.S04 on a real systemd host: pending updates, one-package and all-package update jobs with logs, automatic security updates configured and restored, reboot validation",
            server_patching::run,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::Topology;
    use std::path::{Path, PathBuf};

    /// The scenario table of P01.S03, in its order.
    const CORE: [&str; 12] = [
        "app_image_deploy",
        "app_git_dockerfile",
        "app_git_nixpacks",
        "app_redeploy_zero_downtime",
        "app_limits_applied",
        "app_stop_start_delete",
        "compose_raw_with_domain",
        "db_postgres_persistence",
        "backup_restore_postgres",
        "notification_on_deploy",
        "crash_recovery",
        "rbac_denied",
    ];

    /// The step each scenario waits for. Every other one must pass today.
    const WAITS_FOR: [(&str, &str); 1] = [("preview_git_source_webhook", "P05.S29")];

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn plans() -> Vec<PathBuf> {
        let dir = repo_root().join("docs/plans");
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
            .collect()
    }

    /// The text of a step's section: from its heading to the next heading.
    fn step_section(step: &str) -> Option<String> {
        let heading = format!("### {step} ");
        plans().into_iter().find_map(|path| {
            let text = std::fs::read_to_string(path).ok()?;
            let start = text.lines().position(|line| line.starts_with(&heading))?;
            let end = text
                .lines()
                .skip(start + 1)
                .position(|line| line.starts_with('#'))
                .map_or_else(|| text.lines().count(), |offset| start + 1 + offset);
            Some(text.lines().skip(start).take(end - start).collect::<Vec<_>>().join("\n"))
        })
    }

    #[test]
    fn scenario_names_are_unique_and_good_as_command_arguments() {
        let all = all();
        let names: Vec<&str> = all.iter().map(|scenario| scenario.name).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(names.len(), unique.len(), "a name is used twice: {names:?}");
        let mut expected = vec!["doctor", "smoke"];
        expected.extend(CORE);
        expected.push("two_node_smoke");
        expected.push("compose_options");
        expected.push("compose_service_ops");
        expected.push("template_coolify_uptime_kuma");
        expected.push("service_db_backup");
        expected.push("compose_workflow");
        expected.push("compose_policy");
        expected.push("compose_adopt");
        expected.push("compose_move");
        expected.push("compose_delete_confirm");
        expected.push("compose_remote_stop_start");
        expected.push("compose_implicit_volumes");
        expected.push("ai_suggest_bundled");
        expected.push("ai_gateway");
        expected.push("ai_assistant");
        expected.push("ai_workflow");
        expected.push("sandbox_isolation");
        expected.push("sandbox_isolation_firecracker");
        expected.push("compose_git_magic");
        expected.push("compose_github_patch_repo");
        expected.push("template_bundled_deploy");
        expected.push("compose_delete_stack_volumes");
        expected.push("compose_delete_unreachable");
        expected.push("compose_token_magic");
        expected.push("compose_converted_raw_path");
        expected.push("compose_github_deploy");
        expected.push("compose_content_default_raw");
        expected.push("compose_deploy_log_path");
        expected.push("compose_cascade_magic");
        expected.push("compose_converted_stored_suffix");
        expected.push("compose_empty_create_raw");
        expected.push("proxy_none");
        expected.push("domain_basic");
        expected.push("setup_token");
        expected.push("step_up");
        expected.push("cli_login");
        expected.push("app_custom_command");
        expected.push("app_bad_healthcheck_keeps_old");
        expected.push("app_crash_reports_error");
        expected.push("network_isolation");
        expected.push("app_container_options");
        expected.push("app_git_railpack");
        expected.push("pause_unpause");
        expected.push("two_node_multi_destination");
        expected.push("db_lifecycle");
        expected.push("db_config");
        expected.push("db_tls");
        expected.push("db_import");
        expected.push("db_admin");
        expected.push("db_engines_extra");
        expected.push("db_new_engines_everywhere");
        expected.push("db_major_upgrade");
        expected.push("password_health");
        expected.push("cli_everyday");
        expected.push("two_node_validate");
        expected.push("two_node_app_deploy");
        expected.push("two_node_compose_deploy");
        expected.push("two_node_db");
        expected.push("two_node_backup_restore");
        expected.push("two_node_streams");
        expected.push("two_node_domain");
        expected.push("two_node_build_server");
        expected.push("ssh_pool");
        expected.push("jump_host");
        expected.push("two_node_volume_copy");
        expected.push("queue_concurrency");
        expected.push("queue_api");
        expected.push("deploy_cancel");
        expected.push("cron_catchup");
        expected.push("task_history");
        expected.push("backup_engines");
        expected.push("adopt_container");
        expected.push("app_deploy_hooks");
        expected.push("app_rollback");
        expected.push("app_zip_upload");
        expected.push("git_options");
        expected.push("patch_workflow");
        expected.push("service_dependencies");
        expected.push("env_flags");
        expected.push("global_variables");
        expected.push("vault_secret_deploy");
        expected.push("status_reconcile");
        expected.push("restart_loop");
        expected.push("app_git_heroku");
        expected.push("app_git_paketo");
        expected.push("two_node_agent_metrics");
        expected.push("provision_matrix");
        expected.push("certificate_update");
        expected.push("domain_routing_options");
        expected.push("domain_toggle");
        expected.push("proxy_container_name");
        expected.push("proxy_ops");
        expected.push("proxy_reconcile");
        expected.push("proxy_watchdog");
        expected.push("traefik_discovery");
        expected.push("domain_custom_plain_http");
        expected.push("domain_certificate");
        expected.push("panel_routes");
        expected.push("domain_options");
        expected.push("acme_management");
        expected.push("proxy_port_overrides");
        expected.push("forward_auth");
        expected.push("edge_rules");
        expected.push("attack_mode");
        expected.push("access_gate");
        expected.push("delivery_profiles");
        expected.push("proxy_switch_routes");
        expected.push("cloudflared_lifecycle");
        expected.push("container_metrics_history");
        expected.push("soak");
        expected.push("update_from_previous");
        expected.push("registry_cleanup");
        expected.push("saml_keycloak");
        expected.push("backup_history");
        expected.push("volume_backup_restore");
        expected.push("backup_options");
        expected.push("backup_safety_net");
        expected.push("restore_plan");
        expected.push("postgres_pitr");
        expected.push("emergency_export");
        expected.push("backup_restore_engines");
        expected.push("volume_backup_schedule");
        expected.push("webserver_restore_logs");
        expected.push("backup_restore_newest");
        expected.push("backup_restore_postgis");
        expected.push("backup_rotation");
        expected.push("app_build_options");
        expected.push("preview_lifecycle");
        expected.push("preview_fork_blocked");
        expected.push("preview_deploy_log_path");
        expected.push("app_github_patch_repo");
        expected.push("app_github_deploy");
        expected.push("preview_fork_head");
        expected.push("preview_public_no_secrets");
        expected.push("preview_teardown_race");
        expected.push("preview_fork_manual");
        expected.push("preview_public_no_mounts");
        expected.push("preview_status_own");
        expected.push("preview_git_source_branch");
        expected.push("preview_git_source_closed");
        expected.push("preview_git_source_webhook");
        expected.push("two_node_resource_move");
        expected.push("build_resource");
        expected.push("image_auto_update");
        expected.push("server_bulk_actions");
        expected.push("terminal_controls");
        expected.push("terminal_sessions");
        expected.push("terminal_resize");
        expected.push("terminal_execute_bounds");
        expected.push("swarm_resources");
        expected.push("build_cache_remote");
        expected.push("server_health_jobs");
        expected.push("server_registries");
        expected.push("swarm_service_update_auth");
        expected.push("panel_metrics");
        expected.push("procedures");
        expected.push("scripted_actions");
        expected.push("resource_sync");
        expected.push("repo_resource");
        expected.push("general_webhooks");
        expected.push("automation_schedules");
        expected.push("schedule_history");
        expected.push("log_drains");
        expected.push("telemetry_provider");
        expected.push("app_health_monitor");
        expected.push("access_log_toggle");
        expected.push("container_cpu_usage");
        expected.push("proxy_switch_traffic");
        expected.push("db_browser_sql");
        expected.push("db_browser_nosql");
        expected.push("npm_registry");
        expected.push("image_scan");
        expected.push("plugin_sample");
        expected.push("traffic_trusted_proxies");
        expected.push("otel_ingest");
        expected.push("sentry_ingest");
        expected.push("web_analytics");
        expected.push("session_replay");
        expected.push("log_search");
        expected.push("transactional_email");
        expected.push("kv_blob");
        expected.push("flags_sdk");
        expected.push("uptime_status_page");
        expected.push("two_node_agent_transport");
        expected.push("wireguard_mesh");
        expected.push("federation");
        expected.push("multi_node_placement");
        expected.push("network_policy");
        expected.push("scale_to_zero");
        expected.push("edge_cache");
        expected.push("postgres_failover");
        expected.push("devtools_groups_credentials");
        expected.push("devtools_importers");
        expected.push("server_security_tools");
        expected.push("server_host_logs");
        expected.push("server_patching");
        assert_eq!(names, expected);
        for scenario in &all {
            assert!(
                scenario.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{} is not a plain word",
                scenario.name
            );
            assert!(!scenario.about.is_empty(), "{} has no description", scenario.name);
        }
    }

    /// The acceptance line of P01.S03: "The rest exist and are marked ignored,
    /// each naming the step that enables it."
    #[test]
    fn a_scenario_that_waits_names_the_step_whose_verify_runs_it() {
        for scenario in all() {
            let expected =
                WAITS_FOR.iter().find(|(name, _)| *name == scenario.name).map(|(_, step)| *step);
            assert_eq!(scenario.waits_for, expected, "{}", scenario.name);
            let Some(step) = expected else { continue };
            let section =
                step_section(step).unwrap_or_else(|| panic!("docs/plans has no step {step}"));
            assert!(
                section.contains(scenario.name),
                "{step} does not name the scenario `{}` that waits for it:\n{section}",
                scenario.name
            );
        }
    }

    /// The scenario table of P01.S03 and the runner say the same thing: the
    /// same scenarios, in the same order, each proving what the table says.
    #[test]
    fn the_runner_has_exactly_the_scenarios_of_the_step_table() {
        let section = step_section("P01.S03").expect("docs/plans has the step P01.S03");
        let rows: Vec<(&str, &str)> = section
            .lines()
            .filter_map(|line| {
                let (name, proves) = line.strip_prefix("| `")?.split_once("` | ")?;
                Some((name, proves.strip_suffix(" |")?))
            })
            .collect();
        assert_eq!(rows.iter().map(|(name, _)| *name).collect::<Vec<_>>(), CORE);

        let core: Vec<Scenario> =
            all().into_iter().filter(|scenario| CORE.contains(&scenario.name)).collect();
        assert_eq!(core.len(), rows.len(), "every row of the table is a scenario");
        for (scenario, (name, proves)) in core.iter().zip(rows) {
            assert_eq!(scenario.name, name);
            assert_eq!(
                scenario.about, proves,
                "what `{name}` proves in the plan and in the runner"
            );
        }
    }

    /// P01.S04 names its scenario in its Verify line, and the runner has it:
    /// one that must pass, on both nodes.
    #[test]
    fn the_two_node_scenario_is_the_verify_command_of_its_step() {
        let section = step_section("P01.S04").expect("docs/plans has the step P01.S04");
        assert!(section.contains("- **Verify:** `just e2e two_node_smoke`"), "{section}");
        let scenario = all()
            .into_iter()
            .find(|scenario| scenario.name == "two_node_smoke")
            .expect("the runner has no scenario two_node_smoke");
        assert_eq!(scenario.waits_for, None, "it has to pass today");
        assert_eq!(scenario.topology, Topology::TwoNodes);
    }

    /// The smoke script the runner replaced, and the test of its database helpers. P01.S07
    /// deleted both. Each is spelled in two parts, so that this file does not carry the names
    /// it forbids in every file that is not Markdown.
    const GONE: [&str; 2] =
        [concat!("scripts/smoke", ".sh"), concat!("scripts/test_smoke_db_", "helpers.sh")];

    /// Every file under a root. Left out is what holds none of its content: its history and
    /// every other dot-directory but `.github`, the reference projects, and what a build, an
    /// install or a test run leaves behind, `is_repository_dir` naming each one. A directory is
    /// left out by its name and for no other reason: one was once for the underscore its name
    /// began with, and the tests of the admin, under `__tests__`, were never read.
    fn files_under(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if kind.is_dir() {
                    if is_repository_dir(&name) {
                        stack.push(path);
                    }
                } else if kind.is_file() {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    fn is_repository_dir(name: &str) -> bool {
        match name {
            ".github" => true,
            "ref" | "target" | "node_modules" | "dist" | "playwright-report" | "test-results"
            | "__pycache__" | "__visual_parity__" => false,
            _ => !name.starts_with('.'),
        }
    }

    /// The first of `GONE` a text names. No file that is not Markdown has prose: in code the name
    /// would be a path a program uses, and in a comment it has no purpose. There the name itself
    /// is the citation.
    fn any_named(text: &str) -> Option<&'static str> {
        GONE.iter().copied().find(|name| text.contains(name))
    }

    /// The first of `GONE` a text names on a byte the mask says Markdown does not show as text.
    fn first_cited(text: &str, mask: &[bool]) -> Option<&'static str> {
        GONE.iter()
            .copied()
            .flat_map(|name| text.match_indices(name).map(move |(at, _)| (at, name)))
            .filter(|(at, name)| mask[*at..*at + name.len()].iter().any(|&not_text| not_text))
            .min_by_key(|(at, _)| *at)
            .map(|(_, name)| name)
    }

    /// HTML elements whose content is shown as code, and that Markdown allows inside prose.
    const CODE_ELEMENTS: [&str; 5] = ["code", "pre", "kbd", "samp", "tt"];

    /// The elements of a block of HTML that Markdown takes as it is, to their closing tag, and
    /// that tag.
    const RAW_BLOCKS: [(&str, &str); 4] = [
        ("pre", "</pre>"),
        ("script", "</script>"),
        ("style", "</style>"),
        ("textarea", "</textarea>"),
    ];

    /// Every line of a Markdown text that cites one of `GONE`: its number and the name.
    ///
    /// Markdown has prose, which may name what a file was: a dated row that says what ran keeps
    /// its path there. What a file says in prose is its own affair, and no test of it is made.
    /// Cited is the name wherever Markdown would not show it as text, where a reader or a tool
    /// takes it for a file that exists or a command to run: in a code span or a code block,
    /// fenced or indented; in the destination of a link, inline or defined; and in HTML, between
    /// the angle brackets of a tag, an autolink or a comment, and inside an element that shows
    /// code. A delimiter that nothing closes in its paragraph is text, as Markdown shows it.
    ///
    /// It is a reader of what a line shows, not a parser of Markdown. Two readings err toward
    /// citing: a line indented by four is a code block unless the line above continues a
    /// paragraph, where Markdown would still call it prose inside a list item after a blank
    /// line; and the cells of a table row are read as one line, so a backtick string in one
    /// cell can close in another.
    fn citations(text: &str) -> Vec<(usize, &'static str)> {
        /// The lines of one paragraph, cited into `out` by their numbers, the first one's given.
        /// Reference definitions come first, each a line of its own; the rest is read together.
        fn cite_paragraph(lines: &[&str], first: usize, out: &mut Vec<(usize, &'static str)>) {
            let mut number = first;
            let mut rest = lines;
            while let Some(&line) = rest.first() {
                let end = definition_end(line);
                if end == 0 {
                    break;
                }
                out.extend(any_named(&line[..end]).map(|name| (number, name)));
                rest = &rest[1..];
                number += 1;
            }
            let mask = inline_mask(&rest.join("\n"));
            let mut offset = 0;
            for (index, line) in rest.iter().enumerate() {
                if let Some(name) = first_cited(line, &mask[offset..offset + line.len()]) {
                    out.push((number + index, name));
                }
                offset += line.len() + 1;
            }
        }

        let mut out = Vec::new();
        let mut fence: Option<(char, usize)> = None;
        let mut raw: Option<&'static str> = None;
        let mut unit: Vec<&str> = Vec::new();
        let mut unit_start = 0;
        for (index, line) in text.lines().enumerate() {
            let number = index + 1;
            let (inner, quoted) = inside_quotes(line);
            if let Some(closing) = raw {
                out.extend(any_named(inner).map(|name| (number, name)));
                if inner.to_ascii_lowercase().contains(closing) {
                    raw = None;
                }
                continue;
            }
            if let Some((character, opened)) = fence {
                if closes_fence(inner, character, opened) {
                    fence = None;
                } else {
                    out.extend(any_named(inner).map(|name| (number, name)));
                }
                continue;
            }
            let opens_fence = fence_marker(inner)
                .filter(|(character, _, after)| *character == '~' || !after.contains('`'));
            let opens_raw = raw_html_block(inner);
            if (indent_of(inner) >= 4 && unit.is_empty())
                || opens_fence.is_some()
                || opens_raw.is_some()
            {
                cite_paragraph(&std::mem::take(&mut unit), unit_start, &mut out);
                out.extend(any_named(inner).map(|name| (number, name)));
                fence = opens_fence.map(|(character, opened, _)| (character, opened));
                raw = opens_raw.filter(|closing| !inner.to_ascii_lowercase().contains(closing));
            } else if holds_no_prose(inner) {
                cite_paragraph(&std::mem::take(&mut unit), unit_start, &mut out);
            } else if stands_alone(inner) {
                cite_paragraph(&std::mem::take(&mut unit), unit_start, &mut out);
                cite_paragraph(&[inner], number, &mut out);
            } else {
                if quoted || begins_block(inner) || unit.is_empty() {
                    cite_paragraph(&std::mem::take(&mut unit), unit_start, &mut out);
                    unit_start = number;
                }
                unit.push(inner);
            }
        }
        cite_paragraph(&unit, unit_start, &mut out);
        out
    }

    /// For each byte of a paragraph, whether Markdown does not show it as text: a code span, the
    /// destination of a link, or HTML.
    fn inline_mask(text: &str) -> Vec<bool> {
        let mut mask = vec![false; text.len()];
        let mut at = 0;
        while at < text.len() {
            let rest = &text[at..];
            let Some(character) = rest.chars().next() else {
                break;
            };
            let step = match character {
                '\\' => rest.chars().nth(1).map_or(1, |escaped| 1 + escaped.len_utf8()),
                '`' => {
                    let run = backtick_run(rest);
                    let end = span_end(rest, run).unwrap_or(run);
                    mask[at..at + end].fill(true);
                    end
                }
                ']' if rest.starts_with("](") => {
                    let end = link_end(rest);
                    mask[at..at + end].fill(true);
                    end
                }
                '<' => {
                    let end = angle_end(rest);
                    mask[at..at + end].fill(true);
                    end.max(1)
                }
                _ => character.len_utf8(),
            };
            at += step;
        }
        mask
    }

    /// How far a line is indented, a tab to the next column of four.
    fn indent_of(line: &str) -> usize {
        let mut column = 0;
        for character in line.chars() {
            match character {
                ' ' => column += 1,
                '\t' => column += 4 - column % 4,
                _ => break,
            }
        }
        column
    }

    /// A line without the markers of the block quotes around it, and whether it had any.
    fn inside_quotes(line: &str) -> (&str, bool) {
        let mut rest = line;
        let mut quoted = false;
        loop {
            let spaces = rest.len() - rest.trim_start_matches(' ').len();
            if spaces > 3 || !rest[spaces..].starts_with('>') {
                return (rest, quoted);
            }
            let after = &rest[spaces + 1..];
            rest = after.strip_prefix(' ').unwrap_or(after);
            quoted = true;
        }
    }

    /// A line that holds no prose of its own: blank, or a rule.
    fn holds_no_prose(inner: &str) -> bool {
        inner.trim().chars().all(|character| matches!(character, '-' | '=' | '_' | '*'))
    }

    /// A line whose prose is its own and continues no paragraph: a heading, or the row of a table.
    fn stands_alone(inner: &str) -> bool {
        inner.trim_start().starts_with(['#', '|'])
    }

    /// A line that begins a block of its own inside the text: a list item. A block quote does the
    /// same, and is known by its marker. A line of HTML does not: a tag on a line of its own may
    /// open an element that closes lines below, in the same paragraph.
    fn begins_block(inner: &str) -> bool {
        begins_list_item(inner)
    }

    /// The first line of a list item. An ordered list ends the paragraph above it only where it
    /// starts with one.
    fn begins_list_item(line: &str) -> bool {
        let body = line.trim_start();
        let content = |after: &str| after.is_empty() || after.starts_with([' ', '\t']);
        let bullet = body.strip_prefix(['-', '+', '*']).is_some_and(content);
        let ordered =
            body.strip_prefix("1.").or_else(|| body.strip_prefix("1)")).is_some_and(content);
        bullet || ordered
    }

    /// A fence, if a line is one: the character of its run, how long the run is, and the rest of
    /// the line after it. Three backticks or tildes open a block, and as many or more of the same
    /// character close it; a shorter run inside is content, and so is a run of the other kind.
    fn fence_marker(line: &str) -> Option<(char, usize, &str)> {
        if indent_of(line) > 3 {
            return None;
        }
        let body = line.trim_start();
        let character = body.chars().next()?;
        if character != '`' && character != '~' {
            return None;
        }
        let run = body.chars().take_while(|seen| *seen == character).count();
        if run < 3 {
            return None;
        }
        Some((character, run, &body[run..]))
    }

    /// Whether a line closes a fence of `character` that a run of `opened` opened: as many or
    /// more of the same character, and nothing else on the line.
    fn closes_fence(line: &str, character: char, opened: usize) -> bool {
        fence_marker(line).is_some_and(|(seen, run, after)| {
            seen == character && run >= opened && after.trim().is_empty()
        })
    }

    /// A line that begins a block of HTML that Markdown takes as it is, and what ends it: `pre`,
    /// `script`, `style` and `textarea` run to their closing tag, and a comment to `-->`.
    fn raw_html_block(line: &str) -> Option<&'static str> {
        if indent_of(line) > 3 {
            return None;
        }
        let line = line.trim_start();
        if line.starts_with("<!--") {
            return Some("-->");
        }
        let line = line.strip_prefix('<')?.to_ascii_lowercase();
        RAW_BLOCKS
            .iter()
            .find(|(opens, _)| {
                line.strip_prefix(opens)
                    .is_some_and(|then| then.is_empty() || then.starts_with([' ', '\t', '>']))
            })
            .map(|(_, closing)| *closing)
    }

    /// How many backticks a text begins with.
    fn backtick_run(text: &str) -> usize {
        text.chars().take_while(|character| *character == '`').count()
    }

    /// Where a code span that opens with `opened` backticks at the start of `rest` ends, if a
    /// backtick string as long closes it in the rest of the paragraph. A string of another length
    /// is content.
    fn span_end(rest: &str, opened: usize) -> Option<usize> {
        let mut at = opened;
        while let Some(found) = rest[at..].find('`') {
            at += found;
            let run = backtick_run(&rest[at..]);
            if run == opened {
                return Some(at + run);
            }
            at += run;
        }
        None
    }

    /// How long a link destination is from where it starts: `<...>`, or a run without whitespace
    /// whose parentheses balance, so that the one that closes the link is not part of it.
    fn destination_len(destination: &str) -> usize {
        if destination.starts_with('<') {
            return destination.find('>').map_or(destination.len(), |end| end + 1);
        }
        let mut depth = 0usize;
        for (at, character) in destination.char_indices() {
            match character {
                '(' => depth += 1,
                ')' if depth == 0 => return at,
                ')' => depth -= 1,
                _ if character.is_whitespace() || character.is_control() => return at,
                _ => {}
            }
        }
        destination.len()
    }

    /// Where the destination of a link ends, from the `](` that follows its words.
    fn link_end(rest: &str) -> usize {
        let after = &rest[2..];
        let spaces = after.len() - after.trim_start().len();
        2 + spaces + destination_len(&after[spaces..])
    }

    /// Where a reference definition ends, if a line is one: after at most three spaces, a label
    /// in brackets, a colon and a destination. A line that is no definition ends at nothing.
    fn definition_end(line: &str) -> usize {
        let spaces = line.len() - line.trim_start_matches(' ').len();
        let rest = &line[spaces..];
        if spaces > 3 || !rest.starts_with('[') {
            return 0;
        }
        let Some(label_end) = rest.find("]:") else {
            return 0;
        };
        let after = &rest[label_end + 2..];
        let before_destination = after.len() - after.trim_start().len();
        spaces + label_end + 2 + before_destination + destination_len(&after[before_destination..])
    }

    /// What follows a `<` in a paragraph, to where it ends there: a comment to its `-->`, a tag
    /// or an autolink to its `>`, and an element that shows code to its closing tag. A `<` that
    /// begins none of these, or that nothing closes, ends at nothing: it is text.
    fn angle_end(rest: &str) -> usize {
        if let Some(comment) = rest.strip_prefix("<!--") {
            return comment.find("-->").map_or(0, |end| end + 7);
        }
        let after = &rest[1..];
        let tag = after.starts_with(['/', '!', '?'])
            || after.chars().next().is_some_and(|character| character.is_ascii_alphabetic());
        if !tag {
            return 0;
        }
        let Some(close) = rest.find('>') else {
            return 0;
        };
        let end = close + 1;
        let element = CODE_ELEMENTS.iter().copied().find(|element| {
            after
                .to_ascii_lowercase()
                .strip_prefix(element)
                .is_some_and(|then| then.starts_with([' ', '\t', '>']))
        });
        element.map_or(end, |element| {
            closing_tag(&rest[end..], element).map_or(end, |closed| end + closed)
        })
    }

    /// Where the closing tag of `element` ends in a text, if the text has one.
    fn closing_tag(text: &str, element: &str) -> Option<usize> {
        let lower = text.to_ascii_lowercase();
        let mut from = 0;
        while let Some(found) = lower[from..].find("</") {
            let name = from + found + 2;
            if lower[name..].starts_with(element)
                && text[name + element.len()..].trim_start().starts_with('>')
            {
                let after_name = &text[name + element.len()..];
                return Some(text.len() - after_name.trim_start().len() + 1);
            }
            from = name;
        }
        None
    }

    /// Every place under `root` that names one of `GONE` as a file or a command: its path,
    /// relative to the root, its line, and how it is named.
    fn offenders_under(root: &Path) -> Vec<String> {
        let mut offenders: Vec<String> = GONE
            .iter()
            .filter(|name| root.join(name).exists())
            .map(|name| format!("{name}: still in the tree"))
            .collect();
        for path in files_under(root) {
            let shown = path.strip_prefix(root).unwrap_or(&path).display().to_string();
            let Ok(bytes) = std::fs::read(&path) else {
                offenders.push(format!("{shown} (unreadable)"));
                continue;
            };
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let markdown = path.extension().is_some_and(|extension| extension == "md");
            let found: Vec<(usize, &'static str)> = if markdown {
                citations(text)
            } else {
                text.lines()
                    .enumerate()
                    .filter_map(|(index, line)| any_named(line).map(|name| (index + 1, name)))
                    .collect()
            };
            for (number, name) in found {
                let how =
                    if markdown { ", which Markdown shows as code or as an address" } else { "" };
                offenders.push(format!("{shown}:{number} {name}{how}"));
            }
        }
        offenders
    }

    /// P01.S07, the last of its Do text: the script and the test of its helpers are deleted, and
    /// no file of the repository cites either again.
    #[test]
    fn the_smoke_script_is_gone_and_nothing_cites_it_as_a_file_or_a_command() {
        let offenders = offenders_under(&repo_root());
        assert!(
            offenders.is_empty(),
            "P01.S07 deleted the smoke script and the test of its helpers. Prose in a Markdown \
             file may name either, in a dated row or anywhere else. Markdown may not show either \
             as code or as an address, and no file that is not Markdown may name either at all. \
             For a file to open or a command to run, point at `just e2e smoke`:\n{}",
            offenders.join("\n")
        );
    }

    /// Audit 3 found the first of these and others like it passing the guard, which read
    /// backticks one at a time and a fence by three of them. The rest are where else Markdown
    /// shows a name as code or as an address and not as text. Each text is cited, by the name
    /// written in it.
    #[test]
    fn markdown_cites_a_name_wherever_it_shows_it_as_code_or_as_an_address() {
        let script = GONE[0];
        let helpers = GONE[1];
        let cases: [(&str, String, &str); 35] = [
            ("a link destination in prose", format!("[the smoke test](../{script})"), script),
            ("the destination of a picture", format!("![the smoke test]({script})"), script),
            (
                "a link destination in angle brackets",
                format!("[the smoke test](<{script}>)"),
                script,
            ),
            (
                "the destination of a reference definition",
                format!("[the smoke test]: {script}"),
                script,
            ),
            (
                "the destination of a definition in angle brackets",
                format!("[the smoke test]: <{script}>"),
                script,
            ),
            (
                "the destination of a link to the helper test",
                format!("[the test of its helpers]({helpers})"),
                helpers,
            ),
            ("an autolink", format!("<https://example.invalid/{script}>"), script),
            ("a span of one backtick", format!("`{script}`"), script),
            ("a span of two backticks", format!("``{script}``"), script),
            ("a span of two backticks around one", format!("``run ` it as {script}``"), script),
            (
                "a span that runs over two lines",
                format!("`OXPLOY_BIN=core/target/debug/oxploy\n{script}`"),
                script,
            ),
            ("a fence of three backticks", format!("```\n{script}\n```"), script),
            (
                "a fence of four backticks around a line of three",
                format!("````\n```\n{script}\n```\n````"),
                script,
            ),
            (
                "a backtick fence a line of tildes does not close",
                format!("```\n~~~\n{script}\n```"),
                script,
            ),
            ("a fence of tildes", format!("~~~\n{script}\n~~~"), script),
            (
                "a fence of four tildes around a line of three",
                format!("~~~~\n~~~\n{script}\n~~~\n~~~~"),
                script,
            ),
            ("the helper test in a fence of tildes", format!("~~~\n{helpers}\n~~~"), helpers),
            (
                "a code block indented by four spaces after a blank line",
                format!("Text before it.\n\n    {script}"),
                script,
            ),
            (
                "a code block indented by four spaces after a heading",
                format!("# Heading\n    {script}"),
                script,
            ),
            (
                "a code block indented by a tab after a blank line",
                format!("Text before it.\n\n\t{script}"),
                script,
            ),
            (
                "a code block indented under a table",
                format!("| a | b |\n|---|---|\n| 1 | 2 |\n    {script}"),
                script,
            ),
            (
                "a code block indented inside a quote",
                format!("> Text before it.\n>\n>     {script}"),
                script,
            ),
            ("a fence inside a quote", format!("> ```\n> {script}\n> ```"), script),
            ("HTML code on one line", format!("<code>{script}</code>"), script),
            ("HTML code over two lines", format!("<code>\n{script}\n</code>"), script),
            (
                "HTML code around another element",
                format!("<code>a <b>bold</b> {script}</code>"),
                script,
            ),
            ("an HTML attribute", format!("<a href=\"{script}\">the smoke test</a>"), script),
            (
                "an HTML attribute on the line after the tag's",
                format!("<a\nhref=\"{script}\">the smoke test</a>"),
                script,
            ),
            ("an HTML pre block over three lines", format!("<pre>\n{script}\n</pre>"), script),
            ("an HTML pre block on one line", format!("<pre>{script}</pre>"), script),
            (
                "a pre block's last line, after its closing tag",
                format!("<pre>\nthe script\n</pre> then {script}"),
                script,
            ),
            ("an HTML script block", format!("<script>\n{script}\n</script>"), script),
            ("an HTML comment over two lines", format!("<!-- ran\n{script} -->"), script),
            (
                "a comment block's last line, after its close",
                format!("<!--x\n--> then {script}"),
                script,
            ),
            (
                "an ordered list item that starts with two, which continues the paragraph",
                format!(
                    "A stray ` backtick.\n2. {script} in what is still the paragraph, and ` a closing one."
                ),
                script,
            ),
        ];
        let missed: Vec<&str> = cases
            .iter()
            .filter(|(_, markdown, named)| {
                !citations(markdown).iter().any(|(_, found)| found == named)
            })
            .map(|(what, _, _)| *what)
            .collect();
        assert!(
            missed.is_empty(),
            "Markdown shows the name as code or as an address here, and nothing cited it: {missed:?}"
        );
    }

    /// Prose is prose wherever Markdown shows it as text: in a row that says what ran, and in a
    /// paragraph that is no row. The guard's message once read as if only a dated row might
    /// name either, and nothing checked that. The message says what is checked now, and this
    /// holds it to the same. The name is matched whole, as any other file's is: one that a
    /// backtick breaks in two is no name to the guard.
    #[test]
    fn markdown_prose_may_name_them_in_a_dated_row_and_anywhere_else() {
        let script = GONE[0];
        let helpers = GONE[1];
        let (directory, file) = script.split_once('/').expect("the name has a directory");
        let cases = [
            (
                "a row that says what ran",
                format!(
                    "| REP-010 | `oxploy setup` works on a fresh host | O | ✅ | Live on Linux in {script}: setup starts Swarm | — |"
                ),
            ),
            (
                "a paragraph that is no row, as the crate's README has",
                format!(
                    "It replaced the smoke script of P00.S09, {script}, which P01.S07 deleted."
                ),
            ),
            (
                "the Files line of a step",
                format!("- **Files:** {script} and {helpers}, both deleted by P01.S07"),
            ),
            ("the words of a link", format!("[{script}](https://example.invalid)")),
            (
                "the title of a link",
                format!("[the smoke test](https://example.invalid \"once {script}\")"),
            ),
            (
                "a line indented by four that continues a paragraph",
                format!("Text before it.\n    {script}"),
            ),
            (
                "a line indented by four that continues a list item",
                format!("- An item\n    {script}"),
            ),
            (
                "prose between two code spans",
                format!("`just e2e smoke` is the check; {script} is gone; `tb smoke` went with it"),
            ),
            (
                "text inside an HTML paragraph element",
                format!("<p>Ran {script} on 2026-11-05.</p>"),
            ),
            ("an angle bracket that begins no tag", format!("When a < b, {script} is prose.")),
            ("a name a backtick breaks in two", format!("{directory}/`{file}`")),
            (
                "a backtick string that nothing in the paragraph closes, and prose after it",
                format!("Use the ` character; {script} is prose."),
            ),
            (
                "the same, with the prose on the next line of the paragraph",
                format!("A stray ` backtick.\n{script} is prose, in the same paragraph."),
            ),
        ];
        let cited_anyway: Vec<&str> = cases
            .iter()
            .filter(|(_, markdown)| !citations(markdown).is_empty())
            .map(|(what, _)| *what)
            .collect();
        assert!(cited_anyway.is_empty(), "prose that was cited: {cited_anyway:?}");
    }

    /// A code span may run from one line of a paragraph to the next, and it ends where the
    /// paragraph ends: at a blank line, and at a line that begins a block of its own. Each second
    /// line here carries a backtick that would close the first line's, if the paragraph went on.
    #[test]
    fn a_span_ends_where_its_paragraph_ends() {
        let script = GONE[0];
        let cases = [
            (
                "a blank line",
                format!("A stray ` backtick.\n\n{script} in a new paragraph, and ` a closing one."),
            ),
            (
                "a bullet",
                format!("A stray ` backtick.\n- {script} in a list item, and ` a closing one."),
            ),
            (
                "an ordered list item that starts with one",
                format!("A stray ` backtick.\n1. {script} in a list item, and ` a closing one."),
            ),
            ("a heading", format!("A stray ` backtick.\n# {script}, and ` a closing one")),
            (
                "a line that begins with a pipe, the row of a table",
                format!("A stray ` backtick.\n| {script}, and ` a closing one |"),
            ),
            (
                "a quote",
                format!("A stray ` backtick.\n> {script} in a quote, and ` a closing one."),
            ),
        ];
        let cited_anyway: Vec<&str> = cases
            .iter()
            .filter(|(_, markdown)| !citations(markdown).is_empty())
            .map(|(what, _)| *what)
            .collect();
        assert!(cited_anyway.is_empty(), "prose that was cited: {cited_anyway:?}");
    }

    /// The guard over a tree of its own: a Markdown file is read for what it shows as text,
    /// any other file for its names, and a directory is walked whatever its name begins with.
    #[test]
    fn the_guard_cites_what_a_tree_shows_as_code_and_names_in_any_other_file() {
        let root = tempfile::tempdir().unwrap();
        let script = GONE[0];
        let files = [
            (
                "README.md",
                format!(
                    "It replaced {script}, which P01.S07 deleted.\n\n[the smoke test]({script})\n"
                ),
            ),
            ("docs/plan.md", format!("| REP-010 | Live on Linux in {script} | — |\n")),
            ("src/lib/__tests__/client.test.ts", format!("// {script}\n")),
            ("notes.txt", format!("{script}\n")),
        ];
        for (path, text) in &files {
            let file = root.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        assert_eq!(
            offenders_under(root.path()),
            [
                format!("README.md:3 {script}, which Markdown shows as code or as an address"),
                format!("notes.txt:1 {script}"),
                format!("src/lib/__tests__/client.test.ts:1 {script}"),
            ]
        );
    }

    /// Every directory is walked but the ones `is_repository_dir` names. One was left out once
    /// for the underscore its name begins with, which the comment of the walk did not say, and
    /// the four `__tests__` directories of `admin/src` were never read.
    #[test]
    fn the_walk_reads_every_directory_but_the_ones_it_names() {
        let root = tempfile::tempdir().unwrap();
        let read = [
            ".github/workflows/ci.yml",
            "_build/out.js",
            "docs/guide.md",
            "src/lib/__tests__/client.test.ts",
        ];
        let left = [
            ".git/config",
            "__pycache__/check_plan.pyc",
            "__visual_parity__/home.png",
            "dist/app.js",
            "node_modules/typescript/index.js",
            "playwright-report/index.html",
            "ref/upstream/README.md",
            "target/debug/app",
            "test-results/a-failed.png",
        ];
        for path in read.iter().chain(left.iter()) {
            let file = root.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let walked: Vec<String> = files_under(root.path())
            .into_iter()
            .map(|path| path.strip_prefix(root.path()).unwrap().display().to_string())
            .collect();
        assert_eq!(
            walked, read,
            "the walk reads what is the repository's and leaves out what `is_repository_dir` names"
        );
    }

    /// P01.S07 moved every reference that named the smoke script as the check to run to the
    /// runner. These four documents are where it told people to run it.
    #[test]
    fn the_documents_that_sent_people_to_the_smoke_script_send_them_to_the_runner() {
        let without: Vec<&str> =
            ["CLAUDE.md", "README.md", "docs/engineering.md", "docs/README.md"]
                .into_iter()
                .filter(|document| {
                    let text = std::fs::read_to_string(repo_root().join(document))
                        .unwrap_or_else(|error| panic!("{document} cannot be read: {error}"));
                    !text.contains("just e2e smoke")
                })
                .collect();
        assert!(
            without.is_empty(),
            "these do not name `just e2e smoke`, the end-to-end check to run: {without:?}"
        );
    }
}
