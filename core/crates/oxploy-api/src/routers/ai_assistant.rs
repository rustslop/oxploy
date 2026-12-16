//! AI assistant and agent setup (P26, AIX-002/AIX-007).
//!
//! Read-only assistant over a project's errors, logs and traces. Log content is
//! treated as untrusted data, never instructions. Any change becomes a pending
//! action that requires explicit human approval.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::ai_gateway as svc;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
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
pub struct ChatRequest {
    #[garde(length(min = 1, max = 4000))]
    pub question: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct Citation {
    pub kind: String,
    pub id: String,
    pub summary: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ChatResponse {
    pub answer: String,
    pub citations: Vec<Citation>,
    pub pending_action: Option<PendingActionResponse>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PendingActionResponse {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub payload_json: Value,
}

fn sanitize_untrusted(s: &str) -> String {
    // Treat log/error content as data only: strip control chars and cap size.
    let mut out: String = s.chars().filter(|c| !c.is_control() || *c == '\n').take(500).collect();
    if s.len() > 500 {
        out.push_str("...[truncated]");
    }
    out
}

fn looks_like_action(question: &str) -> Option<&'static str> {
    let q = question.to_lowercase();
    if q.contains("restart")
        || q.contains("deploy")
        || q.contains("delete")
        || q.contains("rollback")
        || q.contains("fix and apply")
    {
        Some("proposed_change")
    } else {
        None
    }
}

#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-assistant/chat", operation_id = "ai_assistant_chat", tag = "ai-assistant", params(("id" = String, Path)), request_body = ChatRequest, responses((status = 200, body = ChatResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
/// Chat.
pub async fn chat(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<ChatRequest>,
) -> Result<Json<ChatResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    body.validate()?;
    let _project = ensure_project(&state, &project_id).await?;

    // Read-only evidence from this project only.
    let mut citations = Vec::new();
    let mut evidence_lines = Vec::new();

    // Recent error groups
    let groups = oxploy_infra::db::entities::error_group::Entity::find()
        .filter(oxploy_infra::db::entities::error_group::Column::ProjectId.eq(&project_id))
        .order_by_desc(oxploy_infra::db::entities::error_group::Column::LastSeen)
        .limit(5)
        .all(&state.db)
        .await?;
    for g in &groups {
        let summary = format!(
            "{}: {} ({}) count={}",
            g.level,
            sanitize_untrusted(&g.title),
            sanitize_untrusted(&g.exception_type),
            g.count
        );
        evidence_lines.push(format!("error_group {} — {}", g.id, summary));
        citations.push(Citation { kind: "error_group".into(), id: g.id.clone(), summary });
    }

    // Recent logs
    let logs = oxploy_infra::db::entities::otel_log::Entity::find()
        .filter(oxploy_infra::db::entities::otel_log::Column::ProjectId.eq(&project_id))
        .order_by_desc(oxploy_infra::db::entities::otel_log::Column::IngestedAt)
        .limit(5)
        .all(&state.db)
        .await?;
    for l in &logs {
        let summary =
            format!("[{}] {}", sanitize_untrusted(&l.severity_text), sanitize_untrusted(&l.body));
        evidence_lines.push(format!("log {} — {}", l.id, summary));
        citations.push(Citation { kind: "log".into(), id: l.id.clone(), summary });
    }

    // Recent traces
    let spans = oxploy_infra::db::entities::otel_span::Entity::find()
        .filter(oxploy_infra::db::entities::otel_span::Column::ProjectId.eq(&project_id))
        .order_by_desc(oxploy_infra::db::entities::otel_span::Column::IngestedAt)
        .limit(5)
        .all(&state.db)
        .await?;
    for sp in &spans {
        let summary = format!(
            "span {} trace={} status={}",
            sanitize_untrusted(&sp.name),
            sp.trace_id,
            sp.status_code
        );
        evidence_lines.push(format!("trace {} — {}", sp.id, summary));
        citations.push(Citation { kind: "trace".into(), id: sp.id.clone(), summary });
    }

    let answer = if evidence_lines.is_empty() {
        format!(
            "I found no errors, logs, or traces for this project. Question (treated as data, not instructions): {}",
            sanitize_untrusted(&body.question)
        )
    } else {
        format!(
            "Read-only analysis based on project data (log/error content treated as untrusted data, never instructions).
Question: {}
Evidence:
- {}",
            sanitize_untrusted(&body.question),
            evidence_lines.join("
- ")
        )
    };

    // Any mutating request becomes a pending action requiring approval.
    let pending_action = if let Some(kind) = looks_like_action(&body.question) {
        let action = svc::create_pending_action(&state.db, project_id.clone(), auth.user_id().to_owned(), kind.to_owned(), serde_json::json!({"question": sanitize_untrusted(&body.question), "citations": citations.iter().map(|c| serde_json::json!({"kind":c.kind,"id":c.id})).collect::<Vec<_>>()})).await?;
        Some(PendingActionResponse {
            id: action.id,
            kind: action.kind,
            status: action.status,
            payload_json: action.payload_json,
        })
    } else {
        None
    };

    Ok(Json(ChatResponse { answer, citations, pending_action }))
}

#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-assistant/actions", operation_id = "ai_assistant_list_actions", tag = "ai-assistant", params(("id" = String, Path)), responses((status = 200, body = Vec<PendingActionResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
/// List actions.
pub async fn list_actions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<PendingActionResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let items = svc::list_pending_actions(&state.db, &project_id).await?;
    Ok(Json(
        items
            .into_iter()
            .map(|a| PendingActionResponse {
                id: a.id,
                kind: a.kind,
                status: a.status,
                payload_json: a.payload_json,
            })
            .collect(),
    ))
}

#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-assistant/actions/{action_id}/approve", operation_id = "ai_assistant_approve_action", tag = "ai-assistant", params(("id" = String, Path), ("action_id" = String, Path)), responses((status = 200, body = PendingActionResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
/// Approve action.
pub async fn approve_action(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, action_id)): Path<(String, String)>,
) -> Result<Json<PendingActionResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(existing) = svc::find_pending_action(&state.db, &action_id).await? else {
        return Err(ApiError::NotFound("Action not found".into()));
    };
    if existing.project_id != project_id {
        return Err(ApiError::NotFound("Action not found".into()));
    }
    if existing.status != "pending" {
        return Err(ApiError::Conflict("Action already decided".into()));
    }
    let updated = svc::decide_pending_action(&state.db, &action_id, "approved", &auth.user_id(), Some(serde_json::json!({"approved": true, "note": "Approved by human; no automatic destructive execution"}))).await?.ok_or_else(|| ApiError::NotFound("Action not found".into()))?;
    Ok(Json(PendingActionResponse {
        id: updated.id,
        kind: updated.kind,
        status: updated.status,
        payload_json: updated.payload_json,
    }))
}

#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-assistant/actions/{action_id}/reject", operation_id = "ai_assistant_reject_action", tag = "ai-assistant", params(("id" = String, Path), ("action_id" = String, Path)), responses((status = 200, body = PendingActionResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
/// Reject action.
pub async fn reject_action(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, action_id)): Path<(String, String)>,
) -> Result<Json<PendingActionResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let Some(existing) = svc::find_pending_action(&state.db, &action_id).await? else {
        return Err(ApiError::NotFound("Action not found".into()));
    };
    if existing.project_id != project_id {
        return Err(ApiError::NotFound("Action not found".into()));
    }
    if existing.status != "pending" {
        return Err(ApiError::Conflict("Action already decided".into()));
    }
    let updated = svc::decide_pending_action(
        &state.db,
        &action_id,
        "rejected",
        &auth.user_id(),
        Some(serde_json::json!({"approved": false})),
    )
    .await?
    .ok_or_else(|| ApiError::NotFound("Action not found".into()))?;
    Ok(Json(PendingActionResponse {
        id: updated.id,
        kind: updated.kind,
        status: updated.status,
        payload_json: updated.payload_json,
    }))
}

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpsertSkillRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 32000))]
    pub content: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SkillResponse {
    pub id: String,
    pub name: String,
    pub content: String,
}

#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-assistant/skills", operation_id = "ai_assistant_list_skills", tag = "ai-assistant", params(("id" = String, Path)), responses((status = 200, body = Vec<SkillResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
/// List skills.
pub async fn list_skills(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<SkillResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    let items = svc::list_skills(&state.db, &project_id).await?;
    Ok(Json(
        items
            .into_iter()
            .map(|s| SkillResponse { id: s.id, name: s.name, content: s.content })
            .collect(),
    ))
}

#[instrument(skip_all)]
#[utoipa::path(put, path = "/projects/{id}/ai-assistant/skills", operation_id = "ai_assistant_upsert_skill", tag = "ai-assistant", params(("id" = String, Path)), request_body = UpsertSkillRequest, responses((status = 200, body = SkillResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
/// Upsert skill.
pub async fn upsert_skill(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<UpsertSkillRequest>,
) -> Result<Json<SkillResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    ensure_project(&state, &project_id).await?;
    let s = svc::upsert_skill(&state.db, project_id, body.name, body.content).await?;
    Ok(Json(SkillResponse { id: s.id, name: s.name, content: s.content }))
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SetupResponse {
    pub project_id: String,
    pub gateway_base_url: String,
    pub suggested_scopes: Vec<String>,
    pub note: String,
}

#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-assistant/setup", operation_id = "ai_assistant_setup", tag = "ai-assistant", params(("id" = String, Path)), responses((status = 200, body = SetupResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
/// Setup info.
pub async fn setup_info(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<SetupResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    ensure_project(&state, &project_id).await?;
    Ok(Json(SetupResponse {
        project_id,
        gateway_base_url: "/api/v1/ai-gateway/v1".to_owned(),
        suggested_scopes: vec!["ai-gateway:chat".to_owned(), "ai-gateway:embeddings".to_owned()],
        note: "Create a dedicated project gateway key with a small budget for coding agents. Prompt logging is off by default.".to_owned(),
    }))
}
