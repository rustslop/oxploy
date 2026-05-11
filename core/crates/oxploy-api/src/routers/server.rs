//! Server management endpoints.

use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct ServerResponse {
    pub id: String, pub name: String, pub ip_address: String, pub port: i32,
    pub username: String, pub status: String, pub server_type: String,
    pub organization_id: String, pub created_at: String, pub updated_at: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateServerRequest {
    pub name: String, pub ip_address: String, pub port: Option<i32>,
    pub username: String, pub ssh_key_id: Option<String>, pub server_type: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateServerRequest {
    pub name: Option<String>, pub ip_address: Option<String>, pub port: Option<i32>,
    pub username: Option<String>, pub ssh_key_id: Option<String>,
}

pub async fn list_servers(State(_state): State<AppState>) -> Result<Json<Vec<ServerResponse>>, ApiError> { Ok(Json(vec![])) }
pub async fn create_server(State(_state): State<AppState>, Json(_body): Json<CreateServerRequest>) -> Result<Json<ServerResponse>, ApiError> { Err(ApiError::BadRequest("not implemented".into())) }
pub async fn get_server(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<ServerResponse>, ApiError> { Err(ApiError::NotFound("server not found".into())) }
pub async fn update_server(State(_state): State<AppState>, Path(_id): Path<String>, Json(_body): Json<UpdateServerRequest>) -> Result<Json<ServerResponse>, ApiError> { Err(ApiError::NotFound("server not found".into())) }
pub async fn delete_server(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"ok": true}))) }
pub async fn test_connection(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!({"connected": false, "message": "not implemented"}))) }
