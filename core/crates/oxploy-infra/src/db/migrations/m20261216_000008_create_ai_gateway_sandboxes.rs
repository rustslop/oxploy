//! AI gateway, assistant, agents, and sandboxes (P26, AIX-001..AIX-009).
//!
//! Per-project AI gateway providers/keys/usage, assistant pending actions,
//! agent workflows/runs/MCP servers/memory, and sandboxes + preview tokens.
//! Provider secrets and gateway keys are stored only as encrypted/hash values.
//! Sandboxes are opt-in by node/host configuration (not enabled by this table).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP: &[&str] = &[
    "CREATE TABLE ai_gateway_provider (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        organization_id TEXT NOT NULL,
        name TEXT NOT NULL,
        kind TEXT NOT NULL DEFAULT 'openai_compatible',
        api_base_url TEXT NOT NULL,
        api_key_encrypted TEXT NOT NULL,
        default_model TEXT NOT NULL DEFAULT '',
        is_enabled BOOLEAN NOT NULL DEFAULT true,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_ai_gateway_provider_project ON ai_gateway_provider (project_id)",
    "CREATE TABLE ai_gateway_key (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        organization_id TEXT NOT NULL,
        name TEXT NOT NULL,
        key_hash TEXT NOT NULL UNIQUE,
        key_prefix TEXT NOT NULL,
        budget_cents BIGINT NOT NULL DEFAULT 0,
        spent_cents BIGINT NOT NULL DEFAULT 0,
        rate_limit_per_minute INTEGER NOT NULL DEFAULT 60,
        prompt_logging BOOLEAN NOT NULL DEFAULT false,
        is_enabled BOOLEAN NOT NULL DEFAULT true,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_ai_gateway_key_project ON ai_gateway_key (project_id)",
    "CREATE TABLE ai_gateway_usage (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL,
        key_id TEXT NOT NULL REFERENCES ai_gateway_key(id) ON DELETE CASCADE,
        provider_id TEXT,
        model TEXT NOT NULL DEFAULT '',
        endpoint TEXT NOT NULL,
        prompt_tokens BIGINT NOT NULL DEFAULT 0,
        completion_tokens BIGINT NOT NULL DEFAULT 0,
        total_tokens BIGINT NOT NULL DEFAULT 0,
        cost_cents BIGINT NOT NULL DEFAULT 0,
        status_code INTEGER NOT NULL DEFAULT 200,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_ai_gateway_usage_key_time ON ai_gateway_usage (key_id, created_at)",
    "CREATE INDEX ix_ai_gateway_usage_project_time ON ai_gateway_usage (project_id, created_at)",
    "CREATE TABLE ai_pending_action (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        requested_by TEXT NOT NULL,
        kind TEXT NOT NULL,
        payload_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        status TEXT NOT NULL DEFAULT 'pending',
        result_json JSONB,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        decided_at TIMESTAMPTZ,
        decided_by TEXT
    )",
    "CREATE INDEX ix_ai_pending_action_project ON ai_pending_action (project_id, status)",
    "CREATE TABLE ai_skill (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        name TEXT NOT NULL,
        content TEXT NOT NULL,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (project_id, name)
    )",
    "CREATE TABLE ai_agent_workflow (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        name TEXT NOT NULL,
        trigger_kind TEXT NOT NULL DEFAULT 'manual',
        trigger_config_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        tool_allowlist_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        budget_cents BIGINT NOT NULL DEFAULT 100,
        memory_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        is_enabled BOOLEAN NOT NULL DEFAULT true,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_ai_agent_workflow_project ON ai_agent_workflow (project_id)",
    "CREATE TABLE ai_agent_run (
        id TEXT PRIMARY KEY,
        workflow_id TEXT NOT NULL REFERENCES ai_agent_workflow(id) ON DELETE CASCADE,
        project_id TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'pending',
        trigger_event_json JSONB NOT NULL DEFAULT '{}'::jsonb,
        transcript_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        pr_url TEXT,
        error TEXT,
        spent_cents BIGINT NOT NULL DEFAULT 0,
        budget_cents BIGINT NOT NULL DEFAULT 100,
        started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        finished_at TIMESTAMPTZ
    )",
    "CREATE INDEX ix_ai_agent_run_workflow ON ai_agent_run (workflow_id, started_at)",
    "CREATE TABLE ai_mcp_server (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        name TEXT NOT NULL,
        url TEXT NOT NULL,
        allowlist_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        is_enabled BOOLEAN NOT NULL DEFAULT true,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        UNIQUE (project_id, name)
    )",
    "CREATE TABLE sandbox (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES project(\"projectId\") ON DELETE CASCADE,
        provider TEXT NOT NULL DEFAULT 'docker',
        status TEXT NOT NULL DEFAULT 'pending',
        image TEXT NOT NULL,
        container_id TEXT,
        egress_allowlist_json JSONB NOT NULL DEFAULT '[]'::jsonb,
        cpu_limit_millicores INTEGER NOT NULL DEFAULT 500,
        memory_mb INTEGER NOT NULL DEFAULT 512,
        timeout_seconds INTEGER NOT NULL DEFAULT 300,
        node_id TEXT,
        preview_enabled BOOLEAN NOT NULL DEFAULT false,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        expires_at TIMESTAMPTZ
    )",
    "CREATE INDEX ix_sandbox_project ON sandbox (project_id, status)",
    "CREATE TABLE sandbox_preview (
        id TEXT PRIMARY KEY,
        sandbox_id TEXT NOT NULL REFERENCES sandbox(id) ON DELETE CASCADE,
        port INTEGER NOT NULL,
        token_hash TEXT NOT NULL,
        enabled BOOLEAN NOT NULL DEFAULT false,
        created_at TIMESTAMPTZ NOT NULL DEFAULT now()
    )",
    "CREATE INDEX ix_sandbox_preview_sandbox ON sandbox_preview (sandbox_id)",
];

const DOWN: &[&str] = &[
    "DROP TABLE IF EXISTS sandbox_preview",
    "DROP TABLE IF EXISTS sandbox",
    "DROP TABLE IF EXISTS ai_mcp_server",
    "DROP TABLE IF EXISTS ai_agent_run",
    "DROP TABLE IF EXISTS ai_agent_workflow",
    "DROP TABLE IF EXISTS ai_skill",
    "DROP TABLE IF EXISTS ai_pending_action",
    "DROP TABLE IF EXISTS ai_gateway_usage",
    "DROP TABLE IF EXISTS ai_gateway_key",
    "DROP TABLE IF EXISTS ai_gateway_provider",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for stmt in UP {
            manager.get_connection().execute_unprepared(stmt).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for stmt in DOWN {
            manager.get_connection().execute_unprepared(stmt).await?;
        }
        Ok(())
    }
}
