//! AI agents and workflows (P26, AIX-003/AIX-008/AIX-009).

#![allow(missing_docs)]

use std::time::Duration;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::agent_run::{Run, Tool, redacted};
use crate::routers::ownership::Visible;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{application, environment};
use oxploy_infra::db::services::ai_gateway as svc;
use oxploy_infra::outbound;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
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
    /// The application (application_id), the model (model), and for a workflow
    /// started by errors whether it may open pull requests without anyone
    /// asking (open_pr_on_error, off unless true).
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
    if body.trigger_kind == ERROR_TRIGGER {
        require_whole_project(&auth, &state, &project_id).await?;
    }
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

const ERROR_TRIGGER: &str = "error";
const OPEN_PR_ON_ERROR: &str = "open_pr_on_error";

async fn require_whole_project(
    auth: &AuthUser,
    state: &AppState,
    project_id: &str,
) -> Result<(), ApiError> {
    let visible = Visible::load(auth, &state.db).await?;
    if visible.unrestricted() {
        return Ok(());
    }
    let all = project_applications(&state.db, project_id).await?;
    if all.iter().all(|id| visible.service(id)) {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "a workflow started by errors reads the code of every application of the project, and you \
         do not have access to all of them"
            .into(),
    ))
}

async fn project_applications(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
) -> Result<Vec<String>, sea_orm::DbErr> {
    let environments: Vec<String> = environment::Entity::find()
        .filter(environment::Column::ProjectId.eq(project_id))
        .all(db)
        .await?
        .into_iter()
        .map(|row| row.environment_id)
        .collect();
    let rows = application::Entity::find()
        .filter(application::Column::EnvironmentId.is_in(environments))
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|row| row.application_id).collect())
}

fn seen_by(visible: &Visible, run: &oxploy_infra::db::entities::ai_agent_run::Model) -> bool {
    run.transcript_json
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("application_id")?.as_str())
        .all(|application| visible.service(application))
}

fn tool_allowed(allowlist: &Value, tool: &str) -> bool {
    match allowlist {
        Value::Array(arr) => arr.iter().any(|v| v.as_str() == Some(tool)),
        _ => false,
    }
}

/// Start the work of `run`, which the answer does not wait for. A tool the
/// workflow does not allow ends the run at once.
async fn start_run(
    state: &AppState,
    wf: oxploy_infra::db::entities::ai_agent_workflow::Model,
    mut run: oxploy_infra::db::entities::ai_agent_run::Model,
    actor: &str,
    requested_tool: &str,
    visible: Option<Visible>,
) -> Result<oxploy_infra::db::entities::ai_agent_run::Model, sea_orm::DbErr> {
    let mut transcript = vec![serde_json::json!({
        "ts": chrono::Utc::now().to_rfc3339(), "type": "run_started",
        "workflow_id": wf.id, "actor": actor,
    })];
    let tool = Tool::named(requested_tool).filter(|tool| {
        tool_allowed(&wf.tool_allowlist_json, requested_tool)
            || *tool == Tool::Analyze && tool_allowed(&wf.tool_allowlist_json, "open_pr")
    });
    let Some(tool) = tool else {
        transcript.push(serde_json::json!({"type": "tool_denied", "tool": requested_tool, "allowlist": wf.tool_allowlist_json}));
        let finished = svc::finish_run(
            &state.db,
            &run.id,
            "tool_denied",
            Value::Array(transcript),
            None,
            Some("tool not allowlisted".into()),
            0,
        )
        .await?;
        return Ok(finished.unwrap_or(run));
    };
    transcript.push(serde_json::json!({"type": "tool_allowed", "tool": requested_tool}));
    if visible.is_none()
        && tool == Tool::Analyze
        && tool_allowed(&wf.tool_allowlist_json, "open_pr")
    {
        transcript.push(serde_json::json!({
            "type": "pull_request_withheld",
            "reason": "anyone who holds the public error key can send an error, so an error alone \
                       opens no pull request: run the workflow by hand, or set \
                       trigger_config_json.open_pr_on_error",
        }));
    }
    run.transcript_json = Value::Array(transcript.clone());
    Run {
        state: state.clone(),
        id: run.id.clone(),
        event: run.trigger_event_json.clone(),
        workflow: wf,
        tool,
        visible,
        transcript,
        spent_cents: 0,
    }
    .launch();
    Ok(run)
}

/// Start the error workflows of a project, without making the error intake
/// wait. A workflow runs for one error group once a day, and one at a time.
pub(crate) fn trigger_error_workflows(state: &AppState, project_id: &str, event: Value) {
    let state = state.clone();
    let project_id = project_id.to_owned();
    tokio::spawn(async move {
        if let Err(error) = run_error_workflows(&state, &project_id, &event).await {
            tracing::warn!(%error, %project_id, "error workflow trigger failed");
        }
    });
}

async fn run_error_workflows(
    state: &AppState,
    project_id: &str,
    event: &Value,
) -> Result<(), sea_orm::DbErr> {
    let workflows = svc::list_workflows(&state.db, project_id).await?;
    for wf in workflows.into_iter().filter(|w| w.trigger_kind == ERROR_TRIGGER && w.is_enabled) {
        let chosen = wf.trigger_config_json.get(OPEN_PR_ON_ERROR) == Some(&Value::Bool(true));
        let requested_tool = if tool_allowed(&wf.tool_allowlist_json, "open_pr") {
            if chosen { "open_pr" } else { "analyze" }.to_owned()
        } else {
            wf.tool_allowlist_json
                .as_array()
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .unwrap_or("open_pr")
                .to_owned()
        };
        let mut trigger_event = redacted(event);
        if let Value::Object(ref mut m) = trigger_event {
            m.insert("workflow_id".to_owned(), Value::String(wf.id.clone()));
            m.insert("trigger".to_owned(), Value::String("error_ingest".to_owned()));
        }
        let Some(run) = svc::create_error_run(&state.db, &wf, trigger_event).await? else {
            continue;
        };
        start_run(state, wf, run, "error-ingest", &requested_tool, None).await?;
    }
    Ok(())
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
    let visible = Visible::load(&auth, &state.db).await?;
    let run = svc::create_run(&state.db, &wf, redacted(&event)).await?;
    let actor = auth.user_id();
    let run = start_run(&state, wf, run, &actor, &requested_tool, Some(visible)).await?;
    Ok(Json(run_resp(run)))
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
    let visible = Visible::load(&auth, &state.db).await?;
    let items = svc::list_runs(&state.db, &workflow_id).await?;
    Ok(Json(items.into_iter().filter(|run| seen_by(&visible, run)).map(run_resp).collect()))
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
    let visible = Visible::load(&auth, &state.db).await?;
    if run.project_id != project_id || !seen_by(&visible, &run) {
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

const MAX_TOOL_ANSWER_BYTES: usize = 8 * 1024 * 1024;

fn tool_server_url(url: &str) -> Result<url::Url, ApiError> {
    outbound::check_url(url)
        .map_err(|why| ApiError::BadRequest(format!("the MCP server's url is refused: {why}")))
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
    tool_server_url(&body.url)?;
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
    let url = tool_server_url(&server.url)?;
    let client = outbound::guarded_client(
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120)),
        5,
    )
    .map_err(|e| ApiError::Internal(format!("MCP client: {e}")))?;
    let mut resp = client
        .post(url)
        .json(&serde_json::json!({"tool": body.tool, "arguments": body.arguments.unwrap_or_else(|| serde_json::json!({}))}))
        .send()
        .await
        .map_err(|e| ApiError::BadRequest(format!("MCP server request failed: {e}")))?;
    let status = resp.status();
    let mut answer = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| ApiError::BadRequest(format!("MCP server answer was cut off: {e}")))?
    {
        if answer.len() + chunk.len() > MAX_TOOL_ANSWER_BYTES {
            return Err(ApiError::BadRequest(format!(
                "MCP server answered with more than {MAX_TOOL_ANSWER_BYTES} bytes"
            )));
        }
        answer.extend_from_slice(&chunk);
    }
    let result: Value = serde_json::from_slice(&answer)
        .unwrap_or_else(|_| serde_json::json!({"raw": String::from_utf8_lossy(&answer)}));
    if !status.is_success() {
        return Err(ApiError::BadRequest(format!("MCP server returned {status}: {result}")));
    }
    Ok(Json(InvokeMcpToolResponse { ok: true, tool: body.tool, result }))
}
