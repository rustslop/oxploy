//! Platform settings endpoints.
use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Serialize, Deserialize)] pub struct SettingsResponse { pub registry_url: Option<String>, pub docker_socket: Option<String>, pub data_dir: Option<String>, pub traefik_dashboard: Option<bool> }
#[derive(Debug, Deserialize)] pub struct UpdateSettingsRequest { pub registry_url: Option<String>, pub docker_socket: Option<String>, pub data_dir: Option<String>, pub traefik_dashboard: Option<bool> }

pub async fn get_settings(State(_s): State<AppState>) -> Result<Json<SettingsResponse>, ApiError> { Ok(Json(SettingsResponse { registry_url: None, docker_socket: None, data_dir: None, traefik_dashboard: None })) }
pub async fn update_settings(State(_s): State<AppState>, Json(_b): Json<UpdateSettingsRequest>) -> Result<Json<SettingsResponse>, ApiError> { Err(ApiError::BadRequest("not implemented".into())) }
