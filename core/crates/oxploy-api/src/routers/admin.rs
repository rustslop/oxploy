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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- AdminSetupRequest (Deserialize + Validate) ----

    #[test]
    fn test_admin_setup_request_deserialize_minimal() {
        let raw = r#"{"email":"admin@example.com","password":"longpassword123"}"#;
        let req: AdminSetupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email, "admin@example.com");
        assert_eq!(req.password, "longpassword123");
        assert!(req.name.is_none());
    }

    #[test]
    fn test_admin_setup_request_deserialize_full() {
        let raw = r#"{"email":"admin@example.com","password":"supersecret1","name":"Admin User"}"#;
        let req: AdminSetupRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.email, "admin@example.com");
        assert_eq!(req.password, "supersecret1");
        assert_eq!(req.name.as_deref(), Some("Admin User"));
    }

    #[test]
    fn test_admin_setup_request_deserialize_null_name() {
        let raw = r#"{"email":"admin@example.com","password":"password123","name":null}"#;
        let req: AdminSetupRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.name.is_none());
    }

    #[test]
    fn test_admin_setup_request_validate_valid() {
        let req = AdminSetupRequest {
            email: "admin@example.com".into(),
            password: "longpassword123".into(),
            name: Some("Admin".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_admin_setup_request_validate_invalid_email() {
        let req = AdminSetupRequest {
            email: "not-an-email".into(),
            password: "longpassword123".into(),
            name: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_admin_setup_request_validate_password_too_short() {
        let req = AdminSetupRequest {
            email: "admin@example.com".into(),
            password: "short".into(),
            name: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_admin_setup_request_validate_empty_email() {
        let req = AdminSetupRequest {
            email: "".into(),
            password: "longpassword123".into(),
            name: None,
        };
        assert!(req.validate().is_err());
    }

    // ---- AdminSetupResponse (Serialize) ----

    #[test]
    fn test_admin_setup_response_serialize() {
        let resp = AdminSetupResponse {
            user_id: "01JABCDEF0123456789ABCDEF".into(),
            email: "admin@example.com".into(),
            is_admin: true,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["user_id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["email"], "admin@example.com");
        assert_eq!(json["is_admin"], true);
    }
}
