//! AI gateway, assistant, agents, and sandboxes DB services (P26).

use crate::db::entities::{
    ai_agent_run, ai_agent_workflow, ai_gateway_key, ai_gateway_provider, ai_gateway_usage,
    ai_mcp_server, ai_pending_action, ai_skill, sandbox, sandbox_preview,
};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder,
};
use uuid::Uuid;

fn now() -> time::OffsetDateTime {
    time::OffsetDateTime::now_utc()
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4())
}

/// Hash secret.
pub fn hash_secret(value: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(value.as_bytes());
    hex::encode(digest)
}

/// Make gateway key.
pub fn make_gateway_key() -> (String, String, String) {
    let raw = format!("oxk_{}", Uuid::new_v4().simple());
    let prefix = raw.chars().take(12).collect::<String>();
    let hash = hash_secret(&raw);
    (raw, prefix, hash)
}

// --- Providers ---

/// Create provider.
#[allow(clippy::too_many_arguments)]
pub async fn create_provider(
    db: &DatabaseConnection,
    project_id: String,
    organization_id: String,
    name: String,
    kind: String,
    api_base_url: String,
    api_key_encrypted: String,
    default_model: String,
) -> Result<ai_gateway_provider::Model, DbErr> {
    let now = now();
    let m = ai_gateway_provider::ActiveModel {
        id: Set(new_id("aigp")),
        project_id: Set(project_id),
        organization_id: Set(organization_id),
        name: Set(name),
        kind: Set(kind),
        api_base_url: Set(api_base_url),
        api_key_encrypted: Set(api_key_encrypted),
        default_model: Set(default_model),
        is_enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
    };
    m.insert(db).await
}

/// List providers.
pub async fn list_providers(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<ai_gateway_provider::Model>, DbErr> {
    ai_gateway_provider::Entity::find()
        .filter(ai_gateway_provider::Column::ProjectId.eq(project_id))
        .order_by_desc(ai_gateway_provider::Column::CreatedAt)
        .all(db)
        .await
}

/// Find provider.
pub async fn find_provider(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<ai_gateway_provider::Model>, DbErr> {
    ai_gateway_provider::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Delete provider.
pub async fn delete_provider(db: &DatabaseConnection, id: &str) -> Result<bool, DbErr> {
    let res = ai_gateway_provider::Entity::delete_by_id(id.to_owned()).exec(db).await?;
    Ok(res.rows_affected > 0)
}

// --- Keys ---

/// Create key.
#[allow(clippy::too_many_arguments)]
pub async fn create_key(
    db: &DatabaseConnection,
    project_id: String,
    organization_id: String,
    name: String,
    budget_cents: i64,
    rate_limit_per_minute: i32,
    prompt_logging: bool,
) -> Result<(ai_gateway_key::Model, String), DbErr> {
    let (raw, prefix, hash) = make_gateway_key();
    let now = now();
    let m = ai_gateway_key::ActiveModel {
        id: Set(new_id("aigk")),
        project_id: Set(project_id),
        organization_id: Set(organization_id),
        name: Set(name),
        key_hash: Set(hash),
        key_prefix: Set(prefix),
        budget_cents: Set(budget_cents),
        spent_cents: Set(0),
        rate_limit_per_minute: Set(rate_limit_per_minute),
        prompt_logging: Set(prompt_logging),
        is_enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
    };
    let model = m.insert(db).await?;
    Ok((model, raw))
}

/// List keys.
pub async fn list_keys(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<ai_gateway_key::Model>, DbErr> {
    ai_gateway_key::Entity::find()
        .filter(ai_gateway_key::Column::ProjectId.eq(project_id))
        .order_by_desc(ai_gateway_key::Column::CreatedAt)
        .all(db)
        .await
}

/// Find key by hash.
pub async fn find_key_by_hash(
    db: &DatabaseConnection,
    hash: &str,
) -> Result<Option<ai_gateway_key::Model>, DbErr> {
    ai_gateway_key::Entity::find().filter(ai_gateway_key::Column::KeyHash.eq(hash)).one(db).await
}

/// Find key.
pub async fn find_key(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<ai_gateway_key::Model>, DbErr> {
    ai_gateway_key::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Delete key.
pub async fn delete_key(db: &DatabaseConnection, id: &str) -> Result<bool, DbErr> {
    let res = ai_gateway_key::Entity::delete_by_id(id.to_owned()).exec(db).await?;
    Ok(res.rows_affected > 0)
}

/// Record usage.
#[allow(clippy::too_many_arguments)]
pub async fn record_usage(
    db: &DatabaseConnection,
    project_id: String,
    key_id: String,
    provider_id: Option<String>,
    model: String,
    endpoint: String,
    prompt_tokens: i64,
    completion_tokens: i64,
    total_tokens: i64,
    cost_cents: i64,
    status_code: i32,
) -> Result<ai_gateway_usage::Model, DbErr> {
    let m = ai_gateway_usage::ActiveModel {
        id: Set(new_id("aigu")),
        project_id: Set(project_id),
        key_id: Set(key_id.clone()),
        provider_id: Set(provider_id),
        model: Set(model),
        endpoint: Set(endpoint),
        prompt_tokens: Set(prompt_tokens),
        completion_tokens: Set(completion_tokens),
        total_tokens: Set(total_tokens),
        cost_cents: Set(cost_cents),
        status_code: Set(status_code),
        created_at: Set(now()),
    };
    let usage = m.insert(db).await?;
    // increment spent_cents
    if let Some(key) = ai_gateway_key::Entity::find_by_id(key_id).one(db).await? {
        let mut active: ai_gateway_key::ActiveModel = key.clone().into();
        active.spent_cents = Set(key.spent_cents + cost_cents);
        active.updated_at = Set(now());
        let _ = active.update(db).await?;
    }
    Ok(usage)
}

/// Usage for key.
pub async fn usage_for_key(
    db: &DatabaseConnection,
    key_id: &str,
) -> Result<Vec<ai_gateway_usage::Model>, DbErr> {
    ai_gateway_usage::Entity::find()
        .filter(ai_gateway_usage::Column::KeyId.eq(key_id))
        .order_by_desc(ai_gateway_usage::Column::CreatedAt)
        .all(db)
        .await
}

/// Usage totals for key.
pub async fn usage_totals_for_key(
    db: &DatabaseConnection,
    key_id: &str,
) -> Result<(i64, i64), DbErr> {
    let items = usage_for_key(db, key_id).await?;
    let tokens = items.iter().map(|i| i.total_tokens).sum();
    let cost = items.iter().map(|i| i.cost_cents).sum();
    Ok((tokens, cost))
}

// --- Pending actions (assistant) ---

/// Create pending action.
pub async fn create_pending_action(
    db: &DatabaseConnection,
    project_id: String,
    requested_by: String,
    kind: String,
    payload_json: serde_json::Value,
) -> Result<ai_pending_action::Model, DbErr> {
    let m = ai_pending_action::ActiveModel {
        id: Set(new_id("aipa")),
        project_id: Set(project_id),
        requested_by: Set(requested_by),
        kind: Set(kind),
        payload_json: Set(payload_json),
        status: Set("pending".to_owned()),
        result_json: Set(None),
        created_at: Set(now()),
        decided_at: Set(None),
        decided_by: Set(None),
    };
    m.insert(db).await
}

/// List pending actions.
pub async fn list_pending_actions(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<ai_pending_action::Model>, DbErr> {
    ai_pending_action::Entity::find()
        .filter(ai_pending_action::Column::ProjectId.eq(project_id))
        .order_by_desc(ai_pending_action::Column::CreatedAt)
        .all(db)
        .await
}

/// Find pending action.
pub async fn find_pending_action(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<ai_pending_action::Model>, DbErr> {
    ai_pending_action::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Decide pending action.
pub async fn decide_pending_action(
    db: &DatabaseConnection,
    id: &str,
    status: &str,
    decided_by: &str,
    result_json: Option<serde_json::Value>,
) -> Result<Option<ai_pending_action::Model>, DbErr> {
    let Some(existing) = find_pending_action(db, id).await? else {
        return Ok(None);
    };
    let mut active: ai_pending_action::ActiveModel = existing.into();
    active.status = Set(status.to_owned());
    active.decided_by = Set(Some(decided_by.to_owned()));
    active.decided_at = Set(Some(now()));
    active.result_json = Set(result_json);
    Ok(Some(active.update(db).await?))
}

// --- Skills ---

/// Upsert skill.
pub async fn upsert_skill(
    db: &DatabaseConnection,
    project_id: String,
    name: String,
    content: String,
) -> Result<ai_skill::Model, DbErr> {
    if let Some(existing) = ai_skill::Entity::find()
        .filter(ai_skill::Column::ProjectId.eq(&project_id))
        .filter(ai_skill::Column::Name.eq(&name))
        .one(db)
        .await?
    {
        let mut active: ai_skill::ActiveModel = existing.into();
        active.content = Set(content);
        active.updated_at = Set(now());
        return active.update(db).await;
    }
    let n = now();
    let m = ai_skill::ActiveModel {
        id: Set(new_id("aisk")),
        project_id: Set(project_id),
        name: Set(name),
        content: Set(content),
        created_at: Set(n),
        updated_at: Set(n),
    };
    m.insert(db).await
}

/// List skills.
pub async fn list_skills(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<ai_skill::Model>, DbErr> {
    ai_skill::Entity::find()
        .filter(ai_skill::Column::ProjectId.eq(project_id))
        .order_by_asc(ai_skill::Column::Name)
        .all(db)
        .await
}

// --- Agent workflows / runs / MCP servers ---

/// Create workflow.
pub async fn create_workflow(
    db: &DatabaseConnection,
    project_id: String,
    name: String,
    trigger_kind: String,
    trigger_config_json: serde_json::Value,
    tool_allowlist_json: serde_json::Value,
    budget_cents: i64,
) -> Result<ai_agent_workflow::Model, DbErr> {
    let n = now();
    let m = ai_agent_workflow::ActiveModel {
        id: Set(new_id("aiwf")),
        project_id: Set(project_id),
        name: Set(name),
        trigger_kind: Set(trigger_kind),
        trigger_config_json: Set(trigger_config_json),
        tool_allowlist_json: Set(tool_allowlist_json),
        budget_cents: Set(budget_cents),
        memory_json: Set(serde_json::json!({})),
        is_enabled: Set(true),
        created_at: Set(n),
        updated_at: Set(n),
    };
    m.insert(db).await
}

/// List workflows.
pub async fn list_workflows(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<ai_agent_workflow::Model>, DbErr> {
    ai_agent_workflow::Entity::find()
        .filter(ai_agent_workflow::Column::ProjectId.eq(project_id))
        .order_by_desc(ai_agent_workflow::Column::CreatedAt)
        .all(db)
        .await
}

/// Find workflow.
pub async fn find_workflow(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<ai_agent_workflow::Model>, DbErr> {
    ai_agent_workflow::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Create run.
pub async fn create_run(
    db: &DatabaseConnection,
    workflow: &ai_agent_workflow::Model,
    trigger_event_json: serde_json::Value,
) -> Result<ai_agent_run::Model, DbErr> {
    let m = ai_agent_run::ActiveModel {
        id: Set(new_id("airun")),
        workflow_id: Set(workflow.id.clone()),
        project_id: Set(workflow.project_id.clone()),
        status: Set("running".to_owned()),
        trigger_event_json: Set(trigger_event_json),
        transcript_json: Set(serde_json::json!([])),
        pr_url: Set(None),
        error: Set(None),
        spent_cents: Set(0),
        budget_cents: Set(workflow.budget_cents),
        started_at: Set(now()),
        finished_at: Set(None),
    };
    m.insert(db).await
}

/// Finish run.
pub async fn finish_run(
    db: &DatabaseConnection,
    id: &str,
    status: &str,
    transcript_json: serde_json::Value,
    pr_url: Option<String>,
    error: Option<String>,
    spent_cents: i64,
) -> Result<Option<ai_agent_run::Model>, DbErr> {
    let Some(existing) = ai_agent_run::Entity::find_by_id(id.to_owned()).one(db).await? else {
        return Ok(None);
    };
    let mut active: ai_agent_run::ActiveModel = existing.into();
    active.status = Set(status.to_owned());
    active.transcript_json = Set(transcript_json);
    active.pr_url = Set(pr_url);
    active.error = Set(error);
    active.spent_cents = Set(spent_cents);
    active.finished_at = Set(Some(now()));
    Ok(Some(active.update(db).await?))
}

/// List runs.
pub async fn list_runs(
    db: &DatabaseConnection,
    workflow_id: &str,
) -> Result<Vec<ai_agent_run::Model>, DbErr> {
    ai_agent_run::Entity::find()
        .filter(ai_agent_run::Column::WorkflowId.eq(workflow_id))
        .order_by_desc(ai_agent_run::Column::StartedAt)
        .all(db)
        .await
}

/// Find run.
pub async fn find_run(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<ai_agent_run::Model>, DbErr> {
    ai_agent_run::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Append workflow memory.
pub async fn append_workflow_memory(
    db: &DatabaseConnection,
    workflow_id: &str,
    key: &str,
    value: serde_json::Value,
) -> Result<Option<ai_agent_workflow::Model>, DbErr> {
    let Some(existing) = find_workflow(db, workflow_id).await? else {
        return Ok(None);
    };
    let mut mem = existing.memory_json.clone();
    if let Some(obj) = mem.as_object_mut() {
        obj.insert(key.to_owned(), value);
    } else {
        mem = serde_json::json!({ key: value });
    }
    let mut active: ai_agent_workflow::ActiveModel = existing.into();
    active.memory_json = Set(mem);
    active.updated_at = Set(now());
    Ok(Some(active.update(db).await?))
}

/// Create mcp server.
pub async fn create_mcp_server(
    db: &DatabaseConnection,
    project_id: String,
    name: String,
    url: String,
    allowlist_json: serde_json::Value,
) -> Result<ai_mcp_server::Model, DbErr> {
    let n = now();
    let m = ai_mcp_server::ActiveModel {
        id: Set(new_id("aimcp")),
        project_id: Set(project_id),
        name: Set(name),
        url: Set(url),
        allowlist_json: Set(allowlist_json),
        is_enabled: Set(true),
        created_at: Set(n),
        updated_at: Set(n),
    };
    m.insert(db).await
}

/// List mcp servers.
pub async fn list_mcp_servers(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<ai_mcp_server::Model>, DbErr> {
    ai_mcp_server::Entity::find()
        .filter(ai_mcp_server::Column::ProjectId.eq(project_id))
        .order_by_asc(ai_mcp_server::Column::Name)
        .all(db)
        .await
}

/// Find mcp server.
pub async fn find_mcp_server(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<ai_mcp_server::Model>, DbErr> {
    ai_mcp_server::Entity::find_by_id(id.to_owned()).one(db).await
}

// --- Sandboxes ---

/// Create sandbox.
#[allow(clippy::too_many_arguments)]
pub async fn create_sandbox(
    db: &DatabaseConnection,
    project_id: String,
    provider: String,
    image: String,
    egress_allowlist_json: serde_json::Value,
    cpu_limit_millicores: i32,
    memory_mb: i32,
    timeout_seconds: i32,
) -> Result<sandbox::Model, DbErr> {
    let n = now();
    let expires = n + time::Duration::seconds(i64::from(timeout_seconds));
    let m = sandbox::ActiveModel {
        id: Set(new_id("sbx")),
        project_id: Set(project_id),
        provider: Set(provider),
        status: Set("created".to_owned()),
        image: Set(image),
        container_id: Set(None),
        egress_allowlist_json: Set(egress_allowlist_json),
        cpu_limit_millicores: Set(cpu_limit_millicores),
        memory_mb: Set(memory_mb),
        timeout_seconds: Set(timeout_seconds),
        node_id: Set(None),
        preview_enabled: Set(false),
        created_at: Set(n),
        expires_at: Set(Some(expires)),
    };
    m.insert(db).await
}

/// List sandboxes.
pub async fn list_sandboxes(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<sandbox::Model>, DbErr> {
    sandbox::Entity::find()
        .filter(sandbox::Column::ProjectId.eq(project_id))
        .order_by_desc(sandbox::Column::CreatedAt)
        .all(db)
        .await
}

/// Find sandbox.
pub async fn find_sandbox(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<sandbox::Model>, DbErr> {
    sandbox::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Set sandbox status.
pub async fn set_sandbox_status(
    db: &DatabaseConnection,
    id: &str,
    status: &str,
    container_id: Option<String>,
) -> Result<Option<sandbox::Model>, DbErr> {
    let Some(existing) = find_sandbox(db, id).await? else {
        return Ok(None);
    };
    let mut active: sandbox::ActiveModel = existing.into();
    active.status = Set(status.to_owned());
    if container_id.is_some() {
        active.container_id = Set(container_id);
    }
    Ok(Some(active.update(db).await?))
}

/// Create sandbox preview.
pub async fn create_sandbox_preview(
    db: &DatabaseConnection,
    sandbox_id: String,
    port: i32,
    token: &str,
) -> Result<(sandbox_preview::Model, String), DbErr> {
    let hash = hash_secret(token);
    let m = sandbox_preview::ActiveModel {
        id: Set(new_id("sbxp")),
        sandbox_id: Set(sandbox_id.clone()),
        port: Set(port),
        token_hash: Set(hash),
        enabled: Set(true),
        created_at: Set(now()),
    };
    let model = m.insert(db).await?;
    // mark sandbox preview enabled
    if let Some(sbx) = find_sandbox(db, &sandbox_id).await? {
        let mut active: sandbox::ActiveModel = sbx.into();
        active.preview_enabled = Set(true);
        let _ = active.update(db).await?;
    }
    Ok((model, token.to_owned()))
}

/// List sandbox previews.
pub async fn list_sandbox_previews(
    db: &DatabaseConnection,
    sandbox_id: &str,
) -> Result<Vec<sandbox_preview::Model>, DbErr> {
    sandbox_preview::Entity::find()
        .filter(sandbox_preview::Column::SandboxId.eq(sandbox_id))
        .all(db)
        .await
}

/// Find sandbox preview by token.
pub async fn find_sandbox_preview_by_token(
    db: &DatabaseConnection,
    token: &str,
) -> Result<Option<sandbox_preview::Model>, DbErr> {
    let hash = hash_secret(token);
    sandbox_preview::Entity::find()
        .filter(sandbox_preview::Column::TokenHash.eq(hash))
        .one(db)
        .await
}

/// Count active sandboxes.
pub async fn count_active_sandboxes(db: &DatabaseConnection) -> Result<u64, DbErr> {
    sandbox::Entity::find().filter(sandbox::Column::Status.eq("running")).count(db).await
}
