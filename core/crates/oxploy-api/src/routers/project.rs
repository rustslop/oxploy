//! Project management endpoints.

use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct ProjectResponse {
    pub id: String, pub name: String, pub description: Option<String>,
    pub organization_id: String, pub created_at: String, pub updated_at: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateProjectRequest { pub name: String, pub description: Option<String> }

#[derive(Debug, Deserialize)]
pub struct UpdateProjectRequest { pub name: Option<String>, pub description: Option<String> }

pub async fn list_projects(State(_state): State<AppState>) -> Result<Json<Vec<ProjectResponse>>, ApiError> { Ok(Json(vec![])) }
pub async fn create_project(State(_state): State<AppState>, Json(_body): Json<CreateProjectRequest>) -> Result<Json<ProjectResponse>, ApiError> { Err(ApiError::BadRequest("not implemented".into())) }
pub async fn get_project(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<ProjectResponse>, ApiError> { Err(ApiError::NotFound("project not found".into())) }
pub async fn update_project(State(_state): State<AppState>, Path(_id): Path<String>, Json(_body): Json<UpdateProjectRequest>) -> Result<Json<ProjectResponse>, ApiError> { Err(ApiError::NotFound("project not found".into())) }
pub async fn delete_project(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
