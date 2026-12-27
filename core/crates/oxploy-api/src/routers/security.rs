//! Basic-auth security entry endpoints.

#![allow(missing_docs)]
use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::routers::proxy_sync;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_traefik::middleware::{SecurityConfig, config_to_yaml, generate_app_middlewares};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for security resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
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

/// Scoping query for the security list (J-17, run 6): `application_id`
/// scopes the list to one application; without it the behavior is unchanged.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListSecurityQuery {
    /// Scope to one application.
    pub application_id: Option<String>,
    /// Page number (1-based).
    pub page: Option<usize>,
    /// Items per page.
    pub per_page: Option<usize>,
}

impl ListSecurityQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

/// List security entries, optionally scoped by application.
async fn security_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<oxploy_infra::db::entities::security::Model, ApiError> {
    let missing = || ApiError::NotFound(format!("security {id} not found"));
    let row = oxploy_infra::db::services::infra::find_security_by_id(db, id)
        .await?
        .ok_or_else(missing)?;
    super::ownership::application(auth, db, &row.application_id, action).await.map_err(
        |error| match error {
            ApiError::NotFound(_) => missing(),
            other => other,
        },
    )?;
    Ok(row)
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/security",
    operation_id = "security_list_security",
    tag = "security",
    params(ListSecurityQuery),
    responses((status = OK, body = PaginatedResponse<SecurityResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_security(
    auth: AuthUser,
    Query(query): Query<ListSecurityQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SecurityResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let params = query.pagination();
    if let Some(app_id) = query.application_id.as_deref() {
        super::ownership::application(&auth, &state.db, app_id, Action::Read).await?;
    }
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    let rows =
        if let Some(app_id) = query.application_id {
            oxploy_infra::db::entities::security::Entity::find()
                .filter(oxploy_infra::db::entities::security::Column::ApplicationId.eq(app_id))
                .all(&state.db)
                .await?
        } else if !visible.unrestricted() {
            oxploy_infra::db::entities::security::Entity::find()
                .all(&state.db)
                .await?
                .into_iter()
                .filter(|row| visible.service(&row.application_id))
                .collect()
        } else {
            oxploy_infra::db::services::infra::paginate::<
                oxploy_infra::db::entities::security::Entity,
            >(&state.db, params.page as u64, params.limit())
            .await?
            .data
        };
    let total = rows.len();
    let items: Vec<SecurityResponse> = rows.into_iter().map(SecurityResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating a security entry.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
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
#[utoipa::path(
    post,
    path = "/security",
    operation_id = "security_create_security",
    tag = "security",
    request_body = CreateSecurityRequest,
    responses((status = OK, body = SecurityResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSecurityRequest>,
) -> Result<Json<SecurityResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    super::ownership::application(&auth, &state.db, &body.application_id, Action::Create).await?;
    proxy_sync::require_application_supported(
        &state.db,
        &body.application_id,
        &[oxploy_proxy::ProxyFeature::BasicAuth],
    )
    .await?;
    // Seal the password at rest (P15.S03). It stays reversible — the proxy
    // config builders hash it per proxy (Traefik SHA-1 htpasswd, Caddy
    // bcrypt), so a one-way hash here could not serve both — and every
    // read opens it back with `decrypt_value`. With no data key the value
    // is stored as it is, as for every sealed column.
    let sealed_password = crypto::encrypt_value(state.encryption_key.as_deref(), &body.password)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let item = oxploy_infra::db::services::infra::create_security(
        &state.db,
        body.username,
        sealed_password,
        body.application_id.clone(),
    )
    .await?;
    // Basic-auth credentials changed — regenerate the live proxy config.
    proxy_sync::sync_application_proxy(&state.db, &item.application_id, &state.config.data_dir)
        .await;
    Ok(Json(SecurityResponse::from(item)))
}

/// Request body for updating a security entry.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateSecurityRequest {
    #[garde(length(min = 1, max = 255))]
    pub username: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub password: Option<String>,
}

/// Update a security entry by ID and apply the change to the live proxy
/// config (proxy-domains task 7).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/security/{id}",
    operation_id = "security_update_security",
    tag = "security",
    params(("id" = String, Path)),
    request_body = UpdateSecurityRequest,
    responses((status = OK, body = SecurityResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSecurityRequest>,
) -> Result<Json<SecurityResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let existing = security_for(&auth, &state.db, &id, Action::Update).await?;

    proxy_sync::require_application_supported(
        &state.db,
        &existing.application_id,
        &[oxploy_proxy::ProxyFeature::BasicAuth],
    )
    .await?;

    let mut active: oxploy_infra::db::entities::security::ActiveModel = existing.into();
    if let Some(username) = body.username {
        active.username = Set(username);
    }
    if let Some(password) = body.password {
        // Seal on update exactly as on create (see `create_security`).
        active.password = Set(crypto::encrypt_value(state.encryption_key.as_deref(), &password)
            .map_err(|e| ApiError::Internal(e.to_string()))?);
    }
    let updated = active.update(&state.db).await?;

    proxy_sync::sync_application_proxy(&state.db, &updated.application_id, &state.config.data_dir)
        .await;
    Ok(Json(SecurityResponse::from(updated)))
}

/// Get a security entry by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/security/{id}",
    operation_id = "security_get_security",
    tag = "security",
    params(("id" = String, Path)),
    responses((status = OK, body = SecurityResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SecurityResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = security_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(SecurityResponse::from(item)))
}

/// Delete a security entry by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/security/{id}",
    operation_id = "security_delete_security",
    tag = "security",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    let existing = security_for(&auth, &state.db, &id, Action::Delete).await?;
    let application_id = existing.application_id;
    oxploy_infra::db::services::infra::delete_security(&state.db, &id).await?;
    proxy_sync::sync_application_proxy(&state.db, &application_id, &state.config.data_dir).await;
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
#[utoipa::path(
    post,
    path = "/security/{id}/generate-config",
    operation_id = "security_generate_security_config",
    tag = "security",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn generate_security_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GenerateConfigResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let entry = security_for(&auth, &state.db, &id, Action::Read).await?;

    // Fetch all security entries for the same application to build a complete middleware.
    let all_security = oxploy_infra::db::services::infra::find_securities_by_application(
        &state.db,
        &entry.application_id,
    )
    .await?;

    // Open each sealed password before it goes into the middleware config;
    // legacy plaintext rows pass through unchanged.
    let mut security_configs: Vec<SecurityConfig> = Vec::with_capacity(all_security.len());
    for s in &all_security {
        let password = crypto::decrypt_value(state.encryption_key.as_deref(), &s.password)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        security_configs.push(SecurityConfig { username: s.username.clone(), password });
    }

    let config = generate_app_middlewares(&entry.application_id, &security_configs, &[]);
    let yaml = config_to_yaml(&config)?;

    let middleware_names = config.http.middlewares.keys().cloned().collect();

    Ok(Json(GenerateConfigResponse { app_name: entry.application_id, yaml, middleware_names }))
}

#[cfg(test)]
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
}
