//! User management endpoints.

use axum::{extract::{Path, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct UserResponse {
    pub id: String,
    pub email: String,
    pub is_admin: bool,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub avatar_url: Option<String>,
    pub created_at: String,
}

pub async fn get_current_user(State(_state): State<AppState>) -> Result<Json<UserResponse>, ApiError> {
    Err(ApiError::Unauthorized)
}

pub async fn list_users(State(_state): State<AppState>) -> Result<Json<Vec<UserResponse>>, ApiError> {
    Ok(Json(vec![]))
}

#[derive(Debug, Deserialize)]
pub struct CreateUserRequest {
    pub email: String,
    pub password: String,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
}

pub async fn create_user(State(_state): State<AppState>, Json(_body): Json<CreateUserRequest>) -> Result<Json<UserResponse>, ApiError> {
    Err(ApiError::BadRequest("not implemented".into()))
}

pub async fn get_user(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<UserResponse>, ApiError> {
    Err(ApiError::NotFound("user not found".into()))
}

#[derive(Debug, Deserialize)]
pub struct UpdateUserRequest {
    pub email: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub password: Option<String>,
}

pub async fn update_user(State(_state): State<AppState>, Path(_id): Path<String>, Json(_body): Json<UpdateUserRequest>) -> Result<Json<UserResponse>, ApiError> {
    Err(ApiError::NotFound("user not found".into()))
}

pub async fn delete_user(State(_state): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({"ok": true})))
}
