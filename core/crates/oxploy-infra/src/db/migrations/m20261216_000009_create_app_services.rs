//! Application services (P24): per-project email/KV/blob/flag tables.
//!
//! One settings row per project holds the service token hash and the
//! per-feature config. KV entries and blob metadata are namespaced by
//! project. Feature flags are per project+environment. Email messages and
//! their delivery/tracking events are stored for audit and bounce handling.
//! Tracking is off by default (privacy rule of the plan). No raw secret is
//! stored here: provider passwords, SES keys, DKIM private keys and S3
//! secrets are kept encrypted by the caller.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP: &[&str] = &[
    "CREATE TABLE app_service_settings (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        organization_id TEXT NOT NULL,
        enabled BOOLEAN NOT NULL DEFAULT false,
        service_token_hash TEXT NOT NULL,
        -- KV (SVC-003): backed by a managed Redis-family database (P07).
        kv_enabled BOOLEAN NOT NULL DEFAULT false,
        kv_database_id TEXT,
        kv_quota_bytes BIGINT NOT NULL DEFAULT 67108864,
        kv_used_bytes BIGINT NOT NULL DEFAULT 0,
        -- Blob (SVC-004): S3-compatible storage.
        blob_enabled BOOLEAN NOT NULL DEFAULT false,
        blob_endpoint TEXT NOT NULL DEFAULT '',
        blob_bucket TEXT NOT NULL DEFAULT '',
        blob_region TEXT NOT NULL DEFAULT '',
        blob_access_key_id TEXT NOT NULL DEFAULT '',
        blob_secret_key_encrypted TEXT NOT NULL DEFAULT '',
        blob_prefix TEXT NOT NULL DEFAULT '',
        blob_quota_bytes BIGINT NOT NULL DEFAULT 268435456,
        blob_used_bytes BIGINT NOT NULL DEFAULT 0,
        -- Email (SVC-001/002).
        email_enabled BOOLEAN NOT NULL DEFAULT false,
        email_provider TEXT NOT NULL DEFAULT 'smtp',
        smtp_host TEXT NOT NULL DEFAULT '',
        smtp_port INTEGER NOT NULL DEFAULT 587,
        smtp_username TEXT NOT NULL DEFAULT '',
        smtp_password_encrypted TEXT NOT NULL DEFAULT '',
        smtp_use_tls BOOLEAN NOT NULL DEFAULT true,
        ses_region TEXT NOT NULL DEFAULT '',
        ses_access_key_id TEXT NOT NULL DEFAULT '',
        ses_secret_key_encrypted TEXT NOT NULL DEFAULT '',
        from_email TEXT NOT NULL DEFAULT '',
        from_name TEXT NOT NULL DEFAULT '',
        email_domain TEXT NOT NULL DEFAULT '',
        dkim_selector TEXT NOT NULL DEFAULT '',
        dkim_private_key_encrypted TEXT NOT NULL DEFAULT '',
        dkim_public_key_b64 TEXT NOT NULL DEFAULT '',
        tracking_enabled BOOLEAN NOT NULL DEFAULT false,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE UNIQUE INDEX ux_app_service_settings_project ON app_service_settings (project_id)",
    "CREATE TABLE app_email_message (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        to_email TEXT NOT NULL,
        from_email TEXT NOT NULL,
        subject TEXT NOT NULL,
        body_html TEXT NOT NULL DEFAULT '',
        body_text TEXT NOT NULL DEFAULT '',
        status TEXT NOT NULL DEFAULT 'queued',
        provider_message_id TEXT,
        tracking_enabled BOOLEAN NOT NULL DEFAULT false,
        tracking_token TEXT NOT NULL,
        error TEXT,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_app_email_message_project ON app_email_message (project_id, created_at)",
    "CREATE UNIQUE INDEX ux_app_email_message_tracking_token ON app_email_message (tracking_token)",
    "CREATE TABLE app_email_event (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        message_id TEXT NOT NULL REFERENCES app_email_message(id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        meta JSONB NOT NULL DEFAULT '{}'::jsonb,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_app_email_event_message ON app_email_event (message_id, created_at)",
    "CREATE TABLE app_kv_entry (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        key TEXT NOT NULL,
        value TEXT NOT NULL DEFAULT '',
        expires_at TIMESTAMPTZ,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (project_id, key)
    )",
    "CREATE INDEX ix_app_kv_entry_project ON app_kv_entry (project_id)",
    "CREATE TABLE app_blob_object (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        key TEXT NOT NULL,
        content_type TEXT NOT NULL DEFAULT 'application/octet-stream',
        size_bytes BIGINT NOT NULL DEFAULT 0,
        storage_key TEXT NOT NULL,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (project_id, key)
    )",
    "CREATE INDEX ix_app_blob_object_project ON app_blob_object (project_id)",
    "CREATE TABLE app_feature_flag (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        environment TEXT NOT NULL DEFAULT 'production',
        key TEXT NOT NULL,
        kind TEXT NOT NULL DEFAULT 'boolean',
        enabled BOOLEAN NOT NULL DEFAULT false,
        percentage INTEGER NOT NULL DEFAULT 0,
        description TEXT NOT NULL DEFAULT '',
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (project_id, environment, key)
    )",
    "CREATE INDEX ix_app_feature_flag_project_env ON app_feature_flag (project_id, environment)",
];

const DOWN: &[&str] = &[
    "DROP TABLE IF EXISTS app_feature_flag",
    "DROP TABLE IF EXISTS app_blob_object",
    "DROP TABLE IF EXISTS app_kv_entry",
    "DROP TABLE IF EXISTS app_email_event",
    "DROP TABLE IF EXISTS app_email_message",
    "DROP TABLE IF EXISTS app_service_settings",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for stmt in UP {
            db.execute_unprepared(stmt).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for stmt in DOWN {
            db.execute_unprepared(stmt).await?;
        }
        Ok(())
    }
}
