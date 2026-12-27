//! Database migrations for Oxploy.
//!
//! All migrations are append-only (per project convention rule 10).
//! Uses `sea_orm_migration` for schema management.

#![allow(missing_debug_implementations)]

pub use sea_orm_migration::prelude::*;

mod m20250511_000001_create_enums;
mod m20250511_000002_create_auth_tables;
mod m20250511_000003_create_org_tables;
mod m20250511_000004_create_project_tables;
mod m20250511_000005_create_service_tables;
mod m20250511_000006_create_database_service_tables;
mod m20250511_000007_create_git_provider_tables;
mod m20250511_000008_create_infra_tables;
mod m20250511_000009_create_networking_tables;
mod m20250511_000010_create_notification_tables;
mod m20250511_000011_create_misc_tables;
mod m20250514_000001_add_session_fields;
mod m20250514_000002_add_updated_at_columns;
mod m20250907_000001_add_network_tables;
mod m20250907_000002_add_provider_tables;
mod m20250907_000003_add_drift_columns;
mod m20250907_000004_add_cloud_gated_tables;
mod m20250907_000005_create_custom_role;
mod m20250907_000006_add_traefik_dashboard;
mod m20250912_000001_two_factor_unique_user;
mod m20250912_000002_rollback_version_nullable;
mod m20261105_000001_normalize_stored_env;
mod m20261107_000001_add_instance_timezone;
mod m20261107_000002_rename_dokploy_schema_names;
mod m20261124_000001_create_job_table;
mod m20261202_000001_add_deployment_queue_limit;
mod m20261202_000002_add_database_deploy_job_kind;
mod m20261202_000003_add_application_cancel_superseded;
mod m20261202_000004_create_cron_entry;
mod m20261202_000005_add_task_history;
mod m20261203_000001_add_server_jump_server_id;
mod m20261203_000002_add_application_health_check;
mod m20261203_000003_add_server_runtime_target;
mod m20261203_000004_add_resource_network_id;
mod m20261203_000005_add_application_container_options;
mod m20261203_000006_add_application_server;
mod m20261203_000007_add_reconcile_status;
mod m20261203_000008_add_paused_status;
mod m20261203_000009_add_application_build_options;
mod m20261203_000010_add_max_upload_size;
mod m20261203_000011_add_application_git_options;
mod m20261203_000012_add_rollback_retention;
mod m20261203_000013_add_application_deploy_hooks;
mod m20261203_000014_create_resource_transfer;
mod m20261203_000015_add_image_update;
mod m20261203_000016_create_service_dependency;
mod m20261204_000001_add_build_job_kind;
mod m20261204_000002_create_build;
mod m20261204_000003_create_builder;
mod m20261204_000004_create_cloud_builder_instance;
mod m20261204_000005_create_ci_token;
mod m20261204_000006_add_compose_build_command_and_raw_mode;
mod m20261204_000007_add_compose_files_and_change_tracking;
mod m20261204_000008_create_compose_policy;
mod m20261205_000001_create_engine_database;
mod m20261205_000002_add_database_config_and_init_scripts;
mod m20261205_000003_add_database_import_job_kind;
mod m20261205_000004_add_postgis_and_timescaledb_backup_types;
mod m20261205_000005_add_engine_database_mounts;
mod m20261205_000006_create_backup_execution;
mod m20261205_000007_create_compose_service_database;
mod m20261205_000008_add_backup_wal_archiving;
mod m20261205_000009_create_volume_backup_hold;
mod m20261205_000010_add_proxy_type;
mod m20261205_000011_add_proxy_upgrade_job_kind;
mod m20261205_000012_add_application_routing_options;
mod m20261205_000013_add_wildcard_domain;
mod m20261205_000014_create_managed_dns;
mod m20261205_000015_add_proxy_reconcile_job_kind;
mod m20261205_000016_add_domain_options;
mod m20261205_000017_add_domain_certificate;
mod m20261206_000001_add_forward_auth_certificate;
mod m20261206_000002_add_panel_certificate;
mod m20261206_000003_add_github_app_permissions;
mod m20261206_000004_add_preview_options;
mod m20261206_000005_add_git_provider_broken;
mod m20261206_000006_add_manual_webhook_secrets;
mod m20261206_000007_create_webhook_delivery;
mod m20261207_000001_add_cloudflare_tunnel;
mod m20261207_000002_create_server_certificate;
mod m20261207_000003_add_database_tls;
mod m20261207_000004_add_cloudflare_tunnel_api;
mod m20261207_000005_add_server_patching;
mod m20261207_000006_add_terminal_controls_and_server_registries;
mod m20261207_000007_add_cloud_provisioning;
mod m20261207_000008_add_server_transfer;
mod m20261207_000009_add_server_agent;
mod m20261207_000010_create_schedule_execution;
mod m20261207_000011_add_server_log_drain;
mod m20261207_000012_create_telemetry_provider;
mod m20261207_000013_create_traffic_rollup;
mod m20261208_000001_add_application_health_monitor;
mod m20261208_000002_add_server_traffic_request_log;
mod m20261208_000003_add_server_traffic_trusted_proxies;
mod m20261208_000004_add_server_traffic_left_logs;
mod m20261208_000005_add_server_traffic_trusted_proxies_written;
mod m20261208_000006_add_event_catalog_flags;
mod m20261208_000007_add_backup_safety_net;
mod m20261208_000008_add_server_health_jobs;
mod m20261208_000009_create_notification_throttle;
mod m20261208_000010_add_telegram_event_threads;
mod m20261208_000011_add_alert_history_routing_and_digest;
mod m20261208_000012_add_member_environment_access_tiers;
mod m20261208_000013_add_account_lifecycle_columns;
mod m20261208_000014_add_api_token_scopes_and_ip_allowlist;
mod m20261208_000015_create_oauth_provider_settings;
mod m20261208_000016_create_saml_state_tables;
mod m20261208_000017_add_passkey_settings_and_challenges;
mod m20261208_000018_create_user_groups_and_service_users;
mod m20261208_000019_add_setup_token_step_up_and_cli_login;
mod m20261209_000001_create_env_var;
mod m20261209_000002_add_application_needs_redeploy;
mod m20261209_000003_create_secret_manager_link;
mod m20261209_000004_create_instance_variable;
mod m20261209_000005_add_panel_update_settings;
mod m20261209_000006_add_mcp_write_toggle;
mod m20261210_000001_move_trusted_origins_to_instance;
mod m20261211_000001_drop_server_certificate_server_fk;
mod m20261214_000001_add_backup_compression_cpu_percentage;
mod m20261215_000001_create_edge_tables;
mod m20261215_000002_add_domain_delivery;
mod m20261216_000001_create_app_observability;
mod m20261216_000002_add_observability_alarm_flag;
mod m20261216_000003_add_automation_job_kinds;
mod m20261216_000004_create_automation_tables;
mod m20261216_000005_add_automation_action_network;
mod m20261216_000006_create_mesh_federation;
mod m20261216_000007_create_developer_tools;
mod m20261216_000008_create_ai_gateway_sandboxes;
mod m20261216_000009_create_app_services;
mod m20261216_000010_add_edge_settings_fault_inject;
mod m20261217_000001_add_app_service_email_dns_provider;
mod m20261225_000001_add_mfa_requirement;
mod m20261225_000002_add_sso_identity_index;
mod m20261225_000003_add_user_email_case_uniqueness;
mod m20261225_000010_create_volume_backup_execution;
mod m20261225_000020_add_monitor_threshold_and_severity;
mod m20261225_000030_log_cleanup_off_until_chosen;
mod m20261225_000040_add_preview_sources;
mod m20261225_000055_adopt_default_organization_rows;
mod m20261225_000060_add_audit_context;
mod m20261225_000061_add_api_key_limits;
mod m20261225_000062_add_notification_projects_and_security;
mod m20261225_000070_add_azure_enum_values;
mod m20261225_000071_add_azure_devops;
mod m20261225_000075_ai_gateway_limits;
mod m20261225_000076_email_suppression;
mod m20261225_000093_drop_backup_app_name_unique;
mod m20261225_000097_keep_accounts_working;
mod m20261225_000100_add_compose_magic_values;
mod m20261225_000104_ai_usage_without_key;

/// Ordered list of all migrations.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20250511_000001_create_enums::Migration),
            Box::new(m20250511_000002_create_auth_tables::Migration),
            Box::new(m20250511_000003_create_org_tables::Migration),
            Box::new(m20250511_000004_create_project_tables::Migration),
            Box::new(m20250511_000005_create_service_tables::Migration),
            Box::new(m20250511_000006_create_database_service_tables::Migration),
            Box::new(m20250511_000007_create_git_provider_tables::Migration),
            Box::new(m20250511_000008_create_infra_tables::Migration),
            Box::new(m20250511_000009_create_networking_tables::Migration),
            Box::new(m20250511_000010_create_notification_tables::Migration),
            Box::new(m20250511_000011_create_misc_tables::Migration),
            Box::new(m20250514_000001_add_session_fields::Migration),
            Box::new(m20250514_000002_add_updated_at_columns::Migration),
            Box::new(m20250907_000001_add_network_tables::Migration),
            Box::new(m20250907_000002_add_provider_tables::Migration),
            Box::new(m20250907_000003_add_drift_columns::Migration),
            Box::new(m20250907_000004_add_cloud_gated_tables::Migration),
            Box::new(m20250907_000005_create_custom_role::Migration),
            Box::new(m20250907_000006_add_traefik_dashboard::Migration),
            Box::new(m20250912_000001_two_factor_unique_user::Migration),
            Box::new(m20250912_000002_rollback_version_nullable::Migration),
            Box::new(m20261105_000001_normalize_stored_env::Migration),
            Box::new(m20261107_000001_add_instance_timezone::Migration),
            Box::new(m20261107_000002_rename_dokploy_schema_names::Migration),
            Box::new(m20261124_000001_create_job_table::Migration),
            Box::new(m20261202_000001_add_deployment_queue_limit::Migration),
            Box::new(m20261202_000002_add_database_deploy_job_kind::Migration),
            Box::new(m20261202_000003_add_application_cancel_superseded::Migration),
            Box::new(m20261202_000004_create_cron_entry::Migration),
            Box::new(m20261202_000005_add_task_history::Migration),
            Box::new(m20261203_000001_add_server_jump_server_id::Migration),
            Box::new(m20261203_000002_add_application_health_check::Migration),
            Box::new(m20261203_000003_add_server_runtime_target::Migration),
            Box::new(m20261203_000004_add_resource_network_id::Migration),
            Box::new(m20261203_000005_add_application_container_options::Migration),
            Box::new(m20261203_000006_add_application_server::Migration),
            Box::new(m20261203_000007_add_reconcile_status::Migration),
            Box::new(m20261203_000008_add_paused_status::Migration),
            Box::new(m20261203_000009_add_application_build_options::Migration),
            Box::new(m20261203_000010_add_max_upload_size::Migration),
            Box::new(m20261203_000011_add_application_git_options::Migration),
            Box::new(m20261203_000012_add_rollback_retention::Migration),
            Box::new(m20261203_000013_add_application_deploy_hooks::Migration),
            Box::new(m20261203_000014_create_resource_transfer::Migration),
            Box::new(m20261203_000015_add_image_update::Migration),
            Box::new(m20261203_000016_create_service_dependency::Migration),
            Box::new(m20261204_000001_add_build_job_kind::Migration),
            Box::new(m20261204_000002_create_build::Migration),
            Box::new(m20261204_000003_create_builder::Migration),
            Box::new(m20261204_000004_create_cloud_builder_instance::Migration),
            Box::new(m20261204_000005_create_ci_token::Migration),
            Box::new(m20261204_000006_add_compose_build_command_and_raw_mode::Migration),
            Box::new(m20261204_000007_add_compose_files_and_change_tracking::Migration),
            Box::new(m20261204_000008_create_compose_policy::Migration),
            Box::new(m20261205_000001_create_engine_database::Migration),
            Box::new(m20261205_000002_add_database_config_and_init_scripts::Migration),
            Box::new(m20261205_000003_add_database_import_job_kind::Migration),
            Box::new(m20261205_000004_add_postgis_and_timescaledb_backup_types::Migration),
            Box::new(m20261205_000005_add_engine_database_mounts::Migration),
            Box::new(m20261205_000006_create_backup_execution::Migration),
            Box::new(m20261205_000007_create_compose_service_database::Migration),
            Box::new(m20261205_000008_add_backup_wal_archiving::Migration),
            Box::new(m20261205_000009_create_volume_backup_hold::Migration),
            Box::new(m20261205_000010_add_proxy_type::Migration),
            Box::new(m20261205_000011_add_proxy_upgrade_job_kind::Migration),
            Box::new(m20261205_000012_add_application_routing_options::Migration),
            Box::new(m20261205_000013_add_wildcard_domain::Migration),
            Box::new(m20261205_000014_create_managed_dns::Migration),
            Box::new(m20261205_000015_add_proxy_reconcile_job_kind::Migration),
            Box::new(m20261205_000016_add_domain_options::Migration),
            Box::new(m20261205_000017_add_domain_certificate::Migration),
            Box::new(m20261206_000001_add_forward_auth_certificate::Migration),
            Box::new(m20261206_000002_add_panel_certificate::Migration),
            Box::new(m20261206_000003_add_github_app_permissions::Migration),
            Box::new(m20261206_000004_add_preview_options::Migration),
            Box::new(m20261206_000005_add_git_provider_broken::Migration),
            Box::new(m20261206_000006_add_manual_webhook_secrets::Migration),
            Box::new(m20261206_000007_create_webhook_delivery::Migration),
            Box::new(m20261207_000001_add_cloudflare_tunnel::Migration),
            Box::new(m20261207_000002_create_server_certificate::Migration),
            Box::new(m20261207_000003_add_database_tls::Migration),
            Box::new(m20261207_000004_add_cloudflare_tunnel_api::Migration),
            Box::new(m20261207_000005_add_server_patching::Migration),
            Box::new(m20261207_000006_add_terminal_controls_and_server_registries::Migration),
            Box::new(m20261207_000007_add_cloud_provisioning::Migration),
            Box::new(m20261207_000008_add_server_transfer::Migration),
            Box::new(m20261207_000009_add_server_agent::Migration),
            Box::new(m20261207_000010_create_schedule_execution::Migration),
            Box::new(m20261207_000011_add_server_log_drain::Migration),
            Box::new(m20261207_000012_create_telemetry_provider::Migration),
            Box::new(m20261207_000013_create_traffic_rollup::Migration),
            Box::new(m20261208_000001_add_application_health_monitor::Migration),
            Box::new(m20261208_000002_add_server_traffic_request_log::Migration),
            Box::new(m20261208_000003_add_server_traffic_trusted_proxies::Migration),
            Box::new(m20261208_000004_add_server_traffic_left_logs::Migration),
            Box::new(m20261208_000005_add_server_traffic_trusted_proxies_written::Migration),
            Box::new(m20261208_000006_add_event_catalog_flags::Migration),
            Box::new(m20261208_000007_add_backup_safety_net::Migration),
            Box::new(m20261208_000008_add_server_health_jobs::Migration),
            Box::new(m20261208_000009_create_notification_throttle::Migration),
            Box::new(m20261208_000010_add_telegram_event_threads::Migration),
            Box::new(m20261208_000011_add_alert_history_routing_and_digest::Migration),
            Box::new(m20261208_000012_add_member_environment_access_tiers::Migration),
            Box::new(m20261208_000013_add_account_lifecycle_columns::Migration),
            Box::new(m20261208_000014_add_api_token_scopes_and_ip_allowlist::Migration),
            Box::new(m20261208_000015_create_oauth_provider_settings::Migration),
            Box::new(m20261208_000016_create_saml_state_tables::Migration),
            Box::new(m20261208_000017_add_passkey_settings_and_challenges::Migration),
            Box::new(m20261208_000018_create_user_groups_and_service_users::Migration),
            Box::new(m20261208_000019_add_setup_token_step_up_and_cli_login::Migration),
            Box::new(m20261209_000001_create_env_var::Migration),
            Box::new(m20261209_000002_add_application_needs_redeploy::Migration),
            Box::new(m20261209_000003_create_secret_manager_link::Migration),
            Box::new(m20261209_000004_create_instance_variable::Migration),
            Box::new(m20261209_000005_add_panel_update_settings::Migration),
            Box::new(m20261209_000006_add_mcp_write_toggle::Migration),
            Box::new(m20261210_000001_move_trusted_origins_to_instance::Migration),
            Box::new(m20261211_000001_drop_server_certificate_server_fk::Migration),
            Box::new(m20261214_000001_add_backup_compression_cpu_percentage::Migration),
            Box::new(m20261215_000001_create_edge_tables::Migration),
            Box::new(m20261215_000002_add_domain_delivery::Migration),
            Box::new(m20261216_000001_create_app_observability::Migration),
            Box::new(m20261216_000002_add_observability_alarm_flag::Migration),
            Box::new(m20261216_000003_add_automation_job_kinds::Migration),
            Box::new(m20261216_000004_create_automation_tables::Migration),
            Box::new(m20261216_000005_add_automation_action_network::Migration),
            Box::new(m20261216_000006_create_mesh_federation::Migration),
            Box::new(m20261216_000007_create_developer_tools::Migration),
            Box::new(m20261216_000008_create_ai_gateway_sandboxes::Migration),
            Box::new(m20261216_000009_create_app_services::Migration),
            Box::new(m20261216_000010_add_edge_settings_fault_inject::Migration),
            Box::new(m20261217_000001_add_app_service_email_dns_provider::Migration),
            Box::new(m20261225_000001_add_mfa_requirement::Migration),
            Box::new(m20261225_000002_add_sso_identity_index::Migration),
            Box::new(m20261225_000003_add_user_email_case_uniqueness::Migration),
            Box::new(m20261225_000010_create_volume_backup_execution::Migration),
            Box::new(m20261225_000020_add_monitor_threshold_and_severity::Migration),
            Box::new(m20261225_000030_log_cleanup_off_until_chosen::Migration),
            Box::new(m20261225_000040_add_preview_sources::Migration),
            Box::new(m20261225_000055_adopt_default_organization_rows::Migration),
            Box::new(m20261225_000060_add_audit_context::Migration),
            Box::new(m20261225_000061_add_api_key_limits::Migration),
            Box::new(m20261225_000062_add_notification_projects_and_security::Migration),
            Box::new(m20261225_000070_add_azure_enum_values::Migration),
            Box::new(m20261225_000071_add_azure_devops::Migration),
            Box::new(m20261225_000075_ai_gateway_limits::Migration),
            Box::new(m20261225_000076_email_suppression::Migration),
            Box::new(m20261225_000093_drop_backup_app_name_unique::Migration),
            Box::new(m20261225_000097_keep_accounts_working::Migration),
            Box::new(m20261225_000100_add_compose_magic_values::Migration),
            Box::new(m20261225_000104_ai_usage_without_key::Migration),
        ]
    }
}
