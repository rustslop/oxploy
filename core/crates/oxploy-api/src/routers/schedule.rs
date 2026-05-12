//! Schedule management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::expect_used, clippy::unwrap_used)]
use axum::{extract::{Path, Query, State}, Json};
use crate::pagination::{PaginatedResponse, PaginationParams};
use garde::Validate;
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for schedule resources.
#[derive(Debug, Serialize)]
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
}

impl From<oxploy_infra::db::entities::schedule::Model> for ScheduleResponse {
    fn from(m: oxploy_infra::db::entities::schedule::Model) -> Self {
        let service_id = m.application_id
            .as_ref()
            .or(m.compose_id.as_ref())
            .or(m.server_id.as_ref())
            .cloned()
            .unwrap_or_default();
        Self {
            id: m.schedule_id,
            name: m.name,
            cron_expression: m.cron_expression,
            command: if m.command.is_empty() { None } else { Some(m.command) },
            shell_type: serde_json::to_string(&m.shell_type).unwrap_or_default(),
            schedule_type: serde_json::to_string(&m.schedule_type).unwrap_or_default(),
            service_id,
            enabled: m.enabled,
            created_at: m.created_at.clone(),
            updated_at: m.created_at,
        }
    }
}

/// List all schedules.
pub async fn list_schedules(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<ScheduleResponse>>, ApiError> {
    let schedules = oxploy_infra::db::services::core::find_all_schedules(&state.db).await?;
    let items: Vec<ScheduleResponse> = schedules.into_iter().map(ScheduleResponse::from).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a schedule.
#[derive(Debug, Deserialize, Validate)]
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

/// Create a new schedule.
pub async fn create_schedule(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateScheduleRequest>,
) -> Result<Json<ScheduleResponse>, ApiError> {
    body.validate()?;
    use oxploy_infra::db::entities::enums::{ScheduleType, ShellType};

    let shell_type = match body.shell_type.as_deref() {
        Some("sh") => ShellType::Sh,
        _ => ShellType::Bash,
    };
    let schedule_type = match body.schedule_type.as_str() {
        "compose" => ScheduleType::Compose,
        "server" => ScheduleType::Server,
        "dokploy-server" => ScheduleType::DokployServer,
        _ => ScheduleType::Application,
    };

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
    if body.enabled.is_some() {
        let mut active: oxploy_infra::db::entities::schedule::ActiveModel = schedule.clone().into();
        active.enabled = Set(body.enabled.unwrap());
        let updated = oxploy_infra::db::services::core::update_schedule(&state.db, active).await?;
        return Ok(Json(ScheduleResponse::from(updated)));
    }

    Ok(Json(ScheduleResponse::from(schedule)))
}

/// Get a schedule by ID.
pub async fn get_schedule(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ScheduleResponse>, ApiError> {
    let schedule = oxploy_infra::db::services::core::find_schedule_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("schedule {id} not found")))?;
    Ok(Json(ScheduleResponse::from(schedule)))
}

/// Request body for updating a schedule.
#[derive(Debug, Deserialize, Validate)]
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
pub async fn update_schedule(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateScheduleRequest>,
) -> Result<Json<ScheduleResponse>, ApiError> {
    body.validate()?;
    let existing = oxploy_infra::db::services::core::find_schedule_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("schedule {id} not found")))?;

    let mut active: oxploy_infra::db::entities::schedule::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = Set(name);
    }
    if let Some(cron_expression) = body.cron_expression {
        active.cron_expression = Set(cron_expression);
    }
    if let Some(command) = body.command {
        active.command = Set(command);
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(enabled);
    }

    let updated = oxploy_infra::db::services::core::update_schedule(&state.db, active).await?;
    Ok(Json(ScheduleResponse::from(updated)))
}

/// Delete a schedule by ID.
pub async fn delete_schedule(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::core::delete_schedule(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
