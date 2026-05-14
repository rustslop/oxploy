//! Admin setup and management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use crate::error::ApiError;
use crate::state::AppState;
use axum::{Json, extract::State};
use garde::Validate;
use oxploy_auth::hash_password;
use oxploy_infra::db::services::auth as auth_service;
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Request body for initial admin setup.
#[derive(Debug, Deserialize, Validate)]
pub struct AdminSetupRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
    #[garde(length(min = 8, max = 128))]
    pub password: String,
    #[garde(length(max = 100))]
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
#[instrument(skip_all)]
pub async fn admin_setup(
    State(state): State<AppState>,
    Json(body): Json<AdminSetupRequest>,
) -> Result<Json<AdminSetupResponse>, ApiError> {
    body.validate()?;
    // Check if any admin already exists
    let existing_admins = auth_service::find_all_users(&state.db).await?;
    let has_admin = existing_admins.iter().any(|u| u.role == "admin");

    if has_admin {
        return Err(ApiError::Conflict(
            "An admin user already exists. Setup can only be performed once.".to_string(),
        ));
    }

    // Hash the password
    let hash = hash_password(&body.password)?;

    // Create the admin user
    let user = auth_service::create_user(&state.db, body.email.clone(), true).await?;

    // Create credentials account
    auth_service::create_account(
        &state.db,
        user.id.clone(),
        "credentials".to_owned(),
        ulid::Ulid::new().to_string(),
        Some(hash),
    )
    .await?;

    tracing::info!(user_id = %user.id, email = %body.email, "Admin user created via setup endpoint");

    Ok(Json(AdminSetupResponse { user_id: user.id, email: body.email, is_admin: true }))
}
