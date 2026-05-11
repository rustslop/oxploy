//! Application management endpoints.

use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct ApplicationResponse {
    pub id: String, pub name: String, pub description: Option<String>,
    pub project_id: String, pub server_id: Option<String>, pub build_type: String,
    pub source_type: String, pub app_status: String, pub repo_url: Option<String>,
    pub branch: Option<String>, pub created_at: String, pub updated_at: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateApplicationRequest {
    pub name: String, pub description: Option<String>, pub project_id: String,
    pub server_id: Option<String>, pub build_type: Option<String>, pub source_type: Option<String>,
    pub repo_url: Option<String>, pub branch: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateApplicationRequest {
    pub name: Option<String>, pub description: Option<String>,
    pub server_id: Option<String>, pub build_type: Option<String>,
    pub source_type: Option<String>, pub repo_url: Option<String>,
    pub branch: Option<String>, pub env_vars: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct SaveEnvironmentRequest { pub env_vars: serde_json::Value }

pub async fn list_applications(State(_state): State<AppState>) -> Result<Json<Vec<ApplicationResponse>>, ApiError> { Ok(Json(vec![])) }
pub async fn create_application(State(_state): State<AppState>, Json(_body): Json<CreateApplicationRequest>) -> Result<Json<ApplicationResponse>, ApiError> { Err(ApiError::BadRequest("not implemented".into())) }
pub async fn get_application(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<ApplicationResponse>, ApiError> { Err(ApiError::NotFound("application not found".into())) }
pub async fn update_application(State(_state): State<AppState>, Path(_id): Path<String>, Json(_body): Json<UpdateApplicationRequest>) -> Result<Json<ApplicationResponse>, ApiError> { Err(ApiError::NotFound("application not found".into())) }
pub async fn delete_application(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
pub async fn deploy(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"deploymentId": "", "status": "running"}))) }
pub async fn stop(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
pub async fn start(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
pub async fn redeploy(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"deploymentId": "", "status": "running"}))) }
pub async fn reload(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
pub async fn save_environment(State(_state): State<AppState>, Path(_id): Path<String>, Json(_body): Json<SaveEnvironmentRequest>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
