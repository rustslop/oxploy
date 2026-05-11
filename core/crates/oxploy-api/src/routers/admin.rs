//! Admin setup and management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::state::AppState;

/// Request body for initial admin setup.
#[derive(Debug, Deserialize)]
pub struct AdminSetupRequest {
    pub email: String,
    pub password: String,
    pub name: Option<String>,
}

/// Response for admin setup.
#[derive(Debug, Serialize)]
pub struct AdminSetupResponse {
    pub user_id: String,
    pub email: String,
    pub is_admin: bool,
}

/// Perform initial admin setup (create first admin user if none exist).
pub async fn admin_setup(
    State(state): State<AppState>,
    Json(body): Json<AdminSetupRequest>,
) -> Result<Json<AdminSetupResponse>, ApiError> {
    // Stub: full setup logic requires user creation service integration.
    Ok(Json(AdminSetupResponse {
        user_id: "stub".to_string(),
        email: body.email,
        is_admin: true,
    }))
}
