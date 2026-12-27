//! Schedule management endpoints.

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for schedule resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ScheduleResponse {
    pub id: String,
    pub name: String,
    pub cron_expression: String,
    pub command: Option<String>,
    pub shell_type: String,
    pub schedule_type: String,
    pub service_id: String,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
    /// Instance timezone the cron fires in and `next_run_at` is rendered in
    /// (PLT-019) — the same zone the scheduler registers the job with.
    pub timezone: String,
    /// Next fire time, RFC 3339 with the instance timezone's offset; `null`
    /// when the stored expression cannot be parsed.
    pub next_run_at: Option<String>,
}

impl ScheduleResponse {
    /// Build a response, rendering `next_run_at` in the instance timezone
    /// `tz` (resolve it once per request with
    /// [`oxploy_jobs::timezone::resolve_instance_timezone`]).
    #[must_use]
    pub fn from_model_in_timezone(
        m: oxploy_infra::db::entities::schedule::Model,
        tz: chrono_tz::Tz,
    ) -> Self {
        let service_id = m
            .application_id
            .as_ref()
            .or(m.compose_id.as_ref())
            .or(m.server_id.as_ref())
            .cloned()
            .unwrap_or_default();
        let cron_expression = m.cron_expression.clone();
        let next_run_at =
            oxploy_jobs::timezone::next_run_in_timezone(&cron_expression, tz, chrono::Utc::now())
                .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, false));
        Self {
            id: m.schedule_id,
            name: m.name,
            cron_expression,
            command: if m.command.is_empty() { None } else { Some(m.command) },
            shell_type: format!("{:?}", m.shell_type).to_lowercase(),
            schedule_type: format!("{:?}", m.schedule_type).to_lowercase(),
            service_id,
            enabled: m.enabled,
            created_at: m.created_at.clone(),
            updated_at: m.updated_at,
            timezone: tz.name().to_owned(),
            next_run_at,
        }
    }
}

/// List all schedules.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/schedules",
    operation_id = "schedule_list_schedules",
    tag = "schedule",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<ScheduleResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_schedules(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ScheduleResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Schedule)?;
    let tz = oxploy_jobs::timezone::resolve_instance_timezone(&state.db).await;
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    if !visible.unrestricted() {
        use sea_orm::EntityTrait as _;
        let mine: Vec<ScheduleResponse> = oxploy_infra::db::entities::schedule::Entity::find()
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|row| super::ownership::schedule_owner(row).visible(&auth, &visible))
            .map(|m| ScheduleResponse::from_model_in_timezone(m, tz))
            .collect();
        let total = mine.len();
        return Ok(Json(PaginatedResponse::from_slice(mine, &params, total)));
    }
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::schedule::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<ScheduleResponse> =
        result.data.into_iter().map(|m| ScheduleResponse::from_model_in_timezone(m, tz)).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a schedule.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateScheduleRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 255))]
    pub cron_expression: String,
    #[garde(length(max = 1000))]
    pub command: Option<String>,
    #[garde(skip)]
    pub shell_type: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub schedule_type: String,
    #[garde(skip)]
    pub service_id: String,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

/// Validate a request cron expression before it reaches the DB (fresh-eyes
/// round 6, major): create/update used to accept any string, leaving rows
/// whose scheduler registration fails WARN-only — the schedule silently
/// never fires. Reuses the J-49 normalized validator (5/6/7-field accepted);
/// a blank expression is rejected outright because command schedules have no
/// manual-only semantics (unlike backups).
fn validate_schedule_cron(expression: &str) -> Result<(), ApiError> {
    if expression.trim().is_empty() {
        return Err(ApiError::BadRequest("cron_expression must not be blank".into()));
    }
    oxploy_jobs::scheduler::validate_cron_expression(expression).map_err(ApiError::BadRequest)
}

/// Map a request `schedule_type` string to the entity enum. Strict
/// (fixarea-H): unknown values are rejected with a 422 instead of silently
/// coercing to an Application schedule. The wire spelling of LocalServer
/// ("localserver", emitted by the GET serializer) is accepted too so a
/// fetched schedule can be re-posted losslessly.
fn map_schedule_type(
    value: &str,
) -> Result<oxploy_infra::db::entities::enums::ScheduleType, ApiError> {
    use oxploy_infra::db::entities::enums::ScheduleType;
    match value {
        "application" => Ok(ScheduleType::Application),
        "compose" => Ok(ScheduleType::Compose),
        "server" => Ok(ScheduleType::Server),
        "local-server" | "localserver" => Ok(ScheduleType::LocalServer),
        other => Err(ApiError::Validation {
            fields: std::iter::once((
                "schedule_type".to_owned(),
                vec![format!(
                    "unknown schedule type '{other}' (expected one of application, compose, server, local-server)"
                )],
            )).into_iter()
            .collect(),
        }),
    }
}

/// Create a new schedule.
// J-40 (run 6): the #[instrument(skip_all)] used to sit on the private
// `map_schedule_type` helper above, leaving this public async handler
// (CLAUDE.md rule 8) untraced.
async fn schedule_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<oxploy_infra::db::entities::schedule::Model, ApiError> {
    let label = format!("schedule {id}");
    let row = oxploy_infra::db::services::core::find_schedule_by_id(db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("{label} not found")))?;
    super::ownership::schedule_owner(&row).require(auth, db, action, &label).await?;
    Ok(row)
}

async fn require_target(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    schedule_type: oxploy_infra::db::entities::enums::ScheduleType,
    service_id: &str,
) -> Result<(), ApiError> {
    use oxploy_infra::db::entities::enums::ScheduleType;
    let wide = super::ownership::instance_wide(auth);
    match schedule_type {
        ScheduleType::LocalServer if !wide => Err(ApiError::Forbidden(
            "only a platform administrator schedules commands on the panel's own host".to_owned(),
        )),
        _ if service_id.is_empty() && !wide => {
            Err(ApiError::BadRequest("serviceId is required".to_owned()))
        }
        _ if service_id.is_empty() => Ok(()),
        ScheduleType::Application => {
            super::ownership::application(auth, db, service_id, Action::Create).await.map(drop)
        }
        ScheduleType::Compose => {
            super::ownership::compose(auth, db, service_id, Action::Create).await.map(drop)
        }
        ScheduleType::Server | ScheduleType::LocalServer => {
            super::ownership::server(auth, db, service_id).await.map(drop)
        }
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/schedules",
    operation_id = "schedule_create_schedule",
    tag = "schedule",
    request_body = CreateScheduleRequest,
    responses((status = OK, body = ScheduleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_schedule(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateScheduleRequest>,
) -> Result<Json<ScheduleResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Schedule)?;
    body.validate()?;
    use oxploy_infra::db::entities::enums::{ScheduleType, ShellType};

    let shell_type = match body.shell_type.as_deref() {
        Some("sh") => ShellType::Sh,
        _ => ShellType::Bash,
    };
    let schedule_type = map_schedule_type(&body.schedule_type)?;
    validate_schedule_cron(&body.cron_expression)?;
    require_target(&auth, &state.db, schedule_type, &body.service_id).await?;

    // Validate the target exists when a service id is provided; the service
    // layer routes the id into the application/compose/server column.
    if !body.service_id.is_empty() {
        use oxploy_infra::db::services::core as core_svc;
        let found = match schedule_type {
            ScheduleType::Application => {
                core_svc::find_application_by_id(&state.db, &body.service_id).await?.is_some()
            }
            ScheduleType::Compose => {
                core_svc::find_compose_by_id(&state.db, &body.service_id).await?.is_some()
            }
            ScheduleType::Server | ScheduleType::LocalServer => {
                core_svc::find_server_by_id(&state.db, &body.service_id).await?.is_some()
            }
        };
        if !found {
            return Err(ApiError::NotFound(format!(
                "schedule target {} '{}' not found",
                body.schedule_type, body.service_id
            )));
        }
    }

    let schedule = oxploy_infra::db::services::core::create_schedule(
        &state.db,
        body.name,
        body.cron_expression,
        body.command.unwrap_or_default(),
        shell_type,
        schedule_type,
        body.service_id,
    )
    .await?;

    // Apply enabled override if provided.
    let final_schedule = if let Some(enabled) = body.enabled {
        let mut active: oxploy_infra::db::entities::schedule::ActiveModel = schedule.clone().into();
        active.enabled = Set(enabled);
        oxploy_infra::db::services::core::update_schedule(&state.db, active).await?
    } else {
        schedule
    };

    // Notify the live scheduler
    notify_scheduler_upsert(&state, &final_schedule).await;

    let tz = oxploy_jobs::timezone::resolve_instance_timezone(&state.db).await;
    Ok(Json(ScheduleResponse::from_model_in_timezone(final_schedule, tz)))
}

/// Get a schedule by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/schedules/{id}",
    operation_id = "schedule_get_schedule",
    tag = "schedule",
    params(("id" = String, Path)),
    responses((status = OK, body = ScheduleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_schedule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ScheduleResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Schedule)?;
    let schedule = schedule_for(&auth, &state.db, &id, Action::Read).await?;
    let tz = oxploy_jobs::timezone::resolve_instance_timezone(&state.db).await;
    Ok(Json(ScheduleResponse::from_model_in_timezone(schedule, tz)))
}

/// Request body for updating a schedule.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateScheduleRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub cron_expression: Option<String>,
    #[garde(length(max = 1000))]
    pub command: Option<String>,
    #[garde(skip)]
    pub enabled: Option<bool>,
}

/// Update a schedule by ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/schedules/{id}",
    operation_id = "schedule_update_schedule",
    tag = "schedule",
    params(("id" = String, Path)),
    request_body = UpdateScheduleRequest,
    responses((status = OK, body = ScheduleResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_schedule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateScheduleRequest>,
) -> Result<Json<ScheduleResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Schedule)?;
    body.validate()?;
    let existing = schedule_for(&auth, &state.db, &id, Action::Update).await?;

    let mut active: oxploy_infra::db::entities::schedule::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(cron_expression) = &body.cron_expression {
        validate_schedule_cron(cron_expression)?;
        active.cron_expression = Set(cron_expression.clone());
    }
    if let Some(command) = body.command {
        active.command = Set(command);
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(enabled);
    }

    let updated = oxploy_infra::db::services::core::update_schedule(&state.db, active).await?;

    // Notify the live scheduler
    notify_scheduler_upsert(&state, &updated).await;

    let tz = oxploy_jobs::timezone::resolve_instance_timezone(&state.db).await;
    Ok(Json(ScheduleResponse::from_model_in_timezone(updated, tz)))
}

/// Delete a schedule by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/schedules/{id}",
    operation_id = "schedule_delete_schedule",
    tag = "schedule",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_schedule(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Schedule)?;
    schedule_for(&auth, &state.db, &id, Action::Delete).await?;
    let res = oxploy_infra::db::services::core::delete_schedule(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("schedule {id} not found")));
    }

    // Notify the live scheduler to remove the job
    notify_scheduler_remove(&state, &id).await;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// One run of a schedule, as `GET /schedules/{id}/executions` lists it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ScheduleExecutionResponse {
    pub id: String,
    pub deployment_id: Option<String>,
    /// `running`, `success` or `failed`.
    pub status: String,
    /// What the command wrote, cut at 64 KiB to a stream.
    pub output: Option<String>,
    /// Why the run failed, or ran no command.
    pub error: Option<String>,
    pub exit_code: Option<i32>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

impl ScheduleExecutionResponse {
    fn from_model(m: oxploy_infra::db::entities::schedule_execution::Model) -> Self {
        let written = |at: time::OffsetDateTime| {
            at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
        };
        Self {
            id: m.schedule_execution_id,
            deployment_id: m.deployment_id,
            status: m.status.as_str().to_owned(),
            output: m.output,
            error: m.error,
            exit_code: m.exit_code,
            started_at: written(m.started_at),
            finished_at: m.finished_at.map(written),
        }
    }
}

/// List the runs of a schedule, newest first (OBS-022).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/schedules/{id}/executions",
    operation_id = "schedule_list_executions",
    tag = "schedule",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<ScheduleExecutionResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_executions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<ScheduleExecutionResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Schedule)?;
    schedule_for(&auth, &state.db, &id, Action::Read).await?;
    let runs = oxploy_jobs::schedule_history::list(&state.db, &id)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read the runs of the schedule: {e}")))?;
    Ok(Json(runs.into_iter().map(ScheduleExecutionResponse::from_model).collect()))
}

/// Notify the live scheduler that a schedule was created or updated.
async fn notify_scheduler_upsert(
    state: &AppState,
    schedule: &oxploy_infra::db::entities::schedule::Model,
) {
    if let Some(ref scheduler) = state.scheduler
        && let Err(e) = scheduler.upsert_schedule(schedule).await
    {
        tracing::warn!(
            schedule_id = %schedule.schedule_id,
            error = %e,
            "failed to notify scheduler of schedule upsert"
        );
    }
}

/// Notify the live scheduler that a schedule was deleted.
async fn notify_scheduler_remove(state: &AppState, schedule_id: &str) {
    if let Some(ref scheduler) = state.scheduler
        && let Err(e) = scheduler.remove_schedule(schedule_id).await
    {
        tracing::warn!(
            schedule_id,
            error = %e,
            "failed to notify scheduler of schedule removal"
        );
    }
}

/// Run a schedule immediately (proxy-domains task 12).
///
/// Application and compose schedules trigger a redeploy (creating a
/// deployment row so the run is visible in the deployments list);
/// command-based schedules are executed through the same dispatch path the
/// cron scheduler uses, which is not exposed to routers — those return 503
/// with an honest message.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/schedules/{id}/run",
    operation_id = "schedule_run_schedule_manually",
    tag = "schedule",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn run_schedule_manually(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Schedule)?;
    let schedule = schedule_for(&auth, &state.db, &id, Action::Execute).await?;

    use oxploy_infra::db::entities::enums::ScheduleType;
    match schedule.schedule_type {
        ScheduleType::Application | ScheduleType::Compose => {
            if let Some(app_id) = &schedule.application_id {
                let app = oxploy_infra::db::services::core::find_application_by_id(&state.db, app_id)
                    .await?
                    .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
                let deployment_id =
                    crate::routers::application::spawn_application_deploy(
                        &state,
                        &app,
                        crate::routers::actor_of(&auth),
                    )
                    .await?;
                let log_path = format!("{}/deployments/{app_id}/log", state.config.data_dir.trim_end_matches('/'));
                return Ok(Json(serde_json::json!({
                    "deploymentId": deployment_id,
                    "logPath": log_path,
                })));
            }
            if let Some(compose_id) = &schedule.compose_id {
                let compose =
                    oxploy_infra::db::services::core::find_compose_by_id(&state.db, compose_id)
                        .await?
                        .ok_or_else(|| {
                            ApiError::NotFound(format!("compose {compose_id} not found"))
                        })?;
                // The deployment record and its job are one transaction: a
                // job the queue refuses leaves no record behind (JOB-022).
                //
                // The compose gets its magic variables first (CMP-039): the
                // file a deploy would deploy is read before the transaction
                // opens, and the scan runs inside it, as `start_compose_deploy`
                // does, so a compose first deployed from here gets its
                // `SERVICE_*` values.
                let source = crate::routers::compose::deployable_compose(&state, &compose).await?;
                use sea_orm::TransactionTrait;
                let tx = state.db.begin().await?;
                let compose = &crate::routers::compose::materialize_magic_variables(
                    &tx,
                    &state,
                    compose_id,
                    &source,
                )
                .await?;
                let deployment = oxploy_infra::db::services::core::create_deployment(
                    &tx,
                    format!("schedule-manual-{}", compose.app_name),
                    format!("{}/deployments/compose-{compose_id}/log", state.config.data_dir.trim_end_matches('/')),
                    None,
                    Some(compose_id.clone()),
                )
                .await?;
                crate::routers::compose::enqueue_compose_deploy(
                    &tx,
                    &state,
                    compose,
                    &deployment,
                    false,
                    crate::routers::actor_of(&auth),
                )
                .await?;
                tx.commit().await?;
                return Ok(Json(serde_json::json!({
                    "deploymentId": deployment.deployment_id,
                    "logPath": deployment.log_path,
                })));
            }
            Err(ApiError::BadRequest(
                "schedule has no applicationId or composeId to run".into(),
            ))
        }
        ScheduleType::Server | ScheduleType::LocalServer => {
            Err(ApiError::Unavailable(
                "manual run for command schedules is executed by the cron scheduler dispatch path and is not exposed to the API yet".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- ScheduleResponse (Serialize) ---

    #[test]
    fn schedule_response_serialize_all_fields() {
        let resp = ScheduleResponse {
            id: "sch_01ABC".into(),
            name: "nightly-backup".into(),
            cron_expression: "0 2 * * *".into(),
            command: Some("backup.sh".into()),
            shell_type: "\"bash\"".into(),
            schedule_type: "\"application\"".into(),
            service_id: "app_123".into(),
            enabled: true,
            created_at: "2025-06-15T10:30:00Z".into(),
            updated_at: "2025-06-15T12:00:00Z".into(),
            timezone: "UTC".into(),
            next_run_at: None,
        };
        let val = serde_json::to_value(&resp).expect("serialize should succeed");
        assert_eq!(val["id"], "sch_01ABC");
        assert_eq!(val["name"], "nightly-backup");
        assert_eq!(val["cron_expression"], "0 2 * * *");
        assert_eq!(val["command"], "backup.sh");
        assert_eq!(val["enabled"], true);
        assert_eq!(val["created_at"], "2025-06-15T10:30:00Z");
        assert_eq!(val["updated_at"], "2025-06-15T12:00:00Z");
    }

    #[test]
    fn schedule_response_serialize_command_none() {
        let resp = ScheduleResponse {
            id: "sch_02".into(),
            name: "restart".into(),
            cron_expression: "@daily".into(),
            command: None,
            shell_type: "\"sh\"".into(),
            schedule_type: "\"compose\"".into(),
            service_id: "cmp_456".into(),
            enabled: false,
            created_at: "2025-01-01T00:00:00Z".into(),
            updated_at: "2025-01-01T00:00:00Z".into(),
            timezone: "Asia/Tokyo".into(),
            next_run_at: Some("2025-01-02T09:00:00+09:00".into()),
        };
        let val = serde_json::to_value(&resp).expect("serialize should succeed");
        assert_eq!(val["command"], serde_json::Value::Null);
        assert_eq!(val["enabled"], false);
        assert_eq!(val["timezone"], "Asia/Tokyo");
        assert_eq!(val["next_run_at"], "2025-01-02T09:00:00+09:00");
    }

    // --- CreateScheduleRequest (Deserialize + Validate) ---

    #[test]
    fn create_schedule_request_deserialize_full() {
        let json = r#"{
            "name": "hourly",
            "cron_expression": "0 * * * *",
            "command": "echo hi",
            "shell_type": "sh",
            "schedule_type": "compose",
            "service_id": "cmp_abc",
            "enabled": true
        }"#;
        let req: CreateScheduleRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, "hourly");
        assert_eq!(req.cron_expression, "0 * * * *");
        assert_eq!(req.command, Some("echo hi".into()));
        assert_eq!(req.shell_type, Some("sh".into()));
        assert_eq!(req.schedule_type, "compose");
        assert_eq!(req.service_id, "cmp_abc");
        assert_eq!(req.enabled, Some(true));
    }

    #[test]
    fn create_schedule_request_deserialize_minimal() {
        let json = r#"{
            "name": "m",
            "cron_expression": "@daily",
            "schedule_type": "application",
            "service_id": "app_1"
        }"#;
        let req: CreateScheduleRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.command, None);
        assert_eq!(req.shell_type, None);
        assert_eq!(req.enabled, None);
    }

    #[test]
    fn create_schedule_request_validate_passes() {
        let req = CreateScheduleRequest {
            name: "valid".into(),
            cron_expression: "0 * * * *".into(),
            command: Some("ls".into()),
            shell_type: None,
            schedule_type: "application".into(),
            service_id: "app_1".into(),
            enabled: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_schedule_request_validate_name_empty() {
        let req = CreateScheduleRequest {
            name: String::new(),
            cron_expression: "0 * * * *".into(),
            command: None,
            shell_type: None,
            schedule_type: "application".into(),
            service_id: "app_1".into(),
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_schedule_request_validate_name_too_long() {
        let req = CreateScheduleRequest {
            name: "a".repeat(256),
            cron_expression: "0 * * * *".into(),
            command: None,
            shell_type: None,
            schedule_type: "application".into(),
            service_id: "app_1".into(),
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_schedule_request_validate_cron_empty() {
        let req = CreateScheduleRequest {
            name: "ok".into(),
            cron_expression: String::new(),
            command: None,
            shell_type: None,
            schedule_type: "application".into(),
            service_id: "app_1".into(),
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_schedule_request_validate_cron_too_long() {
        let req = CreateScheduleRequest {
            name: "ok".into(),
            cron_expression: "x".repeat(256),
            command: None,
            shell_type: None,
            schedule_type: "application".into(),
            service_id: "app_1".into(),
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_schedule_request_validate_command_too_long() {
        let req = CreateScheduleRequest {
            name: "ok".into(),
            cron_expression: "0 * * * *".into(),
            command: Some("c".repeat(1001)),
            shell_type: None,
            schedule_type: "application".into(),
            service_id: "app_1".into(),
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_schedule_request_validate_schedule_type_empty() {
        let req = CreateScheduleRequest {
            name: "ok".into(),
            cron_expression: "0 * * * *".into(),
            command: None,
            shell_type: None,
            schedule_type: String::new(),
            service_id: "app_1".into(),
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_schedule_request_validate_skipped_fields() {
        // shell_type, service_id, enabled are all #[garde(skip)]
        let req = CreateScheduleRequest {
            name: "ok".into(),
            cron_expression: "0 * * * *".into(),
            command: None,
            shell_type: Some(String::new()),
            schedule_type: "application".into(),
            service_id: String::new(),
            enabled: None,
        };
        assert!(req.validate().is_ok());
    }

    // --- UpdateScheduleRequest (Deserialize + Validate) ---

    #[test]
    fn update_schedule_request_deserialize_full() {
        let json = r#"{
            "name": "renamed",
            "cron_expression": "*/5 * * * *",
            "command": "new-cmd",
            "enabled": false
        }"#;
        let req: UpdateScheduleRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, Some("renamed".into()));
        assert_eq!(req.cron_expression, Some("*/5 * * * *".into()));
        assert_eq!(req.command, Some("new-cmd".into()));
        assert_eq!(req.enabled, Some(false));
    }

    #[test]
    fn update_schedule_request_deserialize_empty_object() {
        let json = r#"{}"#;
        let req: UpdateScheduleRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, None);
        assert_eq!(req.cron_expression, None);
        assert_eq!(req.command, None);
        assert_eq!(req.enabled, None);
    }

    #[test]
    fn update_schedule_request_validate_passes_all_fields() {
        let req = UpdateScheduleRequest {
            name: Some("valid".into()),
            cron_expression: Some("0 * * * *".into()),
            command: Some("ls".into()),
            enabled: Some(true),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_schedule_request_validate_empty_object() {
        let req = UpdateScheduleRequest {
            name: None,
            cron_expression: None,
            command: None,
            enabled: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_schedule_request_validate_name_empty() {
        let req = UpdateScheduleRequest {
            name: Some(String::new()),
            cron_expression: None,
            command: None,
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_schedule_request_validate_name_too_long() {
        let req = UpdateScheduleRequest {
            name: Some("a".repeat(256)),
            cron_expression: None,
            command: None,
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_schedule_request_validate_cron_empty() {
        let req = UpdateScheduleRequest {
            name: None,
            cron_expression: Some(String::new()),
            command: None,
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_schedule_request_validate_cron_too_long() {
        let req = UpdateScheduleRequest {
            name: None,
            cron_expression: Some("x".repeat(256)),
            command: None,
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_schedule_request_validate_command_too_long() {
        let req = UpdateScheduleRequest {
            name: None,
            cron_expression: None,
            command: Some("c".repeat(1001)),
            enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_schedule_request_validate_enabled_skipped() {
        // enabled has #[garde(skip)] so it's always valid
        let req = UpdateScheduleRequest {
            name: Some("ok".into()),
            cron_expression: Some("0 * * * *".into()),
            command: None,
            enabled: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn schedule_type_wire_spellings_accepted_and_unknown_rejected() {
        use oxploy_infra::db::entities::enums::ScheduleType;
        // The GET serializer emits debug-lowercase ("localserver"); the
        // create handler must accept both spellings and reject unknowns
        // instead of silently coercing to Application.
        for (input, expected) in [
            ("application", ScheduleType::Application),
            ("compose", ScheduleType::Compose),
            ("server", ScheduleType::Server),
            ("local-server", ScheduleType::LocalServer),
            ("localserver", ScheduleType::LocalServer),
        ] {
            let parsed = map_schedule_type(input).expect("known spelling must parse");
            assert_eq!(parsed, expected, "input {input}");
        }
        assert!(map_schedule_type("dploy-server").is_err());
    }

    // --- fresh-eyes round 6 (major): cron validation in create/update ---

    #[test]
    fn validate_schedule_cron_accepts_5_6_7_field_expressions() {
        for expr in ["0 2 * * *", "50 23 * * *", "0 */5 * * * *", "0 0 2 * * * 2030"] {
            assert!(validate_schedule_cron(expr).is_ok(), "expr {expr}");
        }
    }

    #[test]
    fn validate_schedule_cron_rejects_garbage_and_blank() {
        assert!(validate_schedule_cron("not a cron").is_err());
        assert!(validate_schedule_cron("* * *").is_err());
        assert!(validate_schedule_cron("").is_err());
        assert!(validate_schedule_cron("   ").is_err());
    }
}
