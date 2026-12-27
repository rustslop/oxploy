//! The task history and saved tasks (JOB-017, JOB-018, P02.S08).
//!
//! A task is a job of the queue in any state. [`list_tasks`], [`get_task`]
//! and [`cancel_task`] read the `job` table through `oxploy_jobs::tasks`;
//! none of them shows a payload, which can hold secrets.
//!
//! A saved task is a [`task_template`] row: a job kind and the id of the one
//! thing that kind acts on. [`run_template`] starts it the way the manual
//! route of its kind does, so the job it puts on the queue, and the actor the
//! history records, are the same.

use crate::routers::ownership;
use axum::Json;
use axum::extract::{Path, Query, State};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
use oxploy_infra::db::entities::task_template;
use oxploy_infra::db::entities::{backup, deployment, job};
use oxploy_infra::db::services::core::generate_id;
use sea_orm::{ActiveModelTrait, EntityTrait, ModelTrait, QueryOrder, Set};
use sea_orm::{ColumnTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;

/// Query of `GET /tasks`. A field that is set must match; a field left empty
/// matches every task.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct TaskQuery {
    /// Only tasks in this state: `queued`, `running`, `cancel_requested`,
    /// `done`, `failed`, `cancelled` or `interrupted`.
    pub status: Option<String>,
    /// Only tasks of this kind, as [`JobKind`] names it.
    pub kind: Option<String>,
    /// The server the work runs on.
    pub server_id: Option<String>,
    /// Only tasks whose target contains this text.
    pub target: Option<String>,
    /// Only tasks started by this user, application, provider or schedule.
    pub actor_id: Option<String>,
    /// Page, from 1.
    pub page: Option<u64>,
    /// Tasks per page, at most 200.
    pub per_page: Option<u64>,
}

fn one_status(name: &str) -> Result<JobStatus, ApiError> {
    serde_json::from_value::<JobStatus>(serde_json::Value::String(name.to_owned()))
        .map_err(|_| ApiError::BadRequest(format!("unknown task status {name}")))
}

fn one_kind(name: &str) -> Result<JobKind, ApiError> {
    serde_json::from_value::<JobKind>(serde_json::Value::String(name.to_owned()))
        .map_err(|_| ApiError::BadRequest(format!("unknown task kind {name}")))
}

/// `GET /tasks`: the task history, newest first.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/tasks",
    operation_id = "task_list_tasks",
    tag = "task",
    params(TaskQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_tasks(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<TaskQuery>,
) -> Result<Json<PaginatedResponse<oxploy_jobs::tasks::Task>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let status = query.status.as_deref().map(one_status).transpose()?;
    let kind = query.kind.as_deref().map(one_kind).transpose()?;
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(50).clamp(1, 200);
    let statuses: Vec<JobStatus> = status.into_iter().collect();
    let kinds: Vec<JobKind> = kind.into_iter().collect();
    if !crate::tenancy::is_operator(&auth, &state.db).await? {
        return visible_tasks(
            &auth,
            &state,
            oxploy_jobs::tasks::TaskFilter {
                server_id: query.server_id.as_deref(),
                target: query.target.as_deref(),
                actor_id: query.actor_id.as_deref(),
                kinds: &kinds,
                statuses: &statuses,
            },
            page,
            per_page,
        )
        .await;
    }
    let tasks = oxploy_jobs::tasks::list(
        &state.db,
        oxploy_jobs::tasks::TaskFilter {
            server_id: query.server_id.as_deref(),
            target: query.target.as_deref(),
            actor_id: query.actor_id.as_deref(),
            kinds: &kinds,
            statuses: &statuses,
        },
        page,
        per_page,
    )
    .await?;
    let params = PaginationParams {
        page: usize::try_from(page).unwrap_or(1),
        per_page: usize::try_from(per_page).unwrap_or(50),
    };
    let total = usize::try_from(tasks.total).unwrap_or(usize::MAX);
    Ok(Json(PaginatedResponse::new(tasks.data, &params, total)))
}

/// `GET /tasks/{id}`: one task.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/tasks/{id}",
    operation_id = "task_get_task",
    tag = "task",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_task(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<oxploy_jobs::tasks::Task>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    require_task(&auth, &state.db, &id, Action::Read).await?;
    let task = oxploy_jobs::tasks::find(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("task {id} not found")))?;
    Ok(Json(task))
}

/// `POST /tasks/{id}/cancel`: cancel a task through the queue.
///
/// A waiting task ends `cancelled` at once. One a worker is running is asked
/// to stop; it ends `cancelled` when its handler gives up, and `done` or
/// `failed` if it finishes first. One that has already left the queue is a
/// `409`, not a success: there was nothing to cancel.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/tasks/{id}/cancel",
    operation_id = "task_cancel_task",
    tag = "task",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn cancel_task(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<oxploy_jobs::tasks::CancelOutcome>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Deployment)?;
    require_task(&auth, &state.db, &id, Action::Execute).await?;
    let outcome = oxploy_jobs::tasks::cancel(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("task {id} not found")))?;
    match outcome {
        oxploy_jobs::tasks::CancelOutcome::Finished { task } => Err(ApiError::Conflict(format!(
            "task {id} is {} and no longer in the queue",
            task.status
        ))),
        outcome => Ok(Json(outcome)),
    }
}

/// A saved task, as the API shows it.
#[derive(Debug, Clone, Serialize)]
pub struct TaskTemplateResponse {
    /// The template's id.
    pub id: String,
    /// What the user calls it.
    pub name: String,
    /// An optional note.
    pub description: Option<String>,
    /// Which kind of job a run puts on the queue.
    pub kind: JobKind,
    /// The id of what the kind acts on.
    pub target_id: String,
    /// The user who saved it.
    pub created_by: Option<String>,
    /// When it was saved.
    pub created_at: String,
    /// When it was last changed.
    pub updated_at: String,
}

impl From<task_template::Model> for TaskTemplateResponse {
    fn from(t: task_template::Model) -> Self {
        Self {
            id: t.id,
            name: t.name,
            description: t.description,
            kind: t.kind,
            target_id: t.target_id,
            created_by: t.created_by,
            created_at: t.created_at.to_string(),
            updated_at: t.updated_at.to_string(),
        }
    }
}

/// Body of `POST /task-templates`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct CreateTaskTemplateRequest {
    /// What the user calls it. Not empty.
    pub name: String,
    /// An optional note.
    pub description: Option<String>,
    /// What a run puts on the queue: `deploy`, `compose_deploy`,
    /// `database_deploy`, `backup` or `restore`.
    pub kind: String,
    /// The application, compose or database record the run deploys, or the
    /// backup a `backup` or `restore` template names.
    pub target_id: String,
}

/// The kinds a template can hold: those whose manual route is one id. A
/// `backup` or a `restore` template names a backup record, and a run starts
/// the job its manual route starts (P02.S08).
fn template_kind(name: &str) -> Result<JobKind, ApiError> {
    match one_kind(name)? {
        kind @ (JobKind::Deploy
        | JobKind::ComposeDeploy
        | JobKind::DatabaseDeploy
        | JobKind::Backup
        | JobKind::Restore) => Ok(kind),
        other => Err(ApiError::BadRequest(format!(
            "a template cannot hold a {other}; use the manual route of that kind"
        ))),
    }
}

async fn find_template(state: &AppState, id: &str) -> Result<task_template::Model, ApiError> {
    task_template::Entity::find_by_id(id.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("task template {id} not found")))
}

async fn require_target(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    kind: JobKind,
    target_id: &str,
    action: Action,
) -> Result<(), ApiError> {
    let label = format!("target {target_id}");
    let owner = match kind {
        JobKind::Backup | JobKind::Restore => backup::Entity::find_by_id(target_id.to_owned())
            .one(db)
            .await?
            .map(|row| ownership::backup_owner(&row)),
        _ => Some(ownership::Owner::Service(target_id.to_owned())),
    };
    match owner {
        Some(owner) => owner.require(auth, db, action, &label).await,
        None => Err(ApiError::NotFound(format!("{label} not found"))),
    }
}

async fn require_template(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    template: &task_template::Model,
    action: Action,
) -> Result<(), ApiError> {
    if crate::tenancy::is_operator(auth, db).await? {
        return Ok(());
    }
    require_target(auth, db, template.kind, &template.target_id, action).await.map_err(|error| {
        match error {
            ApiError::NotFound(_) => {
                ApiError::NotFound(format!("task template {} not found", template.id))
            }
            other => other,
        }
    })
}

async fn job_owner(
    db: &sea_orm::DatabaseConnection,
    row: &job::Model,
) -> Result<ownership::Owner, ApiError> {
    let text = |key: &str| {
        row.payload.get(key).and_then(serde_json::Value::as_str).filter(|id| !id.is_empty())
    };
    if let Some(id) = text("deployment_id")
        && let Some(deployment) = deployment::Entity::find_by_id(id.to_owned()).one(db).await?
    {
        let rows = std::slice::from_ref(&deployment);
        return Ok(ownership::DeploymentOwners::load(db, rows).await?.owner(&deployment));
    }
    if let Some(id) =
        text("application_id").or_else(|| text("compose_id")).or_else(|| text("database_id"))
    {
        return Ok(ownership::Owner::Service(id.to_owned()));
    }
    if let Some(id) = text("backup_id")
        && let Some(backup) = backup::Entity::find_by_id(id.to_owned()).one(db).await?
    {
        return Ok(ownership::backup_owner(&backup));
    }
    Ok(row.server_id.clone().map_or(ownership::Owner::Platform, ownership::Owner::Server))
}

fn owner_visible(auth: &AuthUser, visible: &ownership::Visible, owner: &ownership::Owner) -> bool {
    match owner {
        ownership::Owner::Server(_) => {
            crate::tenancy::is_unrestricted(auth) && owner.visible(auth, visible)
        }
        _ => owner.visible(auth, visible),
    }
}

async fn require_task(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<(), ApiError> {
    if crate::tenancy::is_operator(auth, db).await? {
        return Ok(());
    }
    let absent = || ApiError::NotFound(format!("task {id} not found"));
    let row = job::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(absent)?;
    let owner = job_owner(db, &row).await?;
    let visible = ownership::Visible::load(auth, db).await?;
    if !owner_visible(auth, &visible, &owner) {
        return Err(absent());
    }
    if action != Action::Read {
        owner.require(auth, db, action, &format!("task {id}")).await?;
    }
    Ok(())
}

async fn visible_tasks(
    auth: &AuthUser,
    state: &AppState,
    filter: oxploy_jobs::tasks::TaskFilter<'_>,
    page: u64,
    per_page: u64,
) -> Result<Json<PaginatedResponse<oxploy_jobs::tasks::Task>>, ApiError> {
    let mut query =
        job::Entity::find().order_by_desc(job::Column::CreatedAt).order_by_desc(job::Column::Id);
    if let Some(server_id) = filter.server_id {
        query = query.filter(job::Column::ServerId.eq(server_id));
    }
    if let Some(target) = filter.target {
        query = query.filter(job::Column::Target.contains(target));
    }
    if let Some(actor_id) = filter.actor_id {
        query = query.filter(job::Column::ActorId.eq(actor_id));
    }
    if !filter.kinds.is_empty() {
        query = query.filter(job::Column::Kind.is_in(filter.kinds.iter().copied()));
    }
    if !filter.statuses.is_empty() {
        query = query.filter(job::Column::Status.is_in(filter.statuses.iter().copied()));
    }
    let visible = ownership::Visible::load(auth, &state.db).await?;
    let mut matching = Vec::new();
    for row in query.all(&state.db).await? {
        if owner_visible(auth, &visible, &job_owner(&state.db, &row).await?) {
            matching.push(oxploy_jobs::tasks::Task::of(&row));
        }
    }
    let params = PaginationParams {
        page: usize::try_from(page).unwrap_or(1),
        per_page: usize::try_from(per_page).unwrap_or(50),
    };
    let total = matching.len();
    let skip = usize::try_from(page.saturating_sub(1) * per_page).unwrap_or(usize::MAX);
    let data = matching.into_iter().skip(skip).take(params.per_page).collect();
    Ok(Json(PaginatedResponse::new(data, &params, total)))
}

/// `GET /task-templates`: the saved tasks.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/task-templates",
    operation_id = "task_list_templates",
    tag = "task",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_templates(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<TaskTemplateResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let templates = task_template::Entity::find()
        .order_by_asc(task_template::Column::Name)
        .all(&state.db)
        .await?;
    let mut visible = Vec::new();
    for template in templates {
        if require_template(&auth, &state.db, &template, Action::Read).await.is_ok() {
            visible.push(TaskTemplateResponse::from(template));
        }
    }
    Ok(Json(visible))
}

/// `POST /task-templates`: save a task.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/task-templates",
    operation_id = "task_create_template",
    tag = "task",
    request_body = CreateTaskTemplateRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateTaskTemplateRequest>,
) -> Result<(axum::http::StatusCode, Json<TaskTemplateResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::Deployment)?;
    let name = body.name.trim();
    let target_id = body.target_id.trim();
    if name.is_empty() || target_id.is_empty() {
        return Err(ApiError::BadRequest("name and target_id must not be empty".to_owned()));
    }
    let kind = template_kind(&body.kind)?;
    require_target(&auth, &state.db, kind, target_id, Action::Execute).await?;
    let now = OffsetDateTime::now_utc();
    let saved = task_template::ActiveModel {
        id: Set(generate_id()),
        name: Set(name.to_owned()),
        description: Set(body.description.filter(|d| !d.trim().is_empty())),
        kind: Set(kind),
        target_id: Set(target_id.to_owned()),
        created_by: Set(Some(auth.user_id())),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&state.db)
    .await?;
    Ok((axum::http::StatusCode::CREATED, Json(saved.into())))
}

/// `GET /task-templates/{id}`: one saved task.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/task-templates/{id}",
    operation_id = "task_get_template",
    tag = "task",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TaskTemplateResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let template = find_template(&state, &id).await?;
    require_template(&auth, &state.db, &template, Action::Read).await?;
    Ok(Json(template.into()))
}

/// `DELETE /task-templates/{id}`: forget a saved task. The tasks it started
/// stay in the history.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/task-templates/{id}",
    operation_id = "task_delete_template",
    tag = "task",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Deployment)?;
    let template = find_template(&state, &id).await?;
    require_template(&auth, &state.db, &template, Action::Delete).await?;
    template.delete(&state.db).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// The database a `database_deploy` template names, with its engine: whichever of the ten
/// tables its row is in.
async fn find_database(
    state: &AppState,
    id: &str,
) -> Result<(oxploy_infra::databases::Engine, oxploy_infra::databases::DatabaseRecord), ApiError> {
    for engine in oxploy_infra::databases::Engine::ALL {
        if let Some(row) = oxploy_infra::databases::find_database(&state.db, engine, id).await? {
            return Ok((engine, row));
        }
    }
    Err(ApiError::NotFound(format!("database {id} not found")))
}

/// `POST /task-templates/{id}/run`: run a saved task.
///
/// It needs the permission the manual route of its kind needs, and it puts
/// the same job on the queue: a `deployment` row is created for a deploy, and
/// the task history records the user who ran it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/task-templates/{id}/run",
    operation_id = "task_run_template",
    tag = "task",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_template(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(axum::http::StatusCode, Json<serde_json::Value>), ApiError> {
    let template = find_template(&state, &id).await?;
    require_template(&auth, &state.db, &template, Action::Execute).await?;
    let actor = crate::routers::actor_of(&auth);
    let target_id = template.target_id.clone();
    let job_id = match template.kind {
        JobKind::Deploy => {
            auth.require_permission(Action::Execute, ResourceType::Application)?;
            let app =
                oxploy_infra::db::services::core::find_application_by_id(&state.db, &target_id)
                    .await?
                    .ok_or_else(|| {
                        ApiError::NotFound(format!("application {target_id} not found"))
                    })?;
            crate::routers::application::enqueue_application_deploy(&state, &app, actor)
                .await?
                .first_job_id()
        }
        JobKind::ComposeDeploy => {
            auth.require_permission(Action::Execute, ResourceType::Compose)?;
            let compose =
                oxploy_infra::db::services::core::find_compose_by_id(&state.db, &target_id)
                    .await?
                    .ok_or_else(|| ApiError::NotFound(format!("compose {target_id} not found")))?;
            crate::routers::compose::start_compose_deploy(&state, &compose, false, actor).await?.1
        }
        JobKind::DatabaseDeploy => {
            auth.require_permission(Action::Execute, ResourceType::Database)
                .or_else(|_| auth.require_permission(Action::Execute, ResourceType::Redis))?;
            let (engine, database) = find_database(&state, &target_id).await?;
            auth.require_permission(
                Action::Execute,
                crate::routers::database::resource_type(engine),
            )?;
            crate::routers::database::enqueue_deploy(&state, engine, &database, actor, None)
                .await?
                .1["job_id"]
                .as_str()
                .map_or_default(str::to_owned)
        }
        JobKind::Backup => {
            crate::routers::backup::enqueue_template_backup(&state, &auth, &target_id).await?
        }
        JobKind::Restore => {
            crate::routers::backup::enqueue_template_restore(&state, &auth, &target_id).await?
        }
        // [`template_kind`] lets no other kind be saved.
        _ => return Err(ApiError::NotFound(format!("task template {id} not found"))),
    };
    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(
            serde_json::json!({ "job_id": job_id, "template_id": template.id, "status": "queued" }),
        ),
    ))
}
