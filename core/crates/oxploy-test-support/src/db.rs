//! Test database utilities.
#![allow(clippy::expect_used, clippy::useless_conversion, clippy::too_many_lines)]
//!
//! Provides helpers for creating in-memory SQLite databases with the schema
//! needed for service-layer unit tests. The production migrations are PostgreSQL-
//! specific (custom ENUM types, array columns, FK ordering), so we recreate the
//! tables manually here using SQLite-compatible DDL.

use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

/// Create a test database connection (in-memory SQLite, no schema).
///
/// Uses SQLite in-memory for unit tests.
pub async fn test_db() -> sea_orm::DatabaseConnection {
    sea_orm::Database::connect("sqlite::memory:").await.expect("failed to create test database")
}

/// Create an in-memory SQLite database with the auth schema applied.
///
/// Tables created: `user`, `session`, `apikey`, `two_factor`, `account`,
/// `web_server_settings`.
///
/// This is a lightweight alternative to running the full Postgres migration
/// suite. Enum columns are stored as TEXT (SQLite has no native ENUM type).
pub async fn create_test_db_auth() -> sea_orm::DatabaseConnection {
    let db = test_db().await;

    // Enable foreign keys in SQLite.
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        "PRAGMA foreign_keys = ON".into(),
    ))
    .await
    .expect("failed to enable foreign keys");

    // ── user ──────────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "user" (
            "id"          TEXT PRIMARY KEY,
            "firstName"   TEXT NOT NULL DEFAULT '',
            "lastName"    TEXT NOT NULL DEFAULT '',
            "isRegistered" INTEGER NOT NULL DEFAULT 0,
            "expirationDate" TEXT NOT NULL DEFAULT '',
            "createdAt"   TEXT NOT NULL,
            "created_at"  TEXT NOT NULL,
            "two_factor_enabled" INTEGER,
            "email"       TEXT NOT NULL UNIQUE,
            "email_verified" INTEGER NOT NULL DEFAULT 0,
            "image"       TEXT,
            "banned"      INTEGER,
            "ban_reason"  TEXT,
            "ban_expires" TEXT,
            "updated_at"  TEXT NOT NULL,
            "role"        TEXT NOT NULL DEFAULT 'user',
            "enablePaidFeatures" INTEGER NOT NULL DEFAULT 0,
            "allowImpersonation" INTEGER NOT NULL DEFAULT 0,
            "enableEnterpriseFeatures" INTEGER NOT NULL DEFAULT 0,
            "licenseKey"  TEXT,
            "isValidEnterpriseLicense" INTEGER NOT NULL DEFAULT 0,
            "stripeCustomerId" TEXT,
            "stripeSubscriptionId" TEXT,
            "serversQuantity" INTEGER NOT NULL DEFAULT 0,
            "sendInvoiceNotifications" INTEGER NOT NULL DEFAULT 0,
            "isEnterpriseCloud" INTEGER NOT NULL DEFAULT 0,
            "trustedOrigins" TEXT,
            "bookmarkedTemplates" TEXT,
            "onboardingCompletedAt" TIMESTAMP
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create user table");

    // ── session ───────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "session" (
            "id"          TEXT PRIMARY KEY,
            "expires_at"  TEXT NOT NULL,
            "token"       TEXT NOT NULL UNIQUE,
            "created_at"  TEXT NOT NULL,
            "updated_at"  TEXT NOT NULL,
            "ip_address"  TEXT,
            "user_agent"  TEXT,
            "user_id"     TEXT NOT NULL REFERENCES "user"("id") ON DELETE CASCADE,
            "impersonated_by" TEXT,
            "active_organization_id" TEXT,
            "is_revoked"   BOOLEAN NOT NULL DEFAULT 0,
            "last_active_at" TEXT
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create session table");

    // ── apikey ────────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "apikey" (
            "id"          TEXT PRIMARY KEY,
            "name"        TEXT,
            "start"       TEXT,
            "prefix"      TEXT,
            "key"         TEXT NOT NULL,
            "config_id"   TEXT NOT NULL DEFAULT 'default',
            "reference_id" TEXT NOT NULL REFERENCES "user"("id") ON DELETE CASCADE,
            "refill_interval" INTEGER,
            "refill_amount" INTEGER,
            "last_refill_at" TEXT,
            "enabled"     INTEGER,
            "rate_limit_enabled" INTEGER,
            "rate_limit_time_window" INTEGER,
            "rate_limit_max" INTEGER,
            "request_count" INTEGER,
            "remaining"   INTEGER,
            "last_request" TEXT,
            "expires_at"  TEXT,
            "created_at"  TEXT NOT NULL,
            "updated_at"  TEXT NOT NULL,
            "permissions" TEXT,
            "metadata"    TEXT
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create apikey table");

    // ── two_factor ────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "two_factor" (
            "id"          TEXT PRIMARY KEY,
            "secret"      TEXT NOT NULL,
            "backup_codes" TEXT NOT NULL,
            "user_id"     TEXT NOT NULL REFERENCES "user"("id") ON DELETE CASCADE,
            "verified"    INTEGER NOT NULL DEFAULT 1,
            "failed_verification_count" INTEGER NOT NULL DEFAULT 0,
            "locked_until" TIMESTAMP
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create two_factor table");

    // ── account ───────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "account" (
            "id"          TEXT PRIMARY KEY,
            "account_id"  TEXT NOT NULL,
            "provider_id" TEXT NOT NULL,
            "user_id"     TEXT NOT NULL REFERENCES "user"("id") ON DELETE CASCADE,
            "access_token" TEXT,
            "refresh_token" TEXT,
            "id_token"    TEXT,
            "access_token_expires_at" TEXT,
            "refresh_token_expires_at" TEXT,
            "scope"       TEXT,
            "password"    TEXT,
            "is2FAEnabled" INTEGER NOT NULL DEFAULT 0,
            "created_at"  TEXT NOT NULL,
            "updated_at"  TEXT NOT NULL,
            "resetPasswordToken" TEXT,
            "resetPasswordExpiresAt" TEXT,
            "confirmationToken" TEXT,
            "confirmationExpiresAt" TEXT
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create account table");

    // ── web_server_settings ───────────────────────────────────────────
    // Queried by every auth entry point (reject_enforced_sso) — must exist
    // or login/register 500. Mirrors entity `web_server_settings` exactly.
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "web_server_settings" (
            "id"          TEXT PRIMARY KEY,
            "server_ip"   TEXT,
            "certificate_type" TEXT NOT NULL DEFAULT 'none',
            "https"       INTEGER NOT NULL DEFAULT 0,
            "host"        TEXT,
            "lets_encrypt_email" TEXT,
            "ssh_private_key" TEXT,
            "enable_docker_cleanup" INTEGER NOT NULL DEFAULT 1,
            "log_cleanup_cron" TEXT DEFAULT '0 0 * * *',
            "metrics_config" TEXT,
            "whitelabeling_config" TEXT,
            "cleanup_cache_applications" INTEGER NOT NULL DEFAULT 0,
            "cleanup_cache_on_previews" INTEGER NOT NULL DEFAULT 0,
            "cleanup_cache_on_compose" INTEGER NOT NULL DEFAULT 0,
            "created_at"  TIMESTAMP,
            "updated_at"  TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
            "remoteServersOnly" INTEGER NOT NULL DEFAULT 0,
            "enforceSSO"  INTEGER NOT NULL DEFAULT 0,
            "buildsConcurrency" INTEGER NOT NULL DEFAULT 1,
            "traefik_dashboard" INTEGER NOT NULL DEFAULT 0
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create web_server_settings table");

    db
}

/// Create an in-memory SQLite database with the core schema applied.
///
/// Tables created: `user`, `session`, `apikey`, `two_factor`, `account`,
/// `organization`, `project`, `environment`, `application`, `deployment`,
/// `server`, `compose`, `schedule`, `rollback`.
pub async fn create_test_db_core() -> sea_orm::DatabaseConnection {
    let db = create_test_db_auth().await;

    // ── organization ──────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "organization" (
            "id"          TEXT PRIMARY KEY,
            "name"        TEXT NOT NULL,
            "slug"        TEXT,
            "logo"        TEXT,
            "created_at"  TEXT NOT NULL,
            "metadata"    TEXT,
            "owner_id"    TEXT NOT NULL REFERENCES "user"("id"),
            "default_role" TEXT
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create organization table");

    // ── project ───────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "project" (
            "projectId"       TEXT PRIMARY KEY,
            "name"            TEXT NOT NULL,
            "description"     TEXT,
            "created_at"      TEXT NOT NULL,
            "updatedAt"       TEXT NOT NULL DEFAULT '',
            "organization_id" TEXT NOT NULL REFERENCES "organization"("id"),
            "env"             TEXT NOT NULL DEFAULT ''
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create project table");

    // ── environment ───────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "environment" (
            "environmentId" TEXT PRIMARY KEY,
            "name"          TEXT NOT NULL,
            "description"   TEXT,
            "created_at"     TEXT NOT NULL,
            "env"           TEXT NOT NULL DEFAULT '',
            "project_id"    TEXT NOT NULL REFERENCES "project"("projectId") ON DELETE CASCADE,
            "is_default"    INTEGER NOT NULL DEFAULT 0
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create environment table");

    // ── server ────────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "server" (
            "serverId"    TEXT PRIMARY KEY,
            "name"        TEXT NOT NULL,
            "description" TEXT,
            "ip_address"  TEXT NOT NULL,
            "port"        INTEGER NOT NULL,
            "username"    TEXT NOT NULL,
            "app_name"    TEXT NOT NULL,
            "enable_docker_cleanup" INTEGER NOT NULL DEFAULT 0,
            "created_at"  TEXT NOT NULL,
            "organization_id" TEXT NOT NULL REFERENCES "organization"("id"),
            "updatedAt"   TEXT NOT NULL DEFAULT '',
            "server_status" TEXT NOT NULL DEFAULT 'active',
            "server_type" TEXT NOT NULL DEFAULT 'deploy',
            "command"     TEXT NOT NULL DEFAULT '',
            "ssh_key_id"  TEXT,
            "metrics_config" TEXT NOT NULL DEFAULT '{}',
            "buildsConcurrency" INTEGER NOT NULL DEFAULT 1
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create server table");

    // ── application ───────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "application" (
            "applicationId" TEXT PRIMARY KEY,
            "name"          TEXT NOT NULL,
            "app_name"      TEXT NOT NULL UNIQUE,
            "description"   TEXT,
            "env"           TEXT,
            "preview_env"   TEXT,
            "watch_paths"   TEXT,
            "preview_build_args" TEXT,
            "preview_build_secrets" TEXT,
            "preview_labels" TEXT,
            "preview_wildcard" TEXT,
            "preview_port"  INTEGER,
            "preview_https" INTEGER,
            "preview_path"  TEXT,
            "preview_certificate_type" TEXT NOT NULL DEFAULT 'none',
            "preview_custom_cert_resolver" TEXT,
            "preview_limit" INTEGER,
            "is_preview_deployments_active" INTEGER,
            "preview_require_collaborator_permissions" INTEGER,
            "rollback_active" INTEGER,
            "build_args"    TEXT,
            "build_secrets" TEXT,
            "memory_reservation" TEXT,
            "memory_limit"  TEXT,
            "cpu_reservation" TEXT,
            "cpu_limit"     TEXT,
            "title"         TEXT,
            "enabled"       INTEGER,
            "subtitle"      TEXT,
            "command"       TEXT,
            "args"          TEXT,
            "icon"          TEXT,
            "refresh_token" TEXT,
            "source_type"   TEXT NOT NULL DEFAULT 'github',
            "clean_cache"   INTEGER,
            "repository"    TEXT,
            "owner"         TEXT,
            "branch"        TEXT,
            "build_path"    TEXT,
            "trigger_type"  TEXT,
            "auto_deploy"   INTEGER,
            "gitlab_project_id" INTEGER,
            "gitlab_repository" TEXT,
            "gitlab_owner"  TEXT,
            "gitlab_branch" TEXT,
            "gitlab_build_path" TEXT,
            "gitlab_path_namespace" TEXT,
            "gitea_repository" TEXT,
            "gitea_owner"   TEXT,
            "gitea_branch"  TEXT,
            "gitea_build_path" TEXT,
            "bitbucket_repository" TEXT,
            "bitbucket_repository_slug" TEXT,
            "bitbucket_owner" TEXT,
            "bitbucket_branch" TEXT,
            "bitbucket_build_path" TEXT,
            "username"      TEXT,
            "password"      TEXT,
            "docker_image"  TEXT,
            "registry_url"  TEXT,
            "custom_git_url" TEXT,
            "custom_git_branch" TEXT,
            "custom_git_build_path" TEXT,
            "custom_git_ssh_key_id" TEXT,
            "enable_submodules" INTEGER NOT NULL DEFAULT 0,
            "dockerfile"    TEXT,
            "docker_context_path" TEXT,
            "docker_build_stage" TEXT,
            "drop_build_path" TEXT,
            "health_check_swarm" TEXT,
            "restart_policy_swarm" TEXT,
            "placement_swarm" TEXT,
            "update_config_swarm" TEXT,
            "rollback_config_swarm" TEXT,
            "mode_swarm"    TEXT,
            "labels_swarm"  TEXT,
            "network_swarm" TEXT,
            "stop_grace_period_swarm" INTEGER,
            "endpoint_spec_swarm" TEXT,
            "ulimits_swarm" TEXT,
            "replicas"      INTEGER NOT NULL DEFAULT 1,
            "application_status" TEXT NOT NULL DEFAULT 'idle',
            "build_type"    TEXT NOT NULL DEFAULT 'nixpacks',
            "railpack_version" TEXT,
            "heroku_version" TEXT,
            "publish_directory" TEXT,
            "is_static_spa" INTEGER,
            "create_env_file" INTEGER NOT NULL DEFAULT 0,
            "created_at"    TEXT NOT NULL,
            "updatedAt"     TEXT NOT NULL DEFAULT '',
            "registryId"    TEXT,
            "rollbackRegistryId" TEXT,
            "environmentId" TEXT NOT NULL REFERENCES "environment"("environmentId"),
            "githubId"      TEXT,
            "gitlabId"      TEXT,
            "giteaId"       TEXT,
            "bitbucketId"   TEXT,
            "serverId"      TEXT,
            "buildServerId" TEXT,
            "buildRegistryId" TEXT,
            "networkIds"    TEXT,
            "detachDokployNetwork" INTEGER NOT NULL DEFAULT 0
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create application table");

    // ── compose ───────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "compose" (
            "composeId" TEXT PRIMARY KEY,
            "name"      TEXT NOT NULL,
            "app_name"   TEXT NOT NULL UNIQUE,
            "description" TEXT,
            "env"       TEXT,
            "compose_file" TEXT NOT NULL,
            "refresh_token" TEXT,
            "source_type" TEXT NOT NULL DEFAULT 'github',
            "compose_type" TEXT NOT NULL DEFAULT 'docker-compose',
            "repository" TEXT,
            "owner"     TEXT,
            "branch"    TEXT,
            "auto_deploy" INTEGER,
            "gitlab_project_id" INTEGER,
            "gitlab_repository" TEXT,
            "gitlab_owner" TEXT,
            "gitlab_branch" TEXT,
            "gitlab_path_namespace" TEXT,
            "bitbucket_repository" TEXT,
            "bitbucket_repository_slug" TEXT,
            "bitbucket_owner" TEXT,
            "bitbucket_branch" TEXT,
            "gitea_repository" TEXT,
            "gitea_owner" TEXT,
            "gitea_branch" TEXT,
            "custom_git_url" TEXT,
            "custom_git_branch" TEXT,
            "custom_git_ssh_key_id" TEXT,
            "command"   TEXT NOT NULL DEFAULT '',
            "enable_submodules" INTEGER NOT NULL DEFAULT 0,
            "compose_path" TEXT NOT NULL DEFAULT '',
            "suffix"    TEXT NOT NULL DEFAULT '',
            "randomize" INTEGER NOT NULL DEFAULT 0,
            "isolated_deployment" INTEGER NOT NULL DEFAULT 0,
            "isolated_deployments_volume" INTEGER NOT NULL DEFAULT 0,
            "trigger_type" TEXT,
            "compose_status" TEXT NOT NULL DEFAULT 'idle',
            "environmentId" TEXT NOT NULL REFERENCES "environment"("environmentId"),
            "created_at" TEXT NOT NULL,
            "updatedAt"  TEXT NOT NULL DEFAULT '',
            "watch_paths" TEXT,
            "githubId"  TEXT,
            "gitlabId"  TEXT,
            "bitbucketId" TEXT,
            "giteaId"   TEXT,
            "serverId"  TEXT,
            "serviceNetworks" TEXT,
            "icon"      TEXT,
            "createEnvFile" INTEGER NOT NULL DEFAULT 1
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create compose table");

    // ── deployment ────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "deployment" (
            "deploymentId" TEXT PRIMARY KEY,
            "title"        TEXT NOT NULL,
            "description"  TEXT,
            "status"       TEXT,
            "log_path"     TEXT NOT NULL,
            "pid"          TEXT,
            "applicationId" TEXT,
            "composeId"    TEXT,
            "serverId"     TEXT,
            "is_preview_deployment" INTEGER,
            "previewDeploymentId" TEXT,
            "created_at"    TEXT NOT NULL,
            "started_at"   TEXT,
            "finished_at"  TEXT,
            "error_message" TEXT,
            "scheduleId"   TEXT,
            "backupId"     TEXT,
            "rollbackId"   TEXT,
            "volumeBackupId" TEXT,
            "buildServerId" TEXT
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create deployment table");

    // ── schedule ──────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "schedule" (
            "scheduleId" TEXT PRIMARY KEY,
            "name"      TEXT NOT NULL,
            "description" TEXT,
            "cron_expression" TEXT NOT NULL,
            "app_name"   TEXT NOT NULL DEFAULT '',
            "service_name" TEXT,
            "shell_type" TEXT NOT NULL,
            "schedule_type" TEXT NOT NULL,
            "command"   TEXT NOT NULL,
            "script"    TEXT,
            "applicationId" TEXT,
            "composeId" TEXT,
            "serverId"  TEXT,
            "organizationId" TEXT,
            "enabled"   INTEGER NOT NULL DEFAULT 1,
            "timezone"  TEXT,
            "created_at" TEXT NOT NULL,
            "updatedAt"  TEXT NOT NULL DEFAULT ''
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create schedule table");

    // ── rollback ──────────────────────────────────────────────────────
    // J-18 regression surface (run 6): mirrors the Postgres schema AFTER
    // migration m20250912_000002 — `"version"` is a plain NULLABLE integer.
    // The production migration m20250511_000011 created it via
    // `.integer().auto_increment()` (NOT NULL + nextval), which made
    // POST /rollbacks without a version fail with a NOT NULL violation.
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "rollback" (
            "rollbackId"   TEXT PRIMARY KEY,
            "deploymentId" TEXT NOT NULL,
            "version"      INTEGER,
            "image"        TEXT,
            "created_at"   TEXT NOT NULL,
            "full_context" TEXT
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create rollback table");

    db
}

/// Create an in-memory SQLite database with the infra schema applied.
///
/// Tables created: all from `create_test_db_core` plus `registry`, `ssh-key`,
/// `notification`.
pub async fn create_test_db_infra() -> sea_orm::DatabaseConnection {
    let db = create_test_db_core().await;

    // ── registry ──────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "registry" (
            "registryId"     TEXT PRIMARY KEY,
            "registry_name"  TEXT NOT NULL,
            "image_prefix"   TEXT,
            "username"       TEXT NOT NULL,
            "password"       TEXT NOT NULL,
            "registry_url"   TEXT NOT NULL,
            "created_at"     TEXT NOT NULL,
            "registry_type"  TEXT NOT NULL,
            "organization_id" TEXT NOT NULL REFERENCES "organization"("id")
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create registry table");

    // ── ssh-key ───────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "ssh_key" (
            "sshKeyId"       TEXT PRIMARY KEY,
            "private_key"    TEXT NOT NULL,
            "public_key"     TEXT NOT NULL,
            "name"           TEXT NOT NULL,
            "description"    TEXT,
            "createdAt"      TEXT NOT NULL,
            "last_used_at"   TEXT,
            "organizationId" TEXT NOT NULL REFERENCES "organization"("id")
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create ssh-key table");

    // ── notification ──────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "notification" (
            "notificationId" TEXT PRIMARY KEY,
            "name"           TEXT NOT NULL,
            "app_deploy"     INTEGER NOT NULL DEFAULT 0,
            "app_build_error" INTEGER NOT NULL DEFAULT 0,
            "database_backup" INTEGER NOT NULL DEFAULT 0,
            "volume_backup"  INTEGER NOT NULL DEFAULT 0,
            "dokploy_restart" INTEGER NOT NULL DEFAULT 0,
            "dokploy_backup" INTEGER NOT NULL DEFAULT 0,
            "docker_cleanup" INTEGER NOT NULL DEFAULT 0,
            "server_threshold" INTEGER NOT NULL DEFAULT 0,
            "notification_type" TEXT NOT NULL,
            "created_at"     TEXT NOT NULL,
            "updatedAt"      TEXT NOT NULL DEFAULT '',
            "slackId"        TEXT,
            "telegramId"     TEXT,
            "discordId"      TEXT,
            "emailId"        TEXT,
            "resendId"       TEXT,
            "gotifyId"       TEXT,
            "ntfyId"         TEXT,
            "mattermostId"   TEXT,
            "customId"       TEXT,
            "larkId"         TEXT,
            "pushoverId"     TEXT,
            "teamsId"        TEXT,
            "organizationId" TEXT NOT NULL REFERENCES "organization"("id")
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create notification table");

    // ── domain ──────────────────────────────────────────────────────
    db.execute(Statement::from_string::<&str>(
        DatabaseBackend::Sqlite,
        r#"
        CREATE TABLE IF NOT EXISTS "domain" (
            "domainId"              TEXT PRIMARY KEY,
            "host"                  TEXT NOT NULL,
            "https"                 INTEGER NOT NULL DEFAULT 0,
            "port"                  INTEGER DEFAULT 3000,
            "custom_entrypoint"     TEXT,
            "path"                  TEXT DEFAULT '/',
            "service_name"          TEXT,
            "domain_type"           TEXT DEFAULT 'application',
            "unique_config_key"     INTEGER,
            "created_at"            TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            "composeId"             TEXT,
            "custom_cert_resolver"  TEXT,
            "applicationId"         TEXT,
            "previewDeploymentId"   TEXT,
            "certificate_type"      TEXT NOT NULL DEFAULT 'none',
            "internal_path"         TEXT DEFAULT '/',
            "strip_path"            INTEGER NOT NULL DEFAULT 0,
            "middlewares"           TEXT DEFAULT '[]',
            "enabled"               INTEGER NOT NULL DEFAULT 1,
            "forwardAuthEnabled"    INTEGER NOT NULL DEFAULT 0
        )
        "#
        .into(),
    ))
    .await
    .expect("failed to create domain table");

    db
}
