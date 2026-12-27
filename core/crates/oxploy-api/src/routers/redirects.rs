//! URL redirect rule endpoints.

#![allow(missing_docs)]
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
use oxploy_traefik::middleware::{RedirectConfig, config_to_yaml, generate_app_middlewares};
use sea_orm::{ActiveModelTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for redirect resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RedirectResponse {
    pub id: String,
    pub regex: String,
    pub replacement: String,
    pub permanent: bool,
    pub unique_config_key: Option<i32>,
    pub created_at: String,
    pub application_id: String,
}

impl From<oxploy_infra::db::entities::redirect::Model> for RedirectResponse {
    fn from(m: oxploy_infra::db::entities::redirect::Model) -> Self {
        Self {
            id: m.redirect_id,
            regex: m.regex,
            replacement: m.replacement,
            permanent: m.permanent,
            unique_config_key: m.unique_config_key,
            created_at: m.created_at,
            application_id: m.application_id,
        }
    }
}

/// List all redirects.
async fn redirect_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<oxploy_infra::db::entities::redirect::Model, ApiError> {
    let missing = || ApiError::NotFound(format!("redirect {id} not found"));
    let row = oxploy_infra::db::services::infra::find_redirect_by_id(db, id)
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
    path = "/redirects",
    operation_id = "redirects_list_redirects",
    tag = "redirects",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<RedirectResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_redirects(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<RedirectResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    if !visible.unrestricted() {
        use sea_orm::EntityTrait as _;
        let mine: Vec<RedirectResponse> = oxploy_infra::db::entities::redirect::Entity::find()
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|row| visible.service(&row.application_id))
            .map(RedirectResponse::from)
            .collect();
        let total = mine.len();
        return Ok(Json(PaginatedResponse::from_slice(mine, &params, total)));
    }
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::redirect::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<RedirectResponse> =
        result.data.into_iter().map(RedirectResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a redirect.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateRedirectRequest {
    #[garde(length(min = 1, max = 1000))]
    pub regex: String,
    #[garde(length(min = 1, max = 1000))]
    pub replacement: String,
    #[garde(skip)]
    pub permanent: Option<bool>,
    #[garde(length(min = 1, max = 255))]
    pub application_id: String,
}

/// Create a new redirect.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/redirects",
    operation_id = "redirects_create_redirect",
    tag = "redirects",
    request_body = CreateRedirectRequest,
    responses((status = OK, body = RedirectResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_redirect(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRedirectRequest>,
) -> Result<Json<RedirectResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    super::ownership::application(&auth, &state.db, &body.application_id, Action::Create).await?;
    proxy_sync::require_application_supported(
        &state.db,
        &body.application_id,
        &[oxploy_proxy::ProxyFeature::Redirects],
    )
    .await?;
    let item = oxploy_infra::db::services::infra::create_redirect(
        &state.db,
        body.regex,
        body.replacement,
        body.permanent.unwrap_or(false),
        body.application_id.clone(),
    )
    .await?;
    proxy_sync::sync_application_proxy(&state.db, &item.application_id, &state.config.data_dir)
        .await;
    Ok(Json(RedirectResponse::from(item)))
}

/// Request body for updating a redirect.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateRedirectRequest {
    #[garde(length(min = 1, max = 1000))]
    pub regex: Option<String>,
    #[garde(length(min = 1, max = 1000))]
    pub replacement: Option<String>,
    #[garde(skip)]
    pub permanent: Option<bool>,
}

/// Update a redirect by ID and apply the change to the live proxy config
/// (proxy-domains task 7).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/redirects/{id}",
    operation_id = "redirects_update_redirect",
    tag = "redirects",
    params(("id" = String, Path)),
    request_body = UpdateRedirectRequest,
    responses((status = OK, body = RedirectResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_redirect(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateRedirectRequest>,
) -> Result<Json<RedirectResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let existing = redirect_for(&auth, &state.db, &id, Action::Update).await?;

    proxy_sync::require_application_supported(
        &state.db,
        &existing.application_id,
        &[oxploy_proxy::ProxyFeature::Redirects],
    )
    .await?;

    let mut active: oxploy_infra::db::entities::redirect::ActiveModel = existing.into();
    if let Some(regex) = body.regex {
        active.regex = Set(regex);
    }
    if let Some(replacement) = body.replacement {
        active.replacement = Set(replacement);
    }
    if let Some(permanent) = body.permanent {
        active.permanent = Set(permanent);
    }
    let updated = active.update(&state.db).await?;

    proxy_sync::sync_application_proxy(&state.db, &updated.application_id, &state.config.data_dir)
        .await;
    Ok(Json(RedirectResponse::from(updated)))
}

/// Get a redirect by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/redirects/{id}",
    operation_id = "redirects_get_redirect",
    tag = "redirects",
    params(("id" = String, Path)),
    responses((status = OK, body = RedirectResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_redirect(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RedirectResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let item = redirect_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(RedirectResponse::from(item)))
}

/// Delete a redirect by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/redirects/{id}",
    operation_id = "redirects_delete_redirect",
    tag = "redirects",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_redirect(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    let existing = redirect_for(&auth, &state.db, &id, Action::Delete).await?;
    let application_id = existing.application_id;
    oxploy_infra::db::services::infra::delete_redirect(&state.db, &id).await?;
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

/// Generate a Traefik redirect middleware config from a redirect entry.
///
/// Looks up the redirect entry by ID, fetches all sibling redirect entries
/// for the same application, and produces a complete middleware config YAML.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/redirects/{id}/generate-config",
    operation_id = "redirects_generate_redirect_config",
    tag = "redirects",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn generate_redirect_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GenerateConfigResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    let entry = redirect_for(&auth, &state.db, &id, Action::Read).await?;

    // Fetch all redirect entries for the same application to build a complete config.
    let all_redirects = oxploy_infra::db::services::infra::find_redirects_by_application(
        &state.db,
        &entry.application_id,
    )
    .await?;

    let redirect_configs: Vec<RedirectConfig> = all_redirects
        .into_iter()
        .map(|r| RedirectConfig {
            regex: r.regex,
            replacement: r.replacement,
            permanent: r.permanent,
            unique_config_key: r.unique_config_key,
        })
        .collect();

    let config = generate_app_middlewares(&entry.application_id, &[], &redirect_configs);
    let yaml = config_to_yaml(&config)?;

    let middleware_names = config.http.middlewares.keys().cloned().collect();

    Ok(Json(GenerateConfigResponse { app_name: entry.application_id, yaml, middleware_names }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- RedirectResponse (Serialize) ----

    #[test]
    fn test_redirect_response_serialize_full() {
        let resp = RedirectResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            regex: "^https://old\\.example\\.com/(.*)".into(),
            replacement: "https://new.example.com/$1".into(),
            permanent: true,
            unique_config_key: Some(1),
            created_at: "2025-06-15T10:00:00Z".into(),
            application_id: "app-123".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize RedirectResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["regex"], "^https://old\\.example\\.com/(.*)");
        assert_eq!(json["replacement"], "https://new.example.com/$1");
        assert_eq!(json["permanent"], true);
        assert_eq!(json["unique_config_key"], 1);
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
        assert_eq!(json["application_id"], "app-123");
    }

    #[test]
    fn test_redirect_response_serialize_temporary_no_config_key() {
        let resp = RedirectResponse {
            id: "01J0000000000000000000001".into(),
            regex: "^/old-path/(.*)".into(),
            replacement: "/new-path/$1".into(),
            permanent: false,
            unique_config_key: None,
            created_at: "2025-01-01T00:00:00Z".into(),
            application_id: "app-456".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["permanent"], false);
        assert_eq!(json["unique_config_key"], serde_json::Value::Null);
    }

    // ---- CreateRedirectRequest (Deserialize) ----

    #[test]
    fn test_create_redirect_request_deserialize_minimal() {
        let raw = r#"{
            "regex":"^https://old.com/(.*)",
            "replacement":"https://new.com/$1",
            "application_id":"app-1"
        }"#;
        let req: CreateRedirectRequest =
            serde_json::from_str(raw).expect("deserialize minimal redirect");
        assert_eq!(req.regex, "^https://old.com/(.*)");
        assert_eq!(req.replacement, "https://new.com/$1");
        assert!(req.permanent.is_none());
        assert_eq!(req.application_id, "app-1");
    }

    #[test]
    fn test_create_redirect_request_deserialize_full() {
        let raw = r#"{
            "regex":"^/legacy/(.*)",
            "replacement":"/v2/$1",
            "permanent":true,
            "application_id":"app-2"
        }"#;
        let req: CreateRedirectRequest =
            serde_json::from_str(raw).expect("deserialize full redirect");
        assert_eq!(req.regex, "^/legacy/(.*)");
        assert_eq!(req.replacement, "/v2/$1");
        assert_eq!(req.permanent, Some(true));
    }

    #[test]
    fn test_create_redirect_request_deserialize_permanent_false() {
        let raw = r#"{
            "regex":"^/a/(.*)",
            "replacement":"/b/$1",
            "permanent":false,
            "application_id":"app-3"
        }"#;
        let req: CreateRedirectRequest =
            serde_json::from_str(raw).expect("deserialize permanent=false");
        assert_eq!(req.permanent, Some(false));
    }

    #[test]
    fn test_create_redirect_request_validate_valid() {
        let req = CreateRedirectRequest {
            regex: "^https://old.com/(.*)".into(),
            replacement: "https://new.com/$1".into(),
            permanent: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_redirect_request_validate_empty_regex_fails() {
        let req = CreateRedirectRequest {
            regex: String::new(),
            replacement: "https://new.com/$1".into(),
            permanent: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_redirect_request_validate_empty_replacement_fails() {
        let req = CreateRedirectRequest {
            regex: "^https://old.com/(.*)".into(),
            replacement: String::new(),
            permanent: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_redirect_request_validate_empty_application_id_fails() {
        let req = CreateRedirectRequest {
            regex: "^/old/(.*)".into(),
            replacement: "/new/$1".into(),
            permanent: None,
            application_id: String::new(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_redirect_request_validate_long_regex_fails() {
        let long_regex = "a".repeat(1001);
        let req = CreateRedirectRequest {
            regex: long_regex,
            replacement: "/new".into(),
            permanent: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_redirect_request_validate_long_replacement_fails() {
        let long_replacement = "b".repeat(1001);
        let req = CreateRedirectRequest {
            regex: "^/old".into(),
            replacement: long_replacement,
            permanent: None,
            application_id: "app-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_redirect_request_validate_long_application_id_fails() {
        let long_id = "c".repeat(256);
        let req = CreateRedirectRequest {
            regex: "^/old".into(),
            replacement: "/new".into(),
            permanent: None,
            application_id: long_id,
        };
        assert!(req.validate().is_err());
    }

    // ---- GenerateConfigResponse (Serialize) ----

    #[test]
    fn test_generate_config_response_serialize_full() {
        let resp = GenerateConfigResponse {
            app_name: "my-app".into(),
            yaml: "http:\n  middlewares:\n    redirect-my-app:\n      redirectRegex: ...\n".into(),
            middleware_names: vec!["redirect-my-app".into(), "auth-my-app".into()],
        };
        let json = serde_json::to_value(&resp).expect("serialize GenerateConfigResponse");
        assert_eq!(json["app_name"], "my-app");
        assert!(json["yaml"].as_str().unwrap().contains("middlewares"));
        assert_eq!(json["middleware_names"].as_array().unwrap().len(), 2);
        assert_eq!(json["middleware_names"][0], "redirect-my-app");
        assert_eq!(json["middleware_names"][1], "auth-my-app");
    }

    #[test]
    fn test_generate_config_response_serialize_empty_middlewares() {
        let resp = GenerateConfigResponse {
            app_name: "empty-app".into(),
            yaml: "http:\n  middlewares: {}\n".into(),
            middleware_names: vec![],
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["app_name"], "empty-app");
        assert_eq!(json["middleware_names"].as_array().unwrap().len(), 0);
    }
}
