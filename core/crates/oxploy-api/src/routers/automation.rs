//! Automation endpoints (P20): procedures, scripted actions, automation
//! schedules, repo resources, resource syncs, signed webhooks, batch
//! actions and config-as-code (export/import/copy).
//!
//! Every route is permission-checked on the `automation` resource
//! type; the one public route is the signed webhook trigger, which
//! authenticates by HMAC signature instead (401 on a bad one).
//! Long work is enqueued on the job queue and answered 202 with the
//! run and job ids.

#![allow(missing_docs)]

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use garde::Validate;
use oxploy_domain::automation::{ProcedureStep, validate_stages};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    automation_action, automation_procedure, automation_repo, automation_run, automation_schedule,
    automation_webhook, resource_sync,
};
use oxploy_infra::db::services::core::generate_id;
use sea_orm::{ActiveModelTrait, EntityTrait, QueryOrder, Set};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use crate::tenancy;

fn ts(value: OffsetDateTime) -> String {
    value.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

fn ts_opt(value: &Option<OffsetDateTime>) -> Option<String> {
    value.map(|v| v.format(&time::format_description::well_known::Rfc3339).unwrap_or_default())
}

fn validation(field: &str, message: String) -> ApiError {
    ApiError::Validation { fields: std::iter::once((field.to_owned(), vec![message])).collect() }
}

fn api_url(state: &AppState) -> String {
    if let Ok(url) = std::env::var("OXPLOY_API_URL")
        && !url.is_empty()
    {
        return url;
    }
    let admin = &state.config.admin_url;
    if admin.contains("localhost") {
        admin.replace("localhost", "host.docker.internal")
    } else if admin.contains("127.0.0.1") {
        admin.replace("127.0.0.1", "host.docker.internal")
    } else {
        admin.clone()
    }
}

async fn org_of(
    auth: &AuthUser,
    state: &AppState,
    explicit: Option<&str>,
) -> Result<String, ApiError> {
    tenancy::target_org(auth, &state.db, explicit).await
}

// ---------------------------------------------------------------------------
// Procedures (AUT-001)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProcedureResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub stages: serde_json::Value,
    pub enabled: bool,
    pub organization_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<automation_procedure::Model> for ProcedureResponse {
    fn from(m: automation_procedure::Model) -> Self {
        Self {
            id: m.id,
            name: m.name,
            description: m.description,
            stages: m.stages,
            enabled: m.enabled,
            organization_id: m.organization_id,
            created_at: ts(m.created_at),
            updated_at: ts(m.updated_at),
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateProcedureRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(max = 2000))]
    pub description: Option<String>,
    #[garde(skip)]
    pub stages: serde_json::Value,
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[garde(skip)]
    pub organization_id: Option<String>,
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateProcedureRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 2000))]
    pub description: Option<String>,
    #[garde(skip)]
    pub stages: Option<serde_json::Value>,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/procedures", operation_id = "automation_list_procedures", tag = "automation",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<ProcedureResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_procedures(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ProcedureResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let mut rows = Vec::new();
    for row in automation_procedure::Entity::find()
        .order_by_desc(automation_procedure::Column::CreatedAt)
        .all(&state.db)
        .await?
    {
        if tenancy::sees_org(&auth, row.organization_id.as_deref()) {
            rows.push(row);
        }
    }
    let total = rows.len();
    Ok(Json(PaginatedResponse::from_slice(
        rows.into_iter().map(ProcedureResponse::from).collect(),
        &params,
        total,
    )))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/procedures", operation_id = "automation_create_procedure", tag = "automation",
    request_body = CreateProcedureRequest,
    responses((status = OK, body = ProcedureResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_procedure(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateProcedureRequest>,
) -> Result<Json<ProcedureResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let stages = parse_stages(&body.stages)?;
    let org = org_of(&auth, &state, body.organization_id.as_deref()).await?;
    let now = OffsetDateTime::now_utc();
    let model = automation_procedure::Entity::insert(automation_procedure::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(Some(org)),
        name: Set(body.name),
        description: Set(body.description),
        stages: Set(serde_json::to_value(&stages).unwrap_or_default()),
        enabled: Set(body.enabled.unwrap_or(true)),
        created_at: Set(now),
        updated_at: Set(now),
    })
    .exec_with_returning(&state.db)
    .await?;
    Ok(Json(ProcedureResponse::from(model)))
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/procedures/{id}", operation_id = "automation_get_procedure", tag = "automation",
    params(("id" = String, Path)),
    responses((status = OK, body = ProcedureResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_procedure(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProcedureResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let model = automation_procedure::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("procedure {id} not found")))?;
    Ok(Json(ProcedureResponse::from(model)))
}

#[instrument(skip_all)]
#[utoipa::path(
    patch, path = "/automation/procedures/{id}", operation_id = "automation_update_procedure", tag = "automation",
    params(("id" = String, Path)), request_body = UpdateProcedureRequest,
    responses((status = OK, body = ProcedureResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_procedure(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateProcedureRequest>,
) -> Result<Json<ProcedureResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let model = automation_procedure::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("procedure {id} not found")))?;
    let parsed_stages = match &body.stages {
        Some(value) => Some(parse_stages(value)?),
        None => None,
    };
    let mut active: automation_procedure::ActiveModel = model.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(description) = body.description {
        active.description = Set(Some(description));
    }
    if let Some(stages) = parsed_stages {
        active.stages = Set(serde_json::to_value(&stages).unwrap_or_default());
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(enabled);
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    let saved = active.update(&state.db).await?;
    Ok(Json(ProcedureResponse::from(saved)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete, path = "/automation/procedures/{id}", operation_id = "automation_delete_procedure", tag = "automation",
    params(("id" = String, Path)),
    responses((status = NO_CONTENT)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_procedure(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    automation_procedure::Entity::delete_by_id(id.clone())
        .exec(&state.db)
        .await
        .map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Scripted actions (AUT-003)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ActionResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub runtime: String,
    pub script: String,
    pub image: Option<String>,
    pub timeout_secs: i32,
    pub memory_limit: Option<String>,
    pub cpu_limit: Option<String>,
    pub network: String,
    pub enabled: bool,
    pub owner_user_id: String,
    pub organization_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<automation_action::Model> for ActionResponse {
    fn from(m: automation_action::Model) -> Self {
        Self {
            id: m.id,
            name: m.name,
            description: m.description,
            runtime: m.runtime,
            script: m.script,
            image: m.image,
            timeout_secs: m.timeout_secs,
            memory_limit: m.memory_limit,
            cpu_limit: m.cpu_limit,
            network: m.network,
            enabled: m.enabled,
            owner_user_id: m.owner_user_id,
            organization_id: m.organization_id,
            created_at: ts(m.created_at),
            updated_at: ts(m.updated_at),
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateActionRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(max = 2000))]
    pub description: Option<String>,
    #[garde(length(min = 1, max = 32))]
    pub runtime: Option<String>,
    #[garde(length(min = 1, max = 100_000))]
    pub script: String,
    #[garde(length(max = 255))]
    pub image: Option<String>,
    #[garde(range(min = 1, max = 3600))]
    pub timeout_secs: Option<i32>,
    #[garde(length(max = 32))]
    pub memory_limit: Option<String>,
    #[garde(length(max = 32))]
    pub cpu_limit: Option<String>,
    #[garde(length(max = 16))]
    pub network: Option<String>,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateActionRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 2000))]
    pub description: Option<String>,
    #[garde(length(min = 1, max = 32))]
    pub runtime: Option<String>,
    #[garde(length(min = 1, max = 100_000))]
    pub script: Option<String>,
    #[garde(length(max = 255))]
    pub image: Option<String>,
    #[garde(range(min = 1, max = 3600))]
    pub timeout_secs: Option<i32>,
    #[garde(length(max = 32))]
    pub memory_limit: Option<String>,
    #[garde(length(max = 32))]
    pub cpu_limit: Option<String>,
    #[garde(length(max = 16))]
    pub network: Option<String>,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

fn parse_stages(value: &serde_json::Value) -> Result<Vec<Vec<ProcedureStep>>, ApiError> {
    let stages: Vec<Vec<ProcedureStep>> = serde_json::from_value(value.clone())
        .map_err(|e| validation("stages", format!("stages are not readable: {e}")))?;
    validate_stages(&stages).map_err(|e| validation("stages", e))?;
    Ok(stages)
}

fn check_network(raw: Option<&str>) -> Result<String, ApiError> {
    match raw.unwrap_or("bridge") {
        "bridge" | "host" => Ok(raw.unwrap_or("bridge").to_owned()),
        other => Err(validation(
            "network",
            format!("unknown container network '{other}' (expected bridge or host)"),
        )),
    }
}

fn check_runtime(raw: Option<&str>) -> Result<String, ApiError> {
    match raw.unwrap_or("python") {
        "python" | "sh" => Ok(raw.unwrap_or("python").to_owned()),
        other => Err(validation(
            "runtime",
            format!("unknown script runtime '{other}' (expected python or sh; decision D-24)"),
        )),
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/actions", operation_id = "automation_list_actions", tag = "automation",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<ActionResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_actions(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ActionResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let mut rows = Vec::new();
    for row in automation_action::Entity::find()
        .order_by_desc(automation_action::Column::CreatedAt)
        .all(&state.db)
        .await?
    {
        if tenancy::sees_org(&auth, row.organization_id.as_deref()) {
            rows.push(row);
        }
    }
    let total = rows.len();
    Ok(Json(PaginatedResponse::from_slice(
        rows.into_iter().map(ActionResponse::from).collect(),
        &params,
        total,
    )))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/actions", operation_id = "automation_create_action", tag = "automation",
    request_body = CreateActionRequest,
    responses((status = OK, body = ActionResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_action(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateActionRequest>,
) -> Result<Json<ActionResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let runtime = check_runtime(body.runtime.as_deref())?;
    let network = check_network(body.network.as_deref())?;
    let org = org_of(&auth, &state, None).await?;
    let now = OffsetDateTime::now_utc();
    let model = automation_action::Entity::insert(automation_action::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(Some(org)),
        owner_user_id: Set(auth.user_id()),
        name: Set(body.name),
        description: Set(body.description),
        runtime: Set(runtime),
        script: Set(body.script),
        image: Set(body.image),
        timeout_secs: Set(body.timeout_secs.unwrap_or(300)),
        memory_limit: Set(body.memory_limit),
        cpu_limit: Set(body.cpu_limit),
        network: Set(network),
        enabled: Set(body.enabled.unwrap_or(true)),
        created_at: Set(now),
        updated_at: Set(now),
    })
    .exec_with_returning(&state.db)
    .await?;
    Ok(Json(ActionResponse::from(model)))
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/actions/{id}", operation_id = "automation_get_action", tag = "automation",
    params(("id" = String, Path)),
    responses((status = OK, body = ActionResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_action(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ActionResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let model = automation_action::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("action {id} not found")))?;
    Ok(Json(ActionResponse::from(model)))
}

#[instrument(skip_all)]
#[utoipa::path(
    patch, path = "/automation/actions/{id}", operation_id = "automation_update_action", tag = "automation",
    params(("id" = String, Path)), request_body = UpdateActionRequest,
    responses((status = OK, body = ActionResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_action(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateActionRequest>,
) -> Result<Json<ActionResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    if let Some(runtime) = body.runtime.as_deref() {
        check_runtime(Some(runtime))?;
    }
    if let Some(network) = body.network.as_deref() {
        check_network(Some(network))?;
    }
    let model = automation_action::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("action {id} not found")))?;
    let mut active: automation_action::ActiveModel = model.into();
    if let Some(v) = body.name {
        active.name = Set(v);
    }
    if let Some(v) = body.description {
        active.description = Set(Some(v));
    }
    if let Some(v) = body.runtime {
        active.runtime = Set(v);
    }
    if let Some(v) = body.script {
        active.script = Set(v);
    }
    if let Some(v) = body.image {
        active.image = Set(Some(v));
    }
    if let Some(v) = body.timeout_secs {
        active.timeout_secs = Set(v);
    }
    if let Some(v) = body.memory_limit {
        active.memory_limit = Set(Some(v));
    }
    if let Some(v) = body.cpu_limit {
        active.cpu_limit = Set(Some(v));
    }
    if let Some(v) = body.network {
        active.network = Set(v);
    }
    if let Some(v) = body.enabled {
        active.enabled = Set(v);
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    Ok(Json(ActionResponse::from(active.update(&state.db).await?)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete, path = "/automation/actions/{id}", operation_id = "automation_delete_action", tag = "automation",
    params(("id" = String, Path)),
    responses((status = NO_CONTENT)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_action(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    automation_action::Entity::delete_by_id(id).exec(&state.db).await.map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Runs (shared by procedures, actions, repos, batches)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RunResponse {
    pub id: String,
    pub kind: String,
    pub procedure_id: Option<String>,
    pub action_id: Option<String>,
    pub repo_id: Option<String>,
    pub sync_id: Option<String>,
    pub job_id: Option<String>,
    pub status: String,
    pub stage_results: serde_json::Value,
    pub output: Option<String>,
    pub error: Option<String>,
    pub actor_user_id: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub created_at: String,
}

impl From<automation_run::Model> for RunResponse {
    fn from(m: automation_run::Model) -> Self {
        Self {
            id: m.id,
            kind: m.kind,
            procedure_id: m.procedure_id,
            action_id: m.action_id,
            repo_id: m.repo_id,
            sync_id: m.sync_id,
            job_id: m.job_id,
            status: m.status,
            stage_results: m.stage_results.unwrap_or(serde_json::Value::Null),
            output: m.output,
            error: m.error,
            actor_user_id: m.actor_user_id,
            started_at: ts_opt(&m.started_at),
            finished_at: ts_opt(&m.finished_at),
            created_at: ts(m.created_at),
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RunAccepted {
    pub run_id: String,
    pub job_id: String,
    pub status: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/procedures/{id}/run", operation_id = "automation_run_procedure", tag = "automation",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = RunAccepted)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_procedure(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<RunAccepted>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    if automation_procedure::Entity::find_by_id(id.clone()).one(&state.db).await?.is_none() {
        return Err(ApiError::NotFound(format!("procedure {id} not found")));
    }
    let (run_id, job_id) = oxploy_jobs::automation::enqueue_procedure(
        &state.db,
        &id,
        Some(&auth.user_id()),
        &state.config.data_dir,
        Some(&api_url(&state)),
    )
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok((StatusCode::ACCEPTED, Json(RunAccepted { run_id, job_id, status: "queued".into() })))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/actions/{id}/run", operation_id = "automation_run_action", tag = "automation",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = RunAccepted)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_action(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<RunAccepted>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    if automation_action::Entity::find_by_id(id.clone()).one(&state.db).await?.is_none() {
        return Err(ApiError::NotFound(format!("action {id} not found")));
    }
    let (run_id, job_id) = oxploy_jobs::automation::enqueue_action(
        &state.db,
        &id,
        Some(&auth.user_id()),
        &state.config.data_dir,
        Some(&api_url(&state)),
    )
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok((StatusCode::ACCEPTED, Json(RunAccepted { run_id, job_id, status: "queued".into() })))
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/runs", operation_id = "automation_list_runs", tag = "automation",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<RunResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_runs(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<RunResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let mut rows = Vec::new();
    for row in automation_run::Entity::find()
        .order_by_desc(automation_run::Column::CreatedAt)
        .all(&state.db)
        .await?
    {
        let org = crate::middleware::tenancy::automation_org(&state.db, &row).await?;
        if tenancy::sees_org(&auth, org.as_deref()) {
            rows.push(row);
        }
    }
    let total = rows.len();
    Ok(Json(PaginatedResponse::from_slice(
        rows.into_iter().map(RunResponse::from).collect(),
        &params,
        total,
    )))
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/runs/{id}", operation_id = "automation_get_run", tag = "automation",
    params(("id" = String, Path)),
    responses((status = OK, body = RunResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_run(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RunResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let model = automation_run::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("run {id} not found")))?;
    Ok(Json(RunResponse::from(model)))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/runs/{id}/cancel", operation_id = "automation_cancel_run", tag = "automation",
    params(("id" = String, Path)),
    responses((status = OK, body = RunResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn cancel_run(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RunResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    let cancelled = oxploy_jobs::automation::cancel_run(&state.db, &id)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if !cancelled {
        return Err(ApiError::NotFound(format!("run {id} not found")));
    }
    let model = automation_run::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("run vanished".into()))?;
    Ok(Json(RunResponse::from(model)))
}

// ---------------------------------------------------------------------------
// Batch actions by name pattern (AUT-002)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BatchRequest {
    #[garde(length(min = 1, max = 32))]
    pub kind: String,
    #[garde(length(min = 1, max = 255))]
    pub pattern: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BatchMatchResponse {
    pub id: String,
    pub name: String,
    pub app_name: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BatchPreviewResponse {
    pub matches: Vec<BatchMatchResponse>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/batch/preview", operation_id = "automation_batch_preview", tag = "automation",
    request_body = BatchRequest,
    responses((status = OK, body = BatchPreviewResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn batch_preview(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<BatchRequest>,
) -> Result<Json<BatchPreviewResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let matches = oxploy_jobs::automation::preview_batch(&state.db, &body.kind, &body.pattern)
        .await
        .map_err(|e| validation("kind", e.to_string()))?;
    Ok(Json(BatchPreviewResponse {
        matches: matches
            .into_iter()
            .map(|m| BatchMatchResponse { id: m.id, name: m.name, app_name: m.app_name })
            .collect(),
    }))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/batch/run", operation_id = "automation_batch_run", tag = "automation",
    request_body = BatchRequest,
    responses((status = ACCEPTED, body = RunAccepted)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn batch_run(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<BatchRequest>,
) -> Result<(StatusCode, Json<RunAccepted>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    // Preview first: a pattern that matches nothing runs nothing.
    let matches = oxploy_jobs::automation::preview_batch(&state.db, &body.kind, &body.pattern)
        .await
        .map_err(|e| validation("kind", e.to_string()))?;
    if matches.is_empty() {
        return Err(validation(
            "pattern",
            format!("no {} matches pattern '{}'", body.kind, body.pattern),
        ));
    }
    let (run_id, job_id) = oxploy_jobs::automation::enqueue_batch(
        &state.db,
        &body.kind,
        &body.pattern,
        Some(&auth.user_id()),
        &state.config.data_dir,
        Some(&api_url(&state)),
    )
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok((StatusCode::ACCEPTED, Json(RunAccepted { run_id, job_id, status: "queued".into() })))
}

// ---------------------------------------------------------------------------
// Automation schedules (AUT-004)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AutomationScheduleResponse {
    pub id: String,
    pub name: String,
    pub target_type: String,
    pub target_id: String,
    pub expression: String,
    pub cron_expression: String,
    pub timezone: String,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl AutomationScheduleResponse {
    fn from_model(m: automation_schedule::Model) -> Self {
        let tz_name = m.timezone.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| "UTC".into());
        let next = oxploy_jobs::automation_schedule::next_run(&m, chrono::Utc::now())
            .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, false));
        Self {
            id: m.id,
            name: m.name,
            target_type: m.target_type,
            target_id: m.target_id,
            expression: m.expression,
            cron_expression: m.cron_expression,
            timezone: tz_name,
            enabled: m.enabled,
            last_run_at: ts_opt(&m.last_run_at),
            next_run_at: next,
            created_at: ts(m.created_at),
            updated_at: ts(m.updated_at),
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateAutomationScheduleRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 32))]
    pub target_type: String,
    #[garde(length(min = 1, max = 255))]
    pub target_id: String,
    #[garde(length(min = 1, max = 255))]
    pub expression: String,
    #[garde(length(max = 64))]
    pub timezone: Option<String>,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateAutomationScheduleRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub expression: Option<String>,
    #[garde(length(max = 64))]
    pub timezone: Option<String>,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

async fn check_schedule_target(
    state: &AppState,
    target_type: &str,
    target_id: &str,
) -> Result<(), ApiError> {
    let found = match target_type {
        "procedure" => automation_procedure::Entity::find_by_id(target_id.to_owned())
            .one(&state.db)
            .await?
            .is_some(),
        "action" => automation_action::Entity::find_by_id(target_id.to_owned())
            .one(&state.db)
            .await?
            .is_some(),
        "repo" => automation_repo::Entity::find_by_id(target_id.to_owned())
            .one(&state.db)
            .await?
            .is_some(),
        other => {
            return Err(validation(
                "target_type",
                format!("unknown schedule target '{other}' (expected procedure, action or repo)"),
            ));
        }
    };
    if !found {
        return Err(ApiError::NotFound(format!("{target_type} {target_id} not found")));
    }
    Ok(())
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/schedules", operation_id = "automation_list_schedules", tag = "automation",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<AutomationScheduleResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_automation_schedules(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<AutomationScheduleResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let mut rows = Vec::new();
    for row in automation_schedule::Entity::find()
        .order_by_desc(automation_schedule::Column::CreatedAt)
        .all(&state.db)
        .await?
    {
        if tenancy::sees_org(&auth, row.organization_id.as_deref()) {
            rows.push(row);
        }
    }
    let total = rows.len();
    Ok(Json(PaginatedResponse::from_slice(
        rows.into_iter().map(AutomationScheduleResponse::from_model).collect(),
        &params,
        total,
    )))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/schedules", operation_id = "automation_create_schedule", tag = "automation",
    request_body = CreateAutomationScheduleRequest,
    responses((status = OK, body = AutomationScheduleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_automation_schedule(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateAutomationScheduleRequest>,
) -> Result<Json<AutomationScheduleResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let parsed = oxploy_jobs::automation_schedule::parse_schedule(&body.expression)
        .map_err(|e| validation("expression", e))?;
    if let Some(tz) = body.timezone.as_deref().filter(|s| !s.is_empty()) {
        oxploy_jobs::timezone::parse_timezone(tz).map_err(|e| validation("timezone", e))?;
    }
    check_schedule_target(&state, &body.target_type, &body.target_id).await?;
    let org = org_of(&auth, &state, None).await?;
    let now = OffsetDateTime::now_utc();
    let model = automation_schedule::Entity::insert(automation_schedule::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(Some(org)),
        name: Set(body.name),
        target_type: Set(body.target_type),
        target_id: Set(body.target_id),
        expression: Set(body.expression),
        cron_expression: Set(parsed.cron),
        timezone: Set(body.timezone.filter(|s| !s.is_empty())),
        enabled: Set(body.enabled.unwrap_or(true)),
        last_run_at: Set(None),
        created_by_user_id: Set(Some(auth.user_id())),
        created_at: Set(now),
        updated_at: Set(now),
    })
    .exec_with_returning(&state.db)
    .await?;
    Ok(Json(AutomationScheduleResponse::from_model(model)))
}

#[instrument(skip_all)]
#[utoipa::path(
    patch, path = "/automation/schedules/{id}", operation_id = "automation_update_schedule", tag = "automation",
    params(("id" = String, Path)), request_body = UpdateAutomationScheduleRequest,
    responses((status = OK, body = AutomationScheduleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_automation_schedule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateAutomationScheduleRequest>,
) -> Result<Json<AutomationScheduleResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let model = automation_schedule::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("automation schedule {id} not found")))?;
    let mut active: automation_schedule::ActiveModel = model.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(expression) = body.expression {
        let parsed = oxploy_jobs::automation_schedule::parse_schedule(&expression)
            .map_err(|e| validation("expression", e))?;
        active.expression = Set(expression);
        active.cron_expression = Set(parsed.cron);
    }
    if let Some(tz) = body.timezone {
        if !tz.is_empty() {
            oxploy_jobs::timezone::parse_timezone(&tz).map_err(|e| validation("timezone", e))?;
        }
        active.timezone = Set(Some(tz).filter(|s| !s.is_empty()));
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(enabled);
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    Ok(Json(AutomationScheduleResponse::from_model(active.update(&state.db).await?)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete, path = "/automation/schedules/{id}", operation_id = "automation_delete_schedule", tag = "automation",
    params(("id" = String, Path)),
    responses((status = NO_CONTENT)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_automation_schedule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    automation_schedule::Entity::delete_by_id(id).exec(&state.db).await.map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Repo resources (AUT-009)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RepoResponse {
    pub id: String,
    pub name: String,
    pub server_id: Option<String>,
    pub git_url: String,
    pub branch: Option<String>,
    pub repo_path: Option<String>,
    pub script: String,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub organization_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<automation_repo::Model> for RepoResponse {
    fn from(m: automation_repo::Model) -> Self {
        Self {
            id: m.id,
            name: m.name,
            server_id: m.server_id,
            git_url: m.git_url,
            branch: m.branch,
            repo_path: m.repo_path,
            script: m.script,
            enabled: m.enabled,
            last_run_at: ts_opt(&m.last_run_at),
            organization_id: m.organization_id,
            created_at: ts(m.created_at),
            updated_at: ts(m.updated_at),
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateRepoRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(length(min = 1, max = 2048))]
    pub git_url: String,
    #[garde(length(max = 255))]
    pub branch: Option<String>,
    #[garde(length(max = 1024))]
    pub repo_path: Option<String>,
    #[garde(length(max = 100_000))]
    pub script: String,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateRepoRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(length(min = 1, max = 2048))]
    pub git_url: Option<String>,
    #[garde(length(max = 255))]
    pub branch: Option<String>,
    #[garde(length(max = 1024))]
    pub repo_path: Option<String>,
    #[garde(length(max = 100_000))]
    pub script: Option<String>,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/repos", operation_id = "automation_list_repos", tag = "automation",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<RepoResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_repos(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<RepoResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let mut rows = Vec::new();
    for row in automation_repo::Entity::find()
        .order_by_desc(automation_repo::Column::CreatedAt)
        .all(&state.db)
        .await?
    {
        if tenancy::sees_org(&auth, row.organization_id.as_deref()) {
            rows.push(row);
        }
    }
    let total = rows.len();
    Ok(Json(PaginatedResponse::from_slice(
        rows.into_iter().map(RepoResponse::from).collect(),
        &params,
        total,
    )))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/repos", operation_id = "automation_create_repo", tag = "automation",
    request_body = CreateRepoRequest,
    responses((status = OK, body = RepoResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_repo(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRepoRequest>,
) -> Result<Json<RepoResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let org = org_of(&auth, &state, None).await?;
    let now = OffsetDateTime::now_utc();
    let model = automation_repo::Entity::insert(automation_repo::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(Some(org)),
        name: Set(body.name),
        server_id: Set(body.server_id.filter(|s| !s.is_empty())),
        git_url: Set(body.git_url),
        branch: Set(body.branch.filter(|s| !s.is_empty())),
        repo_path: Set(body.repo_path.filter(|s| !s.is_empty())),
        script: Set(body.script),
        enabled: Set(body.enabled.unwrap_or(true)),
        last_run_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    })
    .exec_with_returning(&state.db)
    .await?;
    Ok(Json(RepoResponse::from(model)))
}

#[instrument(skip_all)]
#[utoipa::path(
    patch, path = "/automation/repos/{id}", operation_id = "automation_update_repo", tag = "automation",
    params(("id" = String, Path)), request_body = UpdateRepoRequest,
    responses((status = OK, body = RepoResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_repo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateRepoRequest>,
) -> Result<Json<RepoResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let model = automation_repo::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("repo {id} not found")))?;
    let mut active: automation_repo::ActiveModel = model.into();
    if let Some(v) = body.name {
        active.name = Set(v);
    }
    if let Some(v) = body.server_id {
        active.server_id = Set(Some(v).filter(|s| !s.is_empty()));
    }
    if let Some(v) = body.git_url {
        active.git_url = Set(v);
    }
    if let Some(v) = body.branch {
        active.branch = Set(Some(v).filter(|s| !s.is_empty()));
    }
    if let Some(v) = body.repo_path {
        active.repo_path = Set(Some(v).filter(|s| !s.is_empty()));
    }
    if let Some(v) = body.script {
        active.script = Set(v);
    }
    if let Some(v) = body.enabled {
        active.enabled = Set(v);
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    Ok(Json(RepoResponse::from(active.update(&state.db).await?)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete, path = "/automation/repos/{id}", operation_id = "automation_delete_repo", tag = "automation",
    params(("id" = String, Path)),
    responses((status = NO_CONTENT)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_repo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    automation_repo::Entity::delete_by_id(id).exec(&state.db).await.map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/repos/{id}/run", operation_id = "automation_run_repo", tag = "automation",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = RunAccepted)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_repo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<RunAccepted>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    if automation_repo::Entity::find_by_id(id.clone()).one(&state.db).await?.is_none() {
        return Err(ApiError::NotFound(format!("repo {id} not found")));
    }
    let (run_id, job_id) = oxploy_jobs::automation::enqueue_repo(
        &state.db,
        &id,
        Some(&auth.user_id()),
        &state.config.data_dir,
    )
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok((StatusCode::ACCEPTED, Json(RunAccepted { run_id, job_id, status: "queued".into() })))
}

// ---------------------------------------------------------------------------
// Resource syncs (AUT-005..007)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SyncResponse {
    pub id: String,
    pub name: String,
    pub source_type: String,
    pub git_url: Option<String>,
    pub branch: Option<String>,
    pub repo_path: Option<String>,
    pub server_id: Option<String>,
    pub toml_text: Option<String>,
    pub auto_apply: bool,
    pub delete_enabled: bool,
    pub pending_diff: serde_json::Value,
    pub last_applied_at: Option<String>,
    pub organization_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<resource_sync::Model> for SyncResponse {
    fn from(m: resource_sync::Model) -> Self {
        Self {
            id: m.id,
            name: m.name,
            source_type: m.source_type,
            git_url: m.git_url,
            branch: m.branch,
            repo_path: m.repo_path,
            server_id: m.server_id,
            toml_text: m.toml_text,
            auto_apply: m.auto_apply,
            delete_enabled: m.delete_enabled,
            pending_diff: m.pending_diff.unwrap_or(serde_json::Value::Null),
            last_applied_at: ts_opt(&m.last_applied_at),
            organization_id: m.organization_id,
            created_at: ts(m.created_at),
            updated_at: ts(m.updated_at),
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateSyncRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 32))]
    pub source_type: String,
    #[garde(length(max = 2048))]
    pub git_url: Option<String>,
    #[garde(length(max = 255))]
    pub branch: Option<String>,
    #[garde(length(max = 1024))]
    pub repo_path: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(length(max = 2_000_000))]
    pub toml_text: Option<String>,
    #[garde(skip)]
    pub auto_apply: Option<bool>,
    #[garde(skip)]
    pub delete_enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateSyncRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(min = 1, max = 32))]
    pub source_type: Option<String>,
    #[garde(length(max = 2048))]
    pub git_url: Option<String>,
    #[garde(length(max = 255))]
    pub branch: Option<String>,
    #[garde(length(max = 1024))]
    pub repo_path: Option<String>,
    #[garde(skip)]
    pub server_id: Option<String>,
    #[garde(length(max = 2_000_000))]
    pub toml_text: Option<String>,
    #[garde(skip)]
    pub auto_apply: Option<bool>,
    #[garde(skip)]
    pub delete_enabled: Option<bool>,
}

fn check_sync_source(
    source_type: &str,
    git_url: &Option<String>,
    toml_text: &Option<String>,
) -> Result<(), ApiError> {
    match source_type {
        "git" => {
            if git_url.as_deref().is_none_or(|s| s.trim().is_empty()) {
                return Err(validation("git_url", "a git sync needs git_url".into()));
            }
            Ok(())
        }
        "ui" => {
            let text = toml_text.as_deref().unwrap_or("");
            oxploy_jobs::automation_config::parse_document(text)
                .map_err(|e| validation("toml_text", e.to_string()))?;
            Ok(())
        }
        other => Err(validation(
            "source_type",
            format!("unknown sync source '{other}' (expected git or ui)"),
        )),
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/syncs", operation_id = "automation_list_syncs", tag = "automation",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<SyncResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_syncs(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<SyncResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let mut rows = Vec::new();
    for row in resource_sync::Entity::find()
        .order_by_desc(resource_sync::Column::CreatedAt)
        .all(&state.db)
        .await?
    {
        if tenancy::sees_org(&auth, row.organization_id.as_deref()) {
            rows.push(row);
        }
    }
    let total = rows.len();
    Ok(Json(PaginatedResponse::from_slice(
        rows.into_iter().map(SyncResponse::from).collect(),
        &params,
        total,
    )))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/syncs", operation_id = "automation_create_sync", tag = "automation",
    request_body = CreateSyncRequest,
    responses((status = OK, body = SyncResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_sync(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSyncRequest>,
) -> Result<Json<SyncResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    check_sync_source(&body.source_type, &body.git_url, &body.toml_text)?;
    let org = org_of(&auth, &state, None).await?;
    let now = OffsetDateTime::now_utc();
    let model = resource_sync::Entity::insert(resource_sync::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(Some(org)),
        name: Set(body.name),
        source_type: Set(body.source_type),
        git_url: Set(body.git_url.filter(|s| !s.is_empty())),
        branch: Set(body.branch.filter(|s| !s.is_empty())),
        repo_path: Set(body.repo_path.filter(|s| !s.is_empty())),
        server_id: Set(body.server_id.filter(|s| !s.is_empty())),
        toml_text: Set(body.toml_text),
        auto_apply: Set(body.auto_apply.unwrap_or(false)),
        delete_enabled: Set(body.delete_enabled.unwrap_or(false)),
        pending_diff: Set(None),
        last_applied_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    })
    .exec_with_returning(&state.db)
    .await?;
    Ok(Json(SyncResponse::from(model)))
}

#[instrument(skip_all)]
#[utoipa::path(
    patch, path = "/automation/syncs/{id}", operation_id = "automation_update_sync", tag = "automation",
    params(("id" = String, Path)), request_body = UpdateSyncRequest,
    responses((status = OK, body = SyncResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_sync(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSyncRequest>,
) -> Result<Json<SyncResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let model = resource_sync::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("sync {id} not found")))?;
    // Validate the would-be source as a whole, so a patch cannot leave a
    // git sync without a URL or a ui sync with unparseable TOML.
    let source_type = body.source_type.clone().unwrap_or_else(|| model.source_type.clone());
    let git_url = body.git_url.clone().or_else(|| model.git_url.clone());
    let toml_text = body.toml_text.clone().or_else(|| model.toml_text.clone());
    check_sync_source(&source_type, &git_url, &toml_text)?;
    let mut active: resource_sync::ActiveModel = model.into();
    if let Some(v) = body.name {
        active.name = Set(v);
    }
    if let Some(v) = body.source_type {
        active.source_type = Set(v);
    }
    if let Some(v) = body.git_url {
        active.git_url = Set(Some(v).filter(|s| !s.is_empty()));
    }
    if let Some(v) = body.branch {
        active.branch = Set(Some(v).filter(|s| !s.is_empty()));
    }
    if let Some(v) = body.repo_path {
        active.repo_path = Set(Some(v).filter(|s| !s.is_empty()));
    }
    if let Some(v) = body.server_id {
        active.server_id = Set(Some(v).filter(|s| !s.is_empty()));
    }
    if let Some(v) = body.toml_text {
        active.toml_text = Set(Some(v));
    }
    if let Some(v) = body.auto_apply {
        active.auto_apply = Set(v);
    }
    if let Some(v) = body.delete_enabled {
        active.delete_enabled = Set(v);
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    Ok(Json(SyncResponse::from(active.update(&state.db).await?)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete, path = "/automation/syncs/{id}", operation_id = "automation_delete_sync", tag = "automation",
    params(("id" = String, Path)),
    responses((status = NO_CONTENT)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_sync(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    resource_sync::Entity::delete_by_id(id).exec(&state.db).await.map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SyncPreviewResponse {
    pub diff: serde_json::Value,
    pub applied: bool,
}

#[allow(clippy::large_futures)]
#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/syncs/{id}/preview", operation_id = "automation_sync_preview", tag = "automation",
    params(("id" = String, Path)),
    responses((status = OK, body = SyncPreviewResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn preview_sync(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SyncPreviewResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    let sync = resource_sync::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("sync {id} not found")))?;
    let diff =
        oxploy_jobs::automation_sync::compute_preview(&state.db, &sync, &state.config.data_dir)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let applied = if sync.auto_apply {
        let fresh = resource_sync::Entity::find_by_id(id.clone())
            .one(&state.db)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("sync {id} not found")))?;
        let opts = oxploy_jobs::automation_config::ApplyOptions {
            organization_id: fresh.organization_id.clone(),
            owner_user_id: auth.user_id(),
        };
        oxploy_jobs::automation_sync::apply_sync(&state.db, &fresh, &opts, &state.config.data_dir)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        true
    } else {
        false
    };
    Ok(Json(SyncPreviewResponse { diff: serde_json::to_value(&diff).unwrap_or_default(), applied }))
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SyncApplyResponse {
    pub applied: serde_json::Value,
}

#[allow(clippy::large_futures)]
#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/syncs/{id}/apply", operation_id = "automation_sync_apply", tag = "automation",
    params(("id" = String, Path)),
    responses((status = OK, body = SyncApplyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn apply_sync(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SyncApplyResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    let sync = resource_sync::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("sync {id} not found")))?;
    let opts = oxploy_jobs::automation_config::ApplyOptions {
        organization_id: sync.organization_id.clone(),
        owner_user_id: auth.user_id(),
    };
    let report =
        oxploy_jobs::automation_sync::apply_sync(&state.db, &sync, &opts, &state.config.data_dir)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(SyncApplyResponse { applied: serde_json::to_value(&report).unwrap_or_default() }))
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SyncCommitBackResponse {
    pub commit: String,
}

#[allow(clippy::large_futures)]
#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/syncs/{id}/commit-back", operation_id = "automation_sync_commit_back", tag = "automation",
    params(("id" = String, Path)),
    responses((status = OK, body = SyncCommitBackResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn commit_back_sync(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SyncCommitBackResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    let sync = resource_sync::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("sync {id} not found")))?;
    let commit =
        oxploy_jobs::automation_sync::commit_back(&state.db, &sync, &state.config.data_dir)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(SyncCommitBackResponse { commit }))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/syncs/{id}/run", operation_id = "automation_sync_run", tag = "automation",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = RunAccepted)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_sync(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<RunAccepted>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    if resource_sync::Entity::find_by_id(id.clone()).one(&state.db).await?.is_none() {
        return Err(ApiError::NotFound(format!("sync {id} not found")));
    }
    let run_id = generate_id();
    let payload = oxploy_jobs::automation_sync::SyncJob {
        sync_id: id.clone(),
        mode: "run".into(),
        data_dir: state.config.data_dir.clone(),
    };
    let job = oxploy_jobs::queue::enqueue(
        &state.db,
        oxploy_jobs::queue::NewJob::new(
            oxploy_infra::db::entities::enums::JobKind::AutomationSync,
            &payload,
            None,
            if auth.auth_context().is_api_key {
                oxploy_jobs::queue::Actor::ApiKey(auth.user_id())
            } else {
                oxploy_jobs::queue::Actor::User(auth.user_id())
            },
        )
        .map_err(ApiError::from)?,
    )
    .await
    .map_err(ApiError::from)?;
    let _ = run_id;
    Ok((
        StatusCode::ACCEPTED,
        Json(RunAccepted { run_id: job.id.clone(), job_id: job.id, status: "queued".into() }),
    ))
}

// ---------------------------------------------------------------------------
// Signed webhooks (AUT-010)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WebhookResponse {
    pub id: String,
    pub name: String,
    pub target_type: String,
    pub target_id: String,
    pub branch_filter: Option<String>,
    pub enabled: bool,
    pub trigger_path: String,
    pub organization_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// The signing secret; present only on the create answer, which shows it once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

impl From<automation_webhook::Model> for WebhookResponse {
    fn from(m: automation_webhook::Model) -> Self {
        Self {
            id: m.id.clone(),
            name: m.name,
            target_type: m.target_type,
            target_id: m.target_id,
            branch_filter: m.branch_filter,
            enabled: m.enabled,
            trigger_path: format!("/api/v1/automation-webhooks/{}/trigger", m.id),
            organization_id: m.organization_id,
            created_at: ts(m.created_at),
            updated_at: ts(m.updated_at),
            secret: None,
        }
    }
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateWebhookRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 32))]
    pub target_type: String,
    #[garde(length(min = 1, max = 255))]
    pub target_id: String,
    #[garde(length(max = 255))]
    pub branch_filter: Option<String>,
    /// The signing secret; generated when omitted and shown once.
    #[garde(length(min = 8, max = 512))]
    pub secret: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/automation/webhooks", operation_id = "automation_list_webhooks", tag = "automation",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<WebhookResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_webhooks(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<WebhookResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    let mut rows = Vec::new();
    for row in automation_webhook::Entity::find()
        .order_by_desc(automation_webhook::Column::CreatedAt)
        .all(&state.db)
        .await?
    {
        if tenancy::sees_org(&auth, row.organization_id.as_deref()) {
            rows.push(row);
        }
    }
    let total = rows.len();
    Ok(Json(PaginatedResponse::from_slice(
        rows.into_iter().map(WebhookResponse::from).collect(),
        &params,
        total,
    )))
}

#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation/webhooks", operation_id = "automation_create_webhook", tag = "automation",
    request_body = CreateWebhookRequest,
    responses((status = OK, body = WebhookResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_webhook(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateWebhookRequest>,
) -> Result<Json<WebhookResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    match body.target_type.as_str() {
        "procedure" | "action" | "repo" | "application" | "compose" => {}
        other => {
            return Err(validation(
                "target_type",
                format!(
                    "unknown webhook target '{other}' (expected procedure, action, repo, application or compose)"
                ),
            ));
        }
    }
    let secret = match &body.secret {
        Some(s) => s.clone(),
        None => oxploy_auth::api_key::generate_api_key("whsec").map_err(|e| {
            ApiError::Internal(format!("failed to generate the webhook secret: {e}"))
        })?,
    };
    let encrypted = crate::crypto::encrypt_value(state.encryption_key.as_deref(), &secret)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let org = org_of(&auth, &state, None).await?;
    let now = OffsetDateTime::now_utc();
    let model = automation_webhook::Entity::insert(automation_webhook::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(Some(org)),
        name: Set(body.name),
        target_type: Set(body.target_type),
        target_id: Set(body.target_id),
        secret_encrypted: Set(encrypted),
        branch_filter: Set(body.branch_filter.filter(|s| !s.is_empty())),
        enabled: Set(true),
        created_at: Set(now),
        updated_at: Set(now),
    })
    .exec_with_returning(&state.db)
    .await?;
    let mut response = WebhookResponse::from(model);
    response.secret = Some(secret);
    Ok(Json(response))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete, path = "/automation/webhooks/{id}", operation_id = "automation_delete_webhook", tag = "automation",
    params(("id" = String, Path)),
    responses((status = NO_CONTENT)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_webhook(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    automation_webhook::Entity::delete_by_id(id).exec(&state.db).await.map_err(ApiError::from)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The branch a webhook payload names, where it names one: `branch`, a
/// GitHub-style `ref` (`refs/heads/main`), or a pull request head.
fn payload_branch(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    if let Some(branch) = value.get("branch").and_then(serde_json::Value::as_str) {
        return Some(branch.to_owned());
    }
    if let Some(r#ref) = value.get("ref").and_then(serde_json::Value::as_str) {
        return Some(r#ref.strip_prefix("refs/heads/").unwrap_or(r#ref).to_owned());
    }
    if let Some(branch) = value
        .get("pull_request")
        .and_then(|pr| pr.get("head"))
        .and_then(|head| head.get("ref"))
        .and_then(serde_json::Value::as_str)
    {
        return Some(branch.to_owned());
    }
    None
}

/// POST /automation-webhooks/{id}/trigger — the public signed webhook.
///
/// The signature is an HMAC-SHA256 of the raw body under the webhook's
/// secret, sent as `x-oxploy-signature: sha256=<hex>` (the GitHub
/// `x-hub-signature-256` spelling works too). A bad or missing
/// signature is a 401 and nothing runs. A delivery whose branch does
/// not match the webhook's branch filter is answered 200 ignored and
/// nothing runs. A matching delivery enqueues the target and answers
/// with the run it started.
#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/automation-webhooks/{id}/trigger", operation_id = "automation_webhook_trigger", tag = "automation",
    params(("id" = String, Path)),
    responses((status = OK, body = serde_json::Value)),
)]
pub async fn trigger_webhook(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    let webhook = automation_webhook::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("webhook {id} not found")))?;
    if !webhook.enabled {
        return Err(ApiError::Forbidden("this webhook is disabled".into()));
    }
    let secret =
        crate::crypto::decrypt_value(state.encryption_key.as_deref(), &webhook.secret_encrypted)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let signature = headers
        .get("x-oxploy-signature")
        .or_else(|| headers.get("x-hub-signature-256"))
        .and_then(|v| v.to_str().ok());
    let signed = signature.is_some_and(|s| {
        oxploy_providers::webhook::hmac_signature_matches(
            s,
            &secret,
            &body,
            oxploy_providers::webhook::SignatureHash::Sha256,
        )
    });
    if !signed {
        // 401 (P20.S06 acceptance): ApiError::Unauthorized is the 401.
        return Err(ApiError::Unauthorized);
    }

    if let Some(filter) = webhook.branch_filter.as_deref().filter(|s| !s.is_empty())
        && let Some(branch) = payload_branch(&body)
        && branch != filter
    {
        return Ok(Json(serde_json::json!({
            "ignored": true,
            "reason": format!("branch '{branch}' does not match the filter '{filter}'"),
            "webhook_id": webhook.id,
        })));
    }

    let actor = oxploy_jobs::queue::Actor::Webhook(webhook.id.clone());
    let (run_id, job_id): (Option<String>, String) = match webhook.target_type.as_str() {
        "procedure" => {
            let (run, job) = oxploy_jobs::automation::enqueue_procedure(
                &state.db,
                &webhook.target_id,
                None,
                &state.config.data_dir,
                Some(&api_url(&state)),
            )
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
            (Some(run), job)
        }
        "action" => {
            let (run, job) = oxploy_jobs::automation::enqueue_action(
                &state.db,
                &webhook.target_id,
                None,
                &state.config.data_dir,
                Some(&api_url(&state)),
            )
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
            (Some(run), job)
        }
        "repo" => {
            let (run, job) = oxploy_jobs::automation::enqueue_repo(
                &state.db,
                &webhook.target_id,
                None,
                &state.config.data_dir,
            )
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
            (Some(run), job)
        }
        "application" => {
            let app = oxploy_infra::db::services::core::find_application_by_id(
                &state.db,
                &webhook.target_id,
            )
            .await?
            .ok_or_else(|| {
                ApiError::NotFound(format!("application {} not found", webhook.target_id))
            })?;
            let enqueued =
                super::application::enqueue_application_deploy(&state, &app, actor).await?;
            (Some(enqueued.deployment_id), enqueued.job_ids.into_iter().next().unwrap_or_default())
        }
        "compose" => {
            let service = oxploy_domain::service_dependency::ServiceRef::new(
                oxploy_domain::transfer::TransferResourceKind::Compose,
                webhook.target_id.clone(),
            );
            let (deployment_id, job) = oxploy_jobs::dependencies::queue_dependent(
                &state.db,
                &state.config.data_dir,
                &service,
                &[],
                actor,
            )
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
            (Some(deployment_id), job)
        }
        other => {
            return Err(ApiError::Internal(format!("webhook target '{other}' is not runnable")));
        }
    };

    Ok(Json(serde_json::json!({
        "ignored": false,
        "webhook_id": webhook.id,
        "target_type": webhook.target_type,
        "target_id": webhook.target_id,
        "run_id": run_id,
        "job_id": job_id,
        "status": "queued",
    })))
}

// ---------------------------------------------------------------------------
// Config as code: export / import / copy (AUT-008, AUT-011)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ExportRequest {
    pub organization_id: Option<String>,
    pub all: Option<bool>,
    pub resources: Option<Vec<ExportRef>>,
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportRef {
    #[serde(rename = "type")]
    pub resource_type: String,
    pub id: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ExportResponse {
    pub version: u32,
    pub toml: String,
    pub resources: usize,
}

#[allow(clippy::large_futures)]
#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/config/export", operation_id = "automation_config_export", tag = "automation",
    request_body = ExportRequest,
    responses((status = OK, body = ExportResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn export_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ExportRequest>,
) -> Result<Json<ExportResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    let requested = body.resources.as_ref().filter(|r| !r.is_empty());
    let entries = if !body.all.unwrap_or(false)
        && let Some(resources) = requested
    {
        let mut out = Vec::new();
        for r in resources {
            out.push(
                oxploy_jobs::automation_config::export_entry(&state.db, &r.resource_type, &r.id)
                    .await
                    .map_err(|e| match e {
                        oxploy_jobs::automation_config::ConfigError::NotFound { .. } => {
                            ApiError::NotFound(format!("{} {} not found", r.resource_type, r.id))
                        }
                        oxploy_jobs::automation_config::ConfigError::Unsupported(t) => {
                            validation("resources", format!("unsupported resource type '{t}'"))
                        }
                        other => ApiError::Internal(other.to_string()),
                    })?,
            );
        }
        out
    } else {
        let org = body.organization_id.as_deref().filter(|s| !s.is_empty()).map(|id| id.to_owned());
        oxploy_jobs::automation_config::export_all(&state.db, org.as_deref())
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?
    };
    let doc = oxploy_domain::automation::ResourceDocument::new(entries);
    let version = doc.version;
    let count = doc.resources.len();
    let toml = oxploy_jobs::automation_config::document_to_toml(&doc)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(ExportResponse { version, toml, resources: count }))
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ImportRequest {
    #[garde(length(min = 1, max = 2_000_000))]
    pub toml: String,
    #[garde(length(max = 128))]
    pub organization_id: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ImportResponse {
    pub applied: serde_json::Value,
}

#[allow(clippy::large_futures)]
#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/config/import", operation_id = "automation_config_import", tag = "automation",
    request_body = ImportRequest,
    responses((status = OK, body = ImportResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ImportRequest>,
) -> Result<Json<ImportResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let doc = oxploy_jobs::automation_config::parse_document(&body.toml)
        .map_err(|e| validation("toml", e.to_string()))?;
    let org = org_of(&auth, &state, body.organization_id.as_deref()).await?;
    let opts = oxploy_jobs::automation_config::ApplyOptions {
        organization_id: Some(org),
        owner_user_id: auth.user_id(),
    };
    let report = oxploy_jobs::automation_config::apply_document(&state.db, &doc, &opts).await;
    Ok(Json(ImportResponse { applied: serde_json::to_value(&report).unwrap_or_default() }))
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CopyRequest {
    #[garde(length(min = 1, max = 64))]
    pub resource_type: String,
    #[garde(length(min = 1, max = 255))]
    pub id: String,
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 128))]
    pub organization_id: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CopyResponse {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub resource_type: String,
}

#[allow(clippy::large_futures)]
#[instrument(skip_all)]
#[utoipa::path(
    post, path = "/config/copy", operation_id = "automation_config_copy", tag = "automation",
    request_body = CopyRequest,
    responses((status = OK, body = CopyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn copy_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CopyRequest>,
) -> Result<Json<CopyResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Automation)?;
    tenancy::require_operator(&auth, &state.db).await?;
    body.validate()?;
    let org = org_of(&auth, &state, body.organization_id.as_deref()).await?;
    let opts = oxploy_jobs::automation_config::ApplyOptions {
        organization_id: Some(org),
        owner_user_id: auth.user_id(),
    };
    let (id, name) = oxploy_jobs::automation_config::copy_resource(
        &state.db,
        &body.resource_type,
        &body.id,
        body.name.as_deref(),
        &opts,
    )
    .await
    .map_err(|e| match e {
        oxploy_jobs::automation_config::ConfigError::NotFound { .. } => {
            ApiError::NotFound(format!("{} {} not found", body.resource_type, body.id))
        }
        oxploy_jobs::automation_config::ConfigError::Unsupported(t) => {
            validation("resource_type", format!("unsupported resource type '{t}'"))
        }
        other => ApiError::Internal(other.to_string()),
    })?;
    Ok(Json(CopyResponse { id, name, resource_type: body.resource_type }))
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ConfigTypesResponse {
    pub types: Vec<String>,
    pub version: u32,
}

#[instrument(skip_all)]
#[utoipa::path(
    get, path = "/config/types", operation_id = "automation_config_types", tag = "automation",
    responses((status = OK, body = ConfigTypesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn config_types(auth: AuthUser) -> Result<Json<ConfigTypesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Automation)?;
    Ok(Json(ConfigTypesResponse {
        types: oxploy_jobs::automation_config::CONFIG_RESOURCE_TYPES
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
        version: oxploy_domain::automation::RESOURCE_TOML_VERSION,
    }))
}

// Keep the trigger handler reachable from the IntoResponse import when
// only its JSON answers are used.
#[allow(dead_code)]
fn _unused(_: &dyn IntoResponse) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// P20.S04 acceptance: export followed by import on an empty panel
    /// recreates the same (non-secret) resources, and no secret value
    /// appears in any export.
    #[tokio::test]
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::large_futures)]
    async fn toml_roundtrip_export_import_recreates_resources_without_secrets() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::{
            ApplicationStatus, BuildType, CertificateType, SourceType,
        };
        use oxploy_infra::db::services::core as core_svc;
        use sea_orm::{ColumnTrait as _, EntityTrait as _, QueryFilter as _};

        let db = oxploy_test_support::db::create_test_db().await;
        oxploy_test_support::fixtures::seed_user_org(&db, "user-rt", "org-rt").await.unwrap();
        let project =
            core_svc::create_project(&db, "Roundtrip".into(), "org-rt".into()).await.unwrap();
        let environment =
            core_svc::create_environment(&db, "production".into(), project.project_id.clone())
                .await
                .unwrap();
        let app = core_svc::find_all_applications(&db).await.unwrap();
        assert_eq!(app, [] as [oxploy_infra::db::entities::application::Model; 0]);
        let created = core_svc::create_application(
            &db,
            "Payments".into(),
            "payments".into(),
            environment.environment_id.clone(),
        )
        .await
        .unwrap();
        // Seed a secret-bearing app: env with a password line, a build secret.
        let mut active: oxploy_infra::db::entities::application::ActiveModel =
            created.clone().into();
        active.env = Set(Some("PUBLIC=1\nDB_PASSWORD=hunter2-secret\nPLAIN=ok".into()));
        active.build_secrets = Set(Some("BUILD_SECRET=topsecret-value".into()));
        active.docker_image = Set(Some("nginx:1.27".into()));
        active.source_type = Set(SourceType::Docker);
        active.build_type = Set(BuildType::Dockerfile);
        active.application_status = Set(ApplicationStatus::Idle);
        let _ = CertificateType::None;
        active.update(&db).await.unwrap();

        let entries =
            oxploy_jobs::automation_config::export_all(&db, Some("org-rt")).await.unwrap();
        let doc = oxploy_domain::automation::ResourceDocument::new(entries);
        let text = oxploy_jobs::automation_config::document_to_toml(&doc).unwrap();
        assert!(!text.contains("hunter2-secret"), "export leaks a secret: {text}");
        assert!(!text.contains("topsecret-value"), "export leaks a build secret: {text}");
        assert!(text.contains("oxploy-secret://"), "export carries references: {text}");

        // Import into a second, empty schema.
        let db2 = oxploy_test_support::db::create_test_db().await;
        oxploy_test_support::fixtures::seed_user_org(&db2, "user-rt2", "org-other").await.unwrap();
        let parsed = oxploy_jobs::automation_config::parse_document(&text).unwrap();
        let report = oxploy_jobs::automation_config::apply_document(
            &db2,
            &parsed,
            &oxploy_jobs::automation_config::ApplyOptions {
                organization_id: Some("org-other".into()),
                owner_user_id: "user-rt2".into(),
            },
        )
        .await;
        assert!(report.errors.is_empty(), "import errors: {:?}", report.errors);
        assert!(
            report.created.iter().any(|(t, _, _)| t == "application"),
            "application recreated: {report:?}"
        );
        let recreated = oxploy_infra::db::entities::application::Entity::find()
            .filter(oxploy_infra::db::entities::application::Column::AppName.eq("payments"))
            .one(&db2)
            .await
            .unwrap()
            .expect("the payments application was recreated");
        assert_eq!(recreated.docker_image.as_deref(), Some("nginx:1.27"));
        assert_eq!(
            recreated.application_status,
            ApplicationStatus::Idle,
            "a recreated resource starts idle"
        );
        assert!(
            recreated.env.as_deref().is_none_or(|e| !e.contains("hunter2-secret")),
            "no secret value crossed over"
        );
        assert!(!report.secret_refs_skipped.is_empty(), "skipped secrets are reported");

        // Copy: a fresh, idle resource under a new name.
        let opts = oxploy_jobs::automation_config::ApplyOptions {
            organization_id: Some("org-rt".into()),
            owner_user_id: "user-rt".into(),
        };
        let (copy_id, copy_name) = oxploy_jobs::automation_config::copy_resource(
            &db,
            "application",
            &created.application_id,
            Some("payments-copy".into()),
            &opts,
        )
        .await
        .unwrap();
        assert_eq!(copy_name, "payments-copy");
        let copy = oxploy_infra::db::entities::application::Entity::find_by_id(copy_id)
            .one(&db)
            .await
            .unwrap()
            .expect("the copy exists");
        assert_eq!(copy.app_name, "payments-copy");
        assert_eq!(
            copy.application_status,
            ApplicationStatus::Idle,
            "a copy starts with no running state"
        );
    }

    /// P20.S05 acceptance, diff half: a diff lists creates, updates and
    /// deletes; applying it makes a second diff empty; a resource not
    /// in the file survives while deletes are off.
    #[tokio::test]
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::large_futures)]
    async fn sync_diff_apply_then_empty_and_survivor() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::services::core as core_svc;
        let db = oxploy_test_support::db::create_test_db().await;
        oxploy_test_support::fixtures::seed_user_org(&db, "user-sync", "org-sync").await.unwrap();
        let project =
            core_svc::create_project(&db, "SyncProj".into(), "org-sync".into()).await.unwrap();
        let environment =
            core_svc::create_environment(&db, "production".into(), project.project_id.clone())
                .await
                .unwrap();
        // A survivor that is not in the desired document.
        let survivor = core_svc::create_application(
            &db,
            "Survivor".into(),
            "survivor".into(),
            environment.environment_id.clone(),
        )
        .await
        .unwrap();
        let _ = survivor;

        let desired_toml = r#"
version = 1
[[resources]]
type = "application"
name = "desired-app"
[resources.fields]
name = "Desired"
app_name = "desired-app"
docker_image = "redis:7"
environment_name = "production"
project_name = "SyncProj"
organization_name = "Test Org"
"#;
        let doc = oxploy_jobs::automation_config::parse_document(desired_toml).unwrap();
        let opts = oxploy_jobs::automation_config::ApplyOptions {
            organization_id: Some("org-sync".into()),
            owner_user_id: "user-sync".into(),
        };
        let report = oxploy_jobs::automation_config::apply_document(&db, &doc, &opts).await;
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.created.iter().any(|(_, n, _)| n == "desired-app"));

        // Second diff against the panel is empty for the desired resource.
        let existing =
            oxploy_jobs::automation_config::export_all(&db, Some("org-sync")).await.unwrap();
        let diff = oxploy_domain::automation::compute_diff(&doc.resources, &existing, false);
        assert!(
            diff.creates.is_empty() && diff.updates.is_empty(),
            "second diff not empty: {diff:?}"
        );
        assert!(diff.deletes.is_empty(), "deletes off by default");
        // The survivor is still there.
        let survivor_row =
            oxploy_infra::db::services::core::find_application_by_id(&db, &survivor.application_id)
                .await
                .unwrap();
        assert!(
            survivor_row.is_some(),
            "a resource not in the file survives while deletes are off"
        );
    }
}
