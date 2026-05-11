//! Docker operations endpoints.
use axum::{extract::{Path, State}, Json};
use crate::error::ApiError;
use crate::state::AppState;

pub async fn list_containers(State(_s): State<AppState>) -> Result<Json<serde_json::Value>, ApiError> { Ok(Json(serde_json::json!([]))) }
pub async fn inspect_container(State(_s): State<AppState>, Path(_id): Path<String>) -> Result<Json<serde_json::Value>, ApiError> { Err(ApiError::NotFound("container not found".into())) }
