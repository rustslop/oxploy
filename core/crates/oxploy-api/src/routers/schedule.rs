//! Schedule management endpoints.
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)] pub struct ScheduleResponse { pub id: String, pub name: String, pub cron_expression: String, pub command: Option<String>, pub shell_type: String, pub schedule_type: String, pub service_id: String, pub enabled: bool, pub created_at: String, pub updated_at: String }
#[derive(Debug, Deserialize)] pub struct CreateScheduleRequest { pub name: String, pub cron_expression: String, pub command: Option<String>, pub shell_type: Option<String>, pub schedule_type: String, pub service_id: String, pub enabled: Option<bool> }
#[derive(Debug, Deserialize)] pub struct UpdateScheduleRequest { pub name: Option<String>, pub cron_expression: Option<String>, pub command: Option<String>, pub enabled: Option<bool> }

pub async fn list_schedules(State(_s): State<AppState>) -> Result<Json<Vec<ScheduleResponse>>, ApiError> { Ok(Json(vec![])) }
pub async fn create_schedule(State(_s): State<AppState>, Json(_b): Json<CreateScheduleRequest>) -> Result<Json<ScheduleResponse>, ApiError> { Err(ApiError::BadRequest("not implemented".into())) }
pub async fn get_schedule(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<ScheduleResponse>, ApiError> { Err(ApiError::NotFound("schedule not found".into())) }
pub async fn update_schedule(State(_s): State<AppState>, Path(_id): Path<String>, Json(_b): Json<UpdateScheduleRequest>) -> Result<Json<ScheduleResponse>, ApiError> { Err(ApiError::NotFound("schedule not found".into())) }
pub async fn delete_schedule(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
