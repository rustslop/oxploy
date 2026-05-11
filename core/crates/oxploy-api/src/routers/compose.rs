//! Compose management endpoints.
use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct ComposeResponse { pub id: String, pub name: String, pub description: Option<String>, pub project_id: String, pub server_id: Option<String>, pub compose_source_type: String, pub compose_status: String, pub repo_url: Option<String>, pub branch: Option<String>, pub created_at: String, pub updated_at: String }

#[derive(Debug, Deserialize)] pub struct CreateComposeRequest { pub name: String, pub description: Option<String>, pub project_id: String, pub server_id: Option<String>, pub compose_source_type: Option<String>, pub repo_url: Option<String>, pub branch: Option<String>, pub compose_content: Option<String> }
#[derive(Debug, Deserialize)] pub struct UpdateComposeRequest { pub name: Option<String>, pub description: Option<String>, pub server_id: Option<String>, pub compose_content: Option<String> }

pub async fn list_composes(State(_s): State<AppState>) -> Result<Json<Vec<ComposeResponse>>, ApiError> { Ok(Json(vec![])) }
pub async fn create_compose(State(_s): State<AppState>, Json(_b): Json<CreateComposeRequest>) -> Result<Json<ComposeResponse>, ApiError> { Err(ApiError::BadRequest("not implemented".into())) }
pub async fn get_compose(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<ComposeResponse>, ApiError> { Err(ApiError::NotFound("compose not found".into())) }
pub async fn update_compose(State(_s): State<AppState>, Path(_id): Path<String>, Json(_b): Json<UpdateComposeRequest>) -> Result<Json<ComposeResponse>, ApiError> { Err(ApiError::NotFound("compose not found".into())) }
pub async fn delete_compose(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
pub async fn deploy(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"status": "running"}))) }
pub async fn stop(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
pub async fn start(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
