//! AI agents and workflows (P26, AIX-003/AIX-008/AIX-009).

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::ai_gateway as svc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::instrument;

async fn ensure_project(
    state: &AppState,
    project_id: &str,
) -> Result<oxploy_infra::db::entities::project::Model, ApiError> {
    oxploy_infra::db::services::core::find_project_by_id(&state.db, project_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Project {project_id} not found")))
}

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateWorkflowRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 64))]
    pub trigger_kind: String,
    #[garde(skip)]
    pub trigger_config_json: Option<Value>,
    #[garde(skip)]
    pub tool_allowlist: Option<Vec<String>>,
    #[garde(range(min = 1, max = 1_000_000))]
    pub budget_cents: i64,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WorkflowResponse {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub trigger_kind: String,
    pub budget_cents: i64,
    pub tool_allowlist: Value,
    pub memory: Value,
}

fn wf_resp(m: oxploy_infra::db::entities::ai_agent_workflow::Model) -> WorkflowResponse {
    WorkflowResponse {
        id: m.id,
        project_id: m.project_id,
        name: m.name,
        trigger_kind: m.trigger_kind,
        budget_cents: m.budget_cents,
        tool_allowlist: m.tool_allowlist_json,
        memory: m.memory_json,
    }
}

/// Create workflow.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-agents/workflows", operation_id = "ai_agents_create_workflow", tag = "ai-agents", params(("id" = String, Path)), request_body = CreateWorkflowRequest, responses((status = 200, body = WorkflowResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_workflow(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateWorkflowRequest>,
) -> Result<Json<WorkflowResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    ensure_project(&state, &project_id).await?;
    let m = svc::create_workflow(
        &state.db,
        project_id,
        body.name,
        body.trigger_kind,
        body.trigger_config_json.unwrap_or_else(|| serde_json::json!({})),
        serde_json::to_value(body.tool_allowlist.unwrap_or_default())
            .unwrap_or_else(|_| serde_json::json!([])),
        body.budget_cents,
    )
    .await?;
    Ok(Json(wf_resp(m)))
}

/// List workflows.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-agents/workflows", operation_id = "ai_agents_list_workflows", tag = "ai-agents", params(("id" = String, Path)), responses((status = 200, body = Vec<WorkflowResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_workflows(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<WorkflowResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let items = svc::list_workflows(&state.db, &project_id).await?;
    Ok(Json(items.into_iter().map(wf_resp).collect()))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct RunWorkflowRequest {
    pub event: Option<Value>,
    pub requested_tool: Option<String>,
    pub fake_git_url: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WorkflowRunResponse {
    pub id: String,
    pub workflow_id: String,
    pub status: String,
    pub pr_url: Option<String>,
    pub error: Option<String>,
    pub spent_cents: i64,
    pub budget_cents: i64,
    pub transcript: Value,
}

fn run_resp(m: oxploy_infra::db::entities::ai_agent_run::Model) -> WorkflowRunResponse {
    WorkflowRunResponse {
        id: m.id,
        workflow_id: m.workflow_id,
        status: m.status,
        pr_url: m.pr_url,
        error: m.error,
        spent_cents: m.spent_cents,
        budget_cents: m.budget_cents,
        transcript: m.transcript_json,
    }
}

fn tool_allowed(allowlist: &Value, tool: &str) -> bool {
    match allowlist {
        Value::Array(arr) => arr.iter().any(|v| v.as_str() == Some(tool)),
        _ => false,
    }
}

/// Execute a workflow run (shared by the API and automatic triggers).
pub(crate) async fn execute_workflow_run(
    db: &sea_orm::DatabaseConnection,
    wf: &oxploy_infra::db::entities::ai_agent_workflow::Model,
    actor: &str,
    event: Value,
    requested_tool: String,
    fake_git_url: Option<String>,
) -> Result<WorkflowRunResponse, ApiError> {
    let run = svc::create_run(db, wf, event.clone()).await?;
    let mut transcript: Vec<Value> = vec![
        serde_json::json!({"ts": chrono::Utc::now().to_rfc3339(), "type":"run_started", "workflow_id": wf.id, "actor": actor}),
    ];

    // Budget check
    let estimated_cost = 10i64;
    if estimated_cost > wf.budget_cents {
        transcript.push(serde_json::json!({"type":"budget_exceeded", "budget_cents": wf.budget_cents, "estimated_cents": estimated_cost}));
        let finished = svc::finish_run(
            db,
            &run.id,
            "budget_exceeded",
            Value::Array(transcript),
            None,
            Some("budget exceeded".into()),
            0,
        )
        .await?
        .unwrap_or(run);
        return Ok(run_resp(finished));
    }

    // Tool allowlist enforcement
    if !tool_allowed(&wf.tool_allowlist_json, &requested_tool) {
        transcript.push(serde_json::json!({"type":"tool_denied", "tool": requested_tool, "allowlist": wf.tool_allowlist_json}));
        let finished = svc::finish_run(
            db,
            &run.id,
            "tool_denied",
            Value::Array(transcript),
            None,
            Some("tool not allowlisted".into()),
            0,
        )
        .await?
        .unwrap_or(run);
        return Ok(run_resp(finished));
    }
    transcript.push(serde_json::json!({"type":"tool_allowed", "tool": requested_tool}));

    // Simulated agent work: analyze event and "open PR" on fake git host.
    transcript.push(serde_json::json!({"type":"analysis", "message": "Analyzed trigger event and prepared fix proposal (read-only until approved workflow action).", "event": event}));
    let mut pr_url = None;
    let spent = estimated_cost;
    let fake_git_url = fake_git_url
        .or_else(|| event.get("fake_git_url").and_then(Value::as_str).map(ToOwned::to_owned));
    if requested_tool == "open_pr" {
        if let Some(url) = fake_git_url {
            let client = reqwest::Client::new();
            let resp = client.post(&url).json(&serde_json::json!({"title":"Fix error from agent run","run_id": run.id, "project_id": wf.project_id, "event": event})).send().await;
            match resp {
                Ok(r) => {
                    let body_text = r.text().await.unwrap_or_default();
                    let parsed: Value = serde_json::from_str(&body_text)
                        .unwrap_or_else(|_| serde_json::json!({"raw": body_text}));
                    pr_url = parsed
                        .get("pull_request_url")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                        .or_else(|| Some(url.clone()));
                    transcript.push(serde_json::json!({"type":"pr_opened", "url": pr_url}));
                }
                Err(e) => {
                    transcript
                        .push(serde_json::json!({"type":"pr_failed", "error": e.to_string()}));
                    let finished = svc::finish_run(
                        db,
                        &run.id,
                        "failed",
                        Value::Array(transcript),
                        None,
                        Some(format!("pr failed: {e}")),
                        spent,
                    )
                    .await?
                    .unwrap_or(run);
                    return Ok(run_resp(finished));
                }
            }
        } else {
            // no fake git host configured; record proposed PR only
            pr_url = Some(format!("local://pending-pr/{}", run.id));
            transcript.push(serde_json::json!({"type":"pr_proposed", "url": pr_url, "note":"No fake_git_url provided; PR recorded locally, no direct deploy"}));
        }
    }

    // Memory (AIX-009): store last run summary.
    let _ = svc::append_workflow_memory(
        db,
        &wf.id,
        "last_run",
        serde_json::json!({"run_id": run.id, "status": "completed", "pr_url": pr_url}),
    )
    .await;
    transcript.push(serde_json::json!({"type":"memory_updated", "key":"last_run"}));
    transcript.push(serde_json::json!({"type":"run_completed", "spent_cents": spent}));

    // Audit trail (best-effort) - transcript is the full record.
    let finished =
        svc::finish_run(db, &run.id, "completed", Value::Array(transcript), pr_url, None, spent)
            .await?
            .unwrap_or(run);
    Ok(run_resp(finished))
}

/// Trigger error workflows for a project (best-effort). Called from error ingestion.
pub(crate) async fn trigger_error_workflows_for_project(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
    event: Value,
) -> Vec<WorkflowRunResponse> {
    let Ok(workflows) = svc::list_workflows(db, project_id).await else { return vec![] };
    eprintln!(
        "DEBUG_TRIGGER project_id={} workflows={} kinds={:?}",
        project_id,
        workflows.len(),
        workflows.iter().map(|w| w.trigger_kind.clone()).collect::<Vec<_>>()
    );
    tracing::warn!(project_id, count = workflows.len(), kinds = ?workflows.iter().map(|w| w.trigger_kind.clone()).collect::<Vec<_>>(), "debug error workflow trigger candidate");
    let mut out = Vec::new();
    for wf in workflows.into_iter().filter(|w| w.trigger_kind == "error") {
        let requested_tool = if tool_allowed(&wf.tool_allowlist_json, "open_pr") {
            "open_pr".to_owned()
        } else {
            // pick first allowlisted tool, else open_pr (will be denied with transcript)
            wf.tool_allowlist_json
                .as_array()
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .unwrap_or("open_pr")
                .to_owned()
        };
        let fake_git_url =
            event.get("fake_git_url").and_then(Value::as_str).map(ToOwned::to_owned).or_else(
                || {
                    wf.trigger_config_json
                        .get("fake_git_url")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned)
                },
            );
        let mut trigger_event = event.clone();
        if let Value::Object(ref mut m) = trigger_event {
            m.insert("workflow_id".to_owned(), Value::String(wf.id.clone()));
            m.insert("trigger".to_owned(), Value::String("error_ingest".to_owned()));
        }
        match execute_workflow_run(
            db,
            &wf,
            "error-ingest",
            trigger_event,
            requested_tool,
            fake_git_url,
        )
        .await
        {
            Ok(run) => out.push(run),
            Err(e) => {
                tracing::warn!(error = ?e, workflow_id = %wf.id, "error workflow trigger failed");
            }
        }
    }
    out
}

/// Run workflow.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-agents/workflows/{workflow_id}/runs", operation_id = "ai_agents_run_workflow", tag = "ai-agents", params(("id" = String, Path), ("workflow_id" = String, Path)), request_body = RunWorkflowRequest, responses((status = 200, body = WorkflowRunResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn run_workflow(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, workflow_id)): Path<(String, String)>,
    Json(body): Json<RunWorkflowRequest>,
) -> Result<Json<WorkflowRunResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(wf) = svc::find_workflow(&state.db, &workflow_id).await? else {
        return Err(ApiError::NotFound("Workflow not found".into()));
    };
    if wf.project_id != project_id {
        return Err(ApiError::NotFound("Workflow not found".into()));
    }
    let event = body.event.unwrap_or_else(|| serde_json::json!({"kind":"manual"}));
    let requested_tool = body.requested_tool.unwrap_or_else(|| "open_pr".to_owned());
    let result = execute_workflow_run(
        &state.db,
        &wf,
        &auth.user_id(),
        event,
        requested_tool,
        body.fake_git_url,
    )
    .await?;
    Ok(Json(result))
}

/// List runs.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-agents/workflows/{workflow_id}/runs", operation_id = "ai_agents_list_runs", tag = "ai-agents", params(("id" = String, Path), ("workflow_id" = String, Path)), responses((status = 200, body = Vec<WorkflowRunResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_runs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, workflow_id)): Path<(String, String)>,
) -> Result<Json<Vec<WorkflowRunResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(wf) = svc::find_workflow(&state.db, &workflow_id).await? else {
        return Err(ApiError::NotFound("Workflow not found".into()));
    };
    if wf.project_id != project_id {
        return Err(ApiError::NotFound("Workflow not found".into()));
    }
    let items = svc::list_runs(&state.db, &workflow_id).await?;
    Ok(Json(items.into_iter().map(run_resp).collect()))
}

/// Get run.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-agents/runs/{run_id}", operation_id = "ai_agents_get_run", tag = "ai-agents", params(("id" = String, Path), ("run_id" = String, Path)), responses((status = 200, body = WorkflowRunResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn get_run(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, run_id)): Path<(String, String)>,
) -> Result<Json<WorkflowRunResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(run) = svc::find_run(&state.db, &run_id).await? else {
        return Err(ApiError::NotFound("Run not found".into()));
    };
    if run.project_id != project_id {
        return Err(ApiError::NotFound("Run not found".into()));
    }
    Ok(Json(run_resp(run)))
}

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateMcpServerRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 1000))]
    pub url: String,
    #[garde(skip)]
    pub allowlist: Option<Vec<String>>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct McpServerResponse {
    pub id: String,
    pub name: String,
    pub url: String,
    pub allowlist: Value,
    pub is_enabled: bool,
}

/// Create mcp server.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-agents/mcp-servers", operation_id = "ai_agents_create_mcp_server", tag = "ai-agents", params(("id" = String, Path)), request_body = CreateMcpServerRequest, responses((status = 200, body = McpServerResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_mcp_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateMcpServerRequest>,
) -> Result<Json<McpServerResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    ensure_project(&state, &project_id).await?;
    let m = svc::create_mcp_server(
        &state.db,
        project_id,
        body.name,
        body.url,
        serde_json::to_value(body.allowlist.unwrap_or_default())
            .unwrap_or_else(|_| serde_json::json!([])),
    )
    .await?;
    Ok(Json(McpServerResponse {
        id: m.id,
        name: m.name,
        url: m.url,
        allowlist: m.allowlist_json,
        is_enabled: m.is_enabled,
    }))
}

/// List mcp servers.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-agents/mcp-servers", operation_id = "ai_agents_list_mcp_servers", tag = "ai-agents", params(("id" = String, Path)), responses((status = 200, body = Vec<McpServerResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_mcp_servers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<McpServerResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let items = svc::list_mcp_servers(&state.db, &project_id).await?;
    Ok(Json(
        items
            .into_iter()
            .map(|m| McpServerResponse {
                id: m.id,
                name: m.name,
                url: m.url,
                allowlist: m.allowlist_json,
                is_enabled: m.is_enabled,
            })
            .collect(),
    ))
}
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InvokeMcpToolRequest {
    /// Tool name to invoke.
    pub tool: String,
    /// Tool arguments passed through to the MCP server.
    pub arguments: Option<Value>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct InvokeMcpToolResponse {
    pub ok: bool,
    pub tool: String,
    pub result: Value,
}

/// Invoke an MCP server tool (allowlist enforced, proxied).
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-agents/mcp-servers/{server_id}/invoke", operation_id = "ai_agents_invoke_mcp_tool", tag = "ai-agents", params(("id" = String, Path), ("server_id" = String, Path)), request_body = InvokeMcpToolRequest, responses((status = 200, body = InvokeMcpToolResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn invoke_mcp_tool(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, server_id)): Path<(String, String)>,
    Json(body): Json<InvokeMcpToolRequest>,
) -> Result<Json<InvokeMcpToolResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(server) = svc::find_mcp_server(&state.db, &server_id).await? else {
        return Err(ApiError::NotFound("MCP server not found".into()));
    };
    if server.project_id != project_id {
        return Err(ApiError::NotFound("MCP server not found".into()));
    }
    if !server.is_enabled {
        return Err(ApiError::BadRequest("MCP server is disabled".into()));
    }
    if !tool_allowed(&server.allowlist_json, &body.tool) {
        return Err(ApiError::Forbidden("tool not allowlisted for this MCP server".into()));
    }
    let client = reqwest::Client::new();
    let resp = client
        .post(&server.url)
        .json(&serde_json::json!({"tool": body.tool, "arguments": body.arguments.unwrap_or_else(|| serde_json::json!({}))}))
        .send()
        .await
        .map_err(|e| ApiError::BadRequest(format!("MCP server request failed: {e}")))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let result: Value =
        serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({"raw": text}));
    if !status.is_success() {
        return Err(ApiError::BadRequest(format!("MCP server returned {status}: {result}")));
    }
    Ok(Json(InvokeMcpToolResponse { ok: true, tool: body.tool, result }))
}
