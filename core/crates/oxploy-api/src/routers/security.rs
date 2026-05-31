//! Basic-auth security entry endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_traefik::middleware::{SecurityConfig, config_to_yaml, generate_app_middlewares};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for security resources.
#[derive(Debug, Serialize)]
pub struct SecurityResponse {
    pub id: String,
    pub username: String,
    pub created_at: String,
    pub application_id: String,
}

impl From<oxploy_infra::db::entities::security::Model> for SecurityResponse {
    fn from(m: oxploy_infra::db::entities::security::Model) -> Self {
        Self {
            id: m.security_id,
            username: m.username,
            created_at: m.created_at,
            application_id: m.application_id,
        }
    }
}

/// List all security entries.
#[instrument(skip_all)]
pub async fn list_security(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SecurityResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::security::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<SecurityResponse> =
        result.data.into_iter().map(SecurityResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a security entry.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateSecurityRequest {
    #[garde(length(min = 1, max = 255))]
    pub username: String,
    #[garde(length(min = 1, max = 255))]
    pub password: String,
    #[garde(length(min = 1, max = 255))]
    pub application_id: String,
}

/// Create a new security entry.
#[instrument(skip_all)]
pub async fn create_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSecurityRequest>,
) -> Result<Json<SecurityResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    let item = oxploy_infra::db::services::infra::create_security(
        &state.db,
        body.username,
        body.password,
        body.application_id,
    )
    .await?;
    Ok(Json(SecurityResponse::from(item)))
}

/// Get a security entry by ID.
#[instrument(skip_all)]
pub async fn get_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SecurityResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = oxploy_infra::db::services::infra::find_security_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("security {id} not found")))?;
    Ok(Json(SecurityResponse::from(item)))
}

/// Request body for updating a security entry.
///
/// Maps to: `dokploy/server/api/routers/security.ts` -> `update`
/// Schema: `apiUpdateSecurity` picks { securityId, username, password } (all required).
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateSecurityRequest {
    #[garde(length(min = 1, max = 255))]
    pub username: String,
    #[garde(length(min = 1, max = 255))]
    pub password: String,
}

/// Update a security entry by ID.
///
/// Maps to: `dokploy/server/api/routers/security.ts` -> `update`
///
/// Updates the username and password of an existing security entry.
/// In Dokploy, this also removes the old Traefik middleware and creates a new one
/// within a transaction. The Oxploy implementation delegates middleware regeneration
/// to the caller (via the `/security/{id}/generate-config` endpoint).
#[instrument(skip_all)]
pub async fn update_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSecurityRequest>,
) -> Result<Json<SecurityResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let item =
        oxploy_infra::db::services::infra::update_security(&state.db, &id, body.username, body.password)
            .await?;
    Ok(Json(SecurityResponse::from(item)))
}

/// Delete a security entry by ID.
#[instrument(skip_all)]
pub async fn delete_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    oxploy_infra::db::services::infra::delete_security(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Response for the generated Traefik middleware config.
#[derive(Debug, Serialize)]
pub struct GenerateConfigResponse {
    /// The application name used as the config key.
    pub app_name: String,
    /// The generated Traefik dynamic config YAML.
    pub yaml: String,
    /// Names of the middlewares that were generated.
    pub middleware_names: Vec<String>,
}

/// Generate a Traefik basic-auth middleware config from a security entry.
///
/// Looks up the security entry by ID, fetches all sibling security entries
/// for the same application, and produces a complete middleware config YAML.
#[instrument(skip_all)]
pub async fn generate_security_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GenerateConfigResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let entry = oxploy_infra::db::services::infra::find_security_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("security {id} not found")))?;

    // Fetch all security entries for the same application to build a complete middleware.
    let all_security = oxploy_infra::db::services::infra::find_securities_by_application(
        &state.db,
        &entry.application_id,
    )
    .await?;

    let security_configs: Vec<SecurityConfig> = all_security
        .into_iter()
        .map(|s| SecurityConfig { username: s.username, password: s.password })
        .collect();

    let config = generate_app_middlewares(&entry.application_id, &security_configs, &[]);
    let yaml = config_to_yaml(&config)?;

    let middleware_names = config.http.middlewares.keys().cloned().collect();

    Ok(Json(GenerateConfigResponse { app_name: entry.application_id, yaml, middleware_names }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- SecurityResponse (Serialize) ----

    #[test]
    fn test_security_response_serialize_full() {
        let resp = SecurityResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            username: "admin".into(),
            created_at: "2025-06-15T10:00:00Z".into(),
            application_id: "app-123".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize SecurityResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["username"], "admin");
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
        assert_eq!(json["application_id"], "app-123");
    }

    #[test]
    fn test_security_response_serialize_minimal() {
        let resp = SecurityResponse {
            id: "01J0000000000000000000001".into(),
            username: "user".into(),
            created_at: "2025-01-01T00:00:00Z".into(),
            application_id: "app-456".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["username"], "user");
        assert_eq!(json["application_id"], "app-456");
    }

    // ---- CreateSecurityRequest (Deserialize) ----

    #[test]
    fn test_create_security_request_deserialize_minimal() {
        let raw = r#"{
            "username":"admin",
            "password":"s3cret",
            "application_id":"app-1"
        }"#;
        let req: CreateSecurityRequest =
            serde_json::from_str(raw).expect("deserialize minimal security");
        assert_eq!(req.username, "admin");
        assert_eq!(req.password, "s3cret");
        assert_eq!(req.application_id, "app-1");
    }

    #[test]
    fn test_create_security_request_deserialize_with_special_chars() {
        let raw = r#"{
            "username":"user@example.com",
            "password":"p@$$w0rd!#%&*()",
            "application_id":"app-special"
        }"#;
        let req: CreateSecurityRequest =
            serde_json::from_str(raw).expect("deserialize security with special chars");
        assert_eq!(req.username, "user@example.com");
        assert_eq!(req.password, "p@$$w0rd!#%&*()");
        assert_eq!(req.application_id, "app-special");
    }

    #[test]
    fn test_create_security_request_validate_valid() {
        let req = CreateSecurityRequest {
            username: "admin".into(),
            password: "password123".into(),
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_security_request_validate_empty_username_fails() {
        let req = CreateSecurityRequest {
            username: String::new(),
            password: "password123".into(),
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_security_request_validate_empty_password_fails() {
        let req = CreateSecurityRequest {
            username: "admin".into(),
            password: String::new(),
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_security_request_validate_empty_application_id_fails() {
        let req = CreateSecurityRequest {
            username: "admin".into(),
            password: "password123".into(),
            application_id: String::new(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_security_request_validate_long_username_fails() {
        let long_username = "u".repeat(256);
        let req = CreateSecurityRequest {
            username: long_username,
            password: "password123".into(),
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_security_request_validate_long_password_fails() {
        let long_password = "p".repeat(256);
        let req = CreateSecurityRequest {
            username: "admin".into(),
            password: long_password,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_security_request_validate_long_application_id_fails() {
        let long_id = "a".repeat(256);
        let req = CreateSecurityRequest {
            username: "admin".into(),
            password: "password123".into(),
            application_id: long_id,
        };
        assert!(req.validate().is_err());
    }

    // ---- GenerateConfigResponse (Serialize) ----

    #[test]
    fn test_generate_config_response_serialize_full() {
        let resp = GenerateConfigResponse {
            app_name: "my-app".into(),
            yaml: "http:\n  middlewares:\n    auth-my-app:\n      basicAuth: ...\n".into(),
            middleware_names: vec!["auth-my-app".into()],
        };
        let json = serde_json::to_value(&resp).expect("serialize GenerateConfigResponse");
        assert_eq!(json["app_name"], "my-app");
        assert!(json["yaml"].as_str().unwrap().contains("middlewares"));
        assert_eq!(json["middleware_names"].as_array().unwrap().len(), 1);
        assert_eq!(json["middleware_names"][0], "auth-my-app");
    }

    #[test]
    fn test_generate_config_response_serialize_empty_middlewares() {
        let resp = GenerateConfigResponse {
            app_name: "no-auth-app".into(),
            yaml: "http:\n  middlewares: {}\n".into(),
            middleware_names: vec![],
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["app_name"], "no-auth-app");
        assert_eq!(json["middleware_names"].as_array().unwrap().len(), 0);
    }

    // ---- UpdateSecurityRequest (Deserialize + Validate) ----

    #[test]
    fn test_update_security_request_deserialize() {
        let raw = r#"{"username":"newadmin","password":"newpass123"}"#;
        let req: UpdateSecurityRequest = serde_json::from_str(raw).expect("deserialize update");
        assert_eq!(req.username, "newadmin");
        assert_eq!(req.password, "newpass123");
    }

    #[test]
    fn test_update_security_request_deserialize_with_special_chars() {
        let raw = r#"{"username":"user+tag@example.com","password":"p@$$w0rd!#%&*()"}"#;
        let req: UpdateSecurityRequest =
            serde_json::from_str(raw).expect("deserialize update with special chars");
        assert_eq!(req.username, "user+tag@example.com");
        assert_eq!(req.password, "p@$$w0rd!#%&*()");
    }

    #[test]
    fn test_update_security_request_validate_valid() {
        let req =
            UpdateSecurityRequest { username: "admin".into(), password: "password123".into() };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_security_request_validate_empty_username_fails() {
        let req =
            UpdateSecurityRequest { username: String::new(), password: "password123".into() };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_security_request_validate_empty_password_fails() {
        let req = UpdateSecurityRequest { username: "admin".into(), password: String::new() };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_security_request_validate_long_username_fails() {
        let req = UpdateSecurityRequest {
            username: "u".repeat(256),
            password: "password123".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_security_request_validate_long_password_fails() {
        let req = UpdateSecurityRequest {
            username: "admin".into(),
            password: "p".repeat(256),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_security_request_validate_max_length_ok() {
        let req = UpdateSecurityRequest {
            username: "u".repeat(255),
            password: "p".repeat(255),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_security_request_deserialize_missing_username_rejects() {
        let raw = r#"{"password":"newpass123"}"#;
        let result: Result<UpdateSecurityRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }

    #[test]
    fn test_update_security_request_deserialize_missing_password_rejects() {
        let raw = r#"{"username":"admin"}"#;
        let result: Result<UpdateSecurityRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }

    #[test]
    fn test_update_security_request_deserialize_extra_fields_ignored() {
        let raw = r#"{"username":"admin","password":"pass123","application_id":"app-1"}"#;
        let req: UpdateSecurityRequest =
            serde_json::from_str(raw).expect("extra fields ignored on update");
        assert_eq!(req.username, "admin");
        assert_eq!(req.password, "pass123");
    }
}
