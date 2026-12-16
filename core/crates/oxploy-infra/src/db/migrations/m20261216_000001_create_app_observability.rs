//! Application observability tables (P23, APM-001 to APM-017).
//!
//! Postgres-first storage (O-7, D-09): settings and ingest keys per
//! project, OTLP spans/metrics/logs, Sentry error groups and events,
//! web-analytics events, masked session replays, uptime monitors and
//! checks, cron monitors, alarms, status pages and incidents, revenue
//! events, proxy request lines and saved dashboards. Retention and ingest
//! budgets are enforced by the writers and by `oxploy_jobs::observability`;
//! unique keys make a replayed revenue or error event a no-op rather than
//! a double count. Raw visitor addresses are never a column here: only
//! `ip_hash` digests, and those only where hashing is still on.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP: &[&str] = &[
    "CREATE TABLE obs_settings (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        organization_id TEXT NOT NULL,
        enabled BOOLEAN NOT NULL DEFAULT false,
        otel_enabled BOOLEAN NOT NULL DEFAULT false,
        analytics_enabled BOOLEAN NOT NULL DEFAULT false,
        error_tracking_enabled BOOLEAN NOT NULL DEFAULT false,
        replay_enabled BOOLEAN NOT NULL DEFAULT false,
        revenue_enabled BOOLEAN NOT NULL DEFAULT false,
        log_search_enabled BOOLEAN NOT NULL DEFAULT false,
        ingest_key_hash TEXT NOT NULL,
        revenue_secret_hash TEXT,
        revenue_provider TEXT NOT NULL DEFAULT 'stripe',
        monthly_budget_bytes BIGINT NOT NULL DEFAULT 104857600,
        ingest_bytes_month BIGINT NOT NULL DEFAULT 0,
        dropped_events BIGINT NOT NULL DEFAULT 0,
        retention_days INTEGER NOT NULL DEFAULT 30,
        replay_retention_days INTEGER NOT NULL DEFAULT 7,
        mask_replay BOOLEAN NOT NULL DEFAULT true,
        hash_ips BOOLEAN NOT NULL DEFAULT true,
        filter_bots BOOLEAN NOT NULL DEFAULT true,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE UNIQUE INDEX ux_obs_settings_project ON obs_settings (project_id)",
    "CREATE TABLE otel_span (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL,
        trace_id TEXT NOT NULL, span_id TEXT NOT NULL, parent_span_id TEXT,
        name TEXT NOT NULL, kind INTEGER NOT NULL DEFAULT 0, service_name TEXT,
        start_unix_nano BIGINT NOT NULL DEFAULT 0, end_unix_nano BIGINT NOT NULL DEFAULT 0,
        duration_ns BIGINT NOT NULL DEFAULT 0, status_code INTEGER NOT NULL DEFAULT 0,
        is_genai BOOLEAN NOT NULL DEFAULT false,
        attributes JSONB NOT NULL DEFAULT '{}'::jsonb,
        ingested_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_otel_span_trace ON otel_span (settings_id, trace_id)",
    "CREATE INDEX ix_otel_span_project_time ON otel_span (project_id, ingested_at)",
    "CREATE TABLE otel_metric (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL,
        name TEXT NOT NULL, unit TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL DEFAULT 'gauge',
        service_name TEXT, timestamp_unix_nano BIGINT NOT NULL DEFAULT 0,
        value DOUBLE PRECISION NOT NULL DEFAULT 0, count BIGINT,
        attributes JSONB NOT NULL DEFAULT '{}'::jsonb,
        ingested_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_otel_metric_name ON otel_metric (settings_id, name, ingested_at)",
    "CREATE TABLE otel_log (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL,
        timestamp_unix_nano BIGINT NOT NULL DEFAULT 0,
        severity_number INTEGER NOT NULL DEFAULT 0, severity_text TEXT NOT NULL DEFAULT '',
        body TEXT NOT NULL, service_name TEXT, trace_id TEXT, span_id TEXT,
        attributes JSONB NOT NULL DEFAULT '{}'::jsonb,
        ingested_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_otel_log_project_time ON otel_log (project_id, ingested_at)",
    "CREATE TABLE error_group (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, fingerprint TEXT NOT NULL,
        title TEXT NOT NULL, culprit TEXT NOT NULL DEFAULT '', level TEXT NOT NULL DEFAULT 'error',
        exception_type TEXT NOT NULL DEFAULT '', count BIGINT NOT NULL DEFAULT 0,
        first_seen TIMESTAMPTZ NOT NULL DEFAULT now(), last_seen TIMESTAMPTZ NOT NULL DEFAULT now(),
        status TEXT NOT NULL DEFAULT 'unresolved', sample_event_id TEXT,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (settings_id, fingerprint)
    )",
    "CREATE TABLE error_event (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL,
        group_id TEXT REFERENCES error_group(id) ON DELETE SET NULL,
        sentry_event_id TEXT NOT NULL, level TEXT NOT NULL DEFAULT 'error',
        platform TEXT NOT NULL DEFAULT '', title TEXT NOT NULL, culprit TEXT NOT NULL DEFAULT '',
        exception_type TEXT, exception_value TEXT, message TEXT,
        stacktrace JSONB NOT NULL DEFAULT '{}'::jsonb, tags JSONB NOT NULL DEFAULT '{}'::jsonb,
        received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (settings_id, sentry_event_id)
    )",
    "CREATE TABLE error_alert_rule (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, name TEXT NOT NULL, group_id TEXT,
        threshold_count BIGINT NOT NULL DEFAULT 1, window_secs BIGINT NOT NULL DEFAULT 3600,
        throttle_secs BIGINT NOT NULL DEFAULT 3600, enabled BOOLEAN NOT NULL DEFAULT true,
        last_fired_at TIMESTAMPTZ, created_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE TABLE analytics_event (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, kind TEXT NOT NULL,
        visitor_hash TEXT NOT NULL, session_hash TEXT, ip_hash TEXT,
        page_path TEXT, page_url TEXT, referrer_host TEXT, source TEXT NOT NULL DEFAULT 'direct',
        medium TEXT, campaign TEXT, event_name TEXT,
        browser TEXT NOT NULL DEFAULT '', os TEXT NOT NULL DEFAULT '', device TEXT NOT NULL DEFAULT '',
        is_bot BOOLEAN NOT NULL DEFAULT false,
        metrics JSONB NOT NULL DEFAULT '{}'::jsonb, properties JSONB NOT NULL DEFAULT '{}'::jsonb,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_analytics_project_time ON analytics_event (project_id, created_at)",
    "CREATE TABLE session_replay (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, session_key TEXT NOT NULL, visitor_hash TEXT,
        events JSONB NOT NULL DEFAULT '[]'::jsonb, event_count INTEGER NOT NULL DEFAULT 0,
        size_bytes BIGINT NOT NULL DEFAULT 0, started_at TIMESTAMPTZ,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_replay_project_time ON session_replay (project_id, created_at)",
    "CREATE TABLE uptime_monitor (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, name TEXT NOT NULL, url TEXT NOT NULL,
        method TEXT NOT NULL DEFAULT 'GET', expected_status INTEGER NOT NULL DEFAULT 200,
        interval_secs INTEGER NOT NULL DEFAULT 60, timeout_secs INTEGER NOT NULL DEFAULT 10,
        enabled BOOLEAN NOT NULL DEFAULT true, last_status TEXT, last_checked_at TIMESTAMPTZ,
        last_status_code INTEGER, last_latency_ms INTEGER, consecutive_failures INTEGER NOT NULL DEFAULT 0,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE TABLE uptime_check (
        id TEXT PRIMARY KEY,
        monitor_id TEXT NOT NULL REFERENCES uptime_monitor(id) ON DELETE CASCADE,
        settings_id TEXT NOT NULL, project_id TEXT NOT NULL,
        ok BOOLEAN NOT NULL, status_code INTEGER, latency_ms INTEGER NOT NULL DEFAULT 0,
        error TEXT, checked_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_uptime_check_monitor_time ON uptime_check (monitor_id, checked_at)",
    "CREATE TABLE cron_monitor (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, name TEXT NOT NULL, slug TEXT NOT NULL,
        expected_interval_secs BIGINT NOT NULL DEFAULT 86400, grace_secs BIGINT NOT NULL DEFAULT 3600,
        enabled BOOLEAN NOT NULL DEFAULT true, last_checkin_at TIMESTAMPTZ,
        last_status TEXT NOT NULL DEFAULT 'never',
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (settings_id, slug)
    )",
    "CREATE TABLE alarm (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, kind TEXT NOT NULL, source_id TEXT NOT NULL,
        name TEXT NOT NULL, severity TEXT NOT NULL DEFAULT 'warning', status TEXT NOT NULL DEFAULT 'firing',
        message TEXT NOT NULL DEFAULT '', fired_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        resolved_at TIMESTAMPTZ, silenced_until TIMESTAMPTZ, last_notified_at TIMESTAMPTZ,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_alarm_project_status ON alarm (project_id, status)",
    "CREATE UNIQUE INDEX ux_alarm_open_source ON alarm (settings_id, kind, source_id) WHERE status = 'firing'",
    "CREATE TABLE status_page (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, slug TEXT NOT NULL UNIQUE, title TEXT NOT NULL,
        description TEXT, domain TEXT, published BOOLEAN NOT NULL DEFAULT false,
        monitor_ids JSONB NOT NULL DEFAULT '[]'::jsonb,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE TABLE status_incident (
        id TEXT PRIMARY KEY,
        page_id TEXT NOT NULL REFERENCES status_page(id) ON DELETE CASCADE,
        settings_id TEXT NOT NULL, project_id TEXT NOT NULL,
        title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '', status TEXT NOT NULL DEFAULT 'investigating',
        updates JSONB NOT NULL DEFAULT '[]'::jsonb,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        resolved_at TIMESTAMPTZ
    )",
    "CREATE TABLE revenue_event (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, provider TEXT NOT NULL, provider_event_id TEXT NOT NULL,
        kind TEXT NOT NULL DEFAULT 'payment', amount_cents BIGINT NOT NULL DEFAULT 0,
        currency TEXT NOT NULL DEFAULT 'usd', customer_ref TEXT,
        occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(), received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        payload JSONB NOT NULL DEFAULT '{}'::jsonb,
        UNIQUE (settings_id, provider, provider_event_id)
    )",
    "CREATE TABLE obs_request_log (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, server_id TEXT, service_name TEXT,
        method TEXT NOT NULL, route TEXT NOT NULL, path TEXT NOT NULL,
        status_code INTEGER NOT NULL DEFAULT 0, latency_ms INTEGER NOT NULL DEFAULT 0,
        ip_hash TEXT, request_at TIMESTAMPTZ, created_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_request_log_project_time ON obs_request_log (project_id, created_at)",
    "CREATE TABLE obs_dashboard (
        id TEXT PRIMARY KEY,
        settings_id TEXT NOT NULL REFERENCES obs_settings(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL, name TEXT NOT NULL,
        definition JSONB NOT NULL DEFAULT '{}'::jsonb,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
];

const DOWN: &[&str] = &[
    "DROP TABLE IF EXISTS obs_dashboard",
    "DROP TABLE IF EXISTS obs_request_log",
    "DROP TABLE IF EXISTS revenue_event",
    "DROP TABLE IF EXISTS status_incident",
    "DROP TABLE IF EXISTS status_page",
    "DROP TABLE IF EXISTS alarm",
    "DROP TABLE IF EXISTS cron_monitor",
    "DROP TABLE IF EXISTS uptime_check",
    "DROP TABLE IF EXISTS uptime_monitor",
    "DROP TABLE IF EXISTS session_replay",
    "DROP TABLE IF EXISTS analytics_event",
    "DROP TABLE IF EXISTS error_alert_rule",
    "DROP TABLE IF EXISTS error_event",
    "DROP TABLE IF EXISTS error_group",
    "DROP TABLE IF EXISTS otel_log",
    "DROP TABLE IF EXISTS otel_metric",
    "DROP TABLE IF EXISTS otel_span",
    "DROP TABLE IF EXISTS obs_settings",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for sql in UP {
            manager.get_connection().execute_unprepared(sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for sql in DOWN {
            manager.get_connection().execute_unprepared(sql).await?;
        }
        Ok(())
    }
}
