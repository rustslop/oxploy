//! Scans, screenshots and credential checks (P22.S04, DEV-007, DEV-008 and
//! DEV-010) as panel endpoints.
//!
//! A scan runs Trivy on one image through the jobs layer -- the same code
//! the post-deploy hook runs -- and stores its summary per deployment, so
//! a deployed image has a vulnerability report. A screenshot is captured
//! on request and served back as the PNG it stored. Credential detection
//! reads the variables of one resource and reports likely credentials by
//! shape, with a preview that never holds the value; it makes no network
//! request. Verification happens only here, on an explicit ask, and only
//! for kinds with a safe verifier: a GitHub token against the GitHub API.
//! A database URL is never dialed to check it, because the host it names
//! is not ours to probe.

#![allow(missing_docs)]

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use oxploy_domain::devtools::detect_credential;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    application, compose as compose_entity, credential_check, deployment, image_scan, organization,
    project_group,
};
use oxploy_infra::db::services::env_var::{self, EnvVarRecord};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use crate::tenancy;

fn now() -> chrono::NaiveDateTime {
    chrono::Utc::now().naive_utc()
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ScanResponse {
    pub id: String,
    pub deployment_id: Option<String>,
    pub application_id: Option<String>,
    pub image: String,
    pub scanner: String,
    pub status: String,
    pub summary: Option<serde_json::Value>,
    pub error: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

fn scan_response(row: image_scan::Model) -> ScanResponse {
    ScanResponse {
        id: row.id,
        deployment_id: row.deployment_id,
        application_id: row.application_id,
        image: row.image,
        scanner: row.scanner,
        status: row.status,
        summary: row.summary.as_deref().and_then(|text| serde_json::from_str(text).ok()),
        error: row.error,
        created_at: row.created_at.to_string(),
        finished_at: row.finished_at.map(|time| time.to_string()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanRequest {
    pub image: Option<String>,
    pub deployment_id: Option<String>,
}

/// POST /applications/{id}/scans: scan one image now and store the report.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/applications/{id}/scans",
    params(("id" = String, Path)),
    operation_id = "devtools_scan_application",
    tag = "application",
    request_body = Object,
    responses((status = OK, body = ScanResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn scan_application(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<ScanRequest>,
) -> Result<Json<ScanResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = application::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    let image = body
        .image
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| app.docker_image.as_deref().filter(|value| !value.trim().is_empty()))
        .ok_or_else(|| {
            ApiError::BadRequest(
                "image is required: the application names no docker image to scan".to_owned(),
            )
        })?
        .to_owned();
    let ctx = state.resolve_server(app.server_id.as_deref()).await?;
    let row = oxploy_jobs::devtools::scan_image(
        &state.db,
        &ctx,
        body.deployment_id.as_deref(),
        Some(&id),
        &image,
    )
    .await
    .map_err(ApiError::Internal)?;
    Ok(Json(scan_response(row)))
}

/// GET /applications/{id}/scans: its stored scan reports, newest first.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/applications/{id}/scans",
    params(("id" = String, Path)),
    operation_id = "devtools_list_application_scans",
    tag = "application",
    responses((status = OK, body = Vec<ScanResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_application_scans(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<ScanResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let rows = image_scan::Entity::find()
        .filter(image_scan::Column::ApplicationId.eq(id))
        .order_by_desc(image_scan::Column::CreatedAt)
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(rows.into_iter().take(50).map(scan_response).collect()))
}

/// GET /deployments/{id}/scans: the scans stored for one deployment.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/{id}/scans",
    params(("id" = String, Path)),
    operation_id = "devtools_list_deployment_scans",
    tag = "deployment",
    responses((status = OK, body = Vec<ScanResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_deployment_scans(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<ScanResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let rows = image_scan::Entity::find()
        .filter(image_scan::Column::DeploymentId.eq(id))
        .order_by_desc(image_scan::Column::CreatedAt)
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(rows.into_iter().take(50).map(scan_response).collect()))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenshotRequest {
    pub url: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ScreenshotResponse {
    pub deployment_id: String,
    pub url: String,
    pub status: String,
    pub error: Option<String>,
    pub created_at: String,
}

async fn load_deployment(state: &AppState, id: &str) -> Result<deployment::Model, ApiError> {
    deployment::Entity::find_by_id(id.to_owned())
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("deployment {id} not found")))
}

/// POST /deployments/{id}/screenshot: capture the deployed address now.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/deployments/{id}/screenshot",
    params(("id" = String, Path)),
    operation_id = "devtools_capture_screenshot",
    tag = "deployment",
    request_body = Object,
    responses((status = OK, body = ScreenshotResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn capture_screenshot_handler(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<ScreenshotRequest>,
) -> Result<Json<ScreenshotResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Deployment)?;
    let deployment = load_deployment(&state, &id).await?;
    let application_id = deployment.application_id.clone().ok_or_else(|| {
        ApiError::BadRequest("the deployment holds no application to screenshot".to_owned())
    })?;
    let requested = body.url.as_deref().map(str::trim).filter(|value| !value.is_empty());
    let url = if let Some(url) = requested {
        url.to_owned()
    } else {
        let domains = oxploy_infra::db::services::infra::find_domains_by_application(
            &state.db,
            &application_id,
        )
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
        let Some(domain) = domains.into_iter().find(|entry| entry.enabled) else {
            return Err(ApiError::BadRequest(
                "the application has no enabled domain: pass url to name the address to capture"
                    .to_owned(),
            ));
        };
        let scheme = if domain.https { "https" } else { "http" };
        format!("{scheme}://{}", domain.host)
    };
    let parsed = reqwest::Url::parse(&url)
        .map_err(|_| ApiError::BadRequest("url is not an address".to_owned()))?;
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.username().is_empty() {
        return Err(ApiError::BadRequest(
            "url must be an http or https address without credentials".to_owned(),
        ));
    }
    oxploy_infra::outbound::check_url(&url)
        .map_err(|why| ApiError::BadRequest(format!("url is refused: {why}")))?;
    let ctx = state.resolve_server(deployment.server_id.as_deref()).await?;
    let row = oxploy_jobs::devtools::capture_screenshot(
        &state.db,
        &ctx,
        std::path::Path::new(&state.config.data_dir),
        &id,
        &url,
    )
    .await
    .map_err(ApiError::Internal)?;
    Ok(Json(ScreenshotResponse {
        deployment_id: row.deployment_id,
        url: row.url,
        status: row.status,
        error: row.error,
        created_at: row.created_at.to_string(),
    }))
}

/// GET /deployments/{id}/screenshot: the stored PNG of a deployment.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/{id}/screenshot",
    params(("id" = String, Path)),
    operation_id = "devtools_get_screenshot",
    tag = "deployment",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_screenshot(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Response, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let _ = load_deployment(&state, &id).await?;
    let row = oxploy_infra::db::entities::deployment_screenshot::Entity::find()
        .filter(
            oxploy_infra::db::entities::deployment_screenshot::Column::DeploymentId.eq(id.clone()),
        )
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound("no screenshot for this deployment".to_owned()))?;
    if row.status != "done" {
        return Err(ApiError::Conflict(format!(
            "the screenshot of this deployment is {}",
            row.status
        )));
    }
    let path = std::path::Path::new(&state.config.data_dir).join(&row.file_path);
    let bytes = tokio::fs::read(&path).await.map_err(|e| {
        ApiError::Unavailable(format!("the screenshot file could not be read: {e}"))
    })?;
    Ok((StatusCode::OK, [(axum::http::header::CONTENT_TYPE, "image/png")], bytes).into_response())
}

// ----------------------------------------------------------- Credential checks

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CredentialResponse {
    pub id: String,
    pub resource_type: String,
    pub resource_id: String,
    pub env_key: String,
    pub kind: String,
    pub confidence: String,
    pub value_preview: String,
    pub verified_status: String,
    pub verified_detail: Option<String>,
    pub checked_at: Option<String>,
    pub created_at: String,
}

fn credential_response(row: credential_check::Model) -> CredentialResponse {
    CredentialResponse {
        id: row.id,
        resource_type: row.resource_type,
        resource_id: row.resource_id,
        env_key: row.env_key,
        kind: row.kind,
        confidence: row.confidence,
        value_preview: row.value_preview,
        verified_status: row.verified_status,
        verified_detail: row.verified_detail,
        checked_at: row.checked_at.map(|time| time.to_string()),
        created_at: row.created_at.to_string(),
    }
}

/// The permission resource of one scan scope, and its variables.
async fn require_scope(
    state: &AppState,
    auth: &AuthUser,
    resource_type: &str,
    resource_id: &str,
) -> Result<(), ApiError> {
    match resource_type {
        "application" => {
            tenancy::require_application(auth, &state.db, resource_id, Action::Update).await
        }
        "compose" => tenancy::require_compose(auth, &state.db, resource_id, Action::Update).await,
        "project_group" => {
            let group = project_group::Entity::find_by_id(resource_id.to_owned())
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?
                .ok_or_else(|| {
                    ApiError::NotFound(format!("project_group {resource_id} not found"))
                })?;
            tenancy::require_project(auth, &state.db, &group.project_id).await.map(|_| ())
        }
        _ => Ok(()),
    }
}

async fn load_scope_vars(
    state: &AppState,
    resource_type: &str,
    resource_id: &str,
) -> Result<(ResourceType, Vec<EnvVarRecord>), ApiError> {
    let key = state.encryption_key.as_deref().map(|bytes| bytes.as_slice());
    let not_found = |what: &str| ApiError::NotFound(format!("{what} {resource_id} not found"));
    match resource_type {
        "application" => {
            let app = application::Entity::find_by_id(resource_id.to_owned())
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?
                .ok_or_else(|| not_found("application"))?;
            let vars = env_var::variables(
                &state.db,
                key,
                env_var::APPLICATION,
                resource_id,
                false,
                app.env.as_deref(),
            )
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
            Ok((ResourceType::Application, vars))
        }
        "compose" => {
            let row = compose_entity::Entity::find_by_id(resource_id.to_owned())
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?
                .ok_or_else(|| not_found("compose"))?;
            let vars = env_var::variables(
                &state.db,
                key,
                env_var::COMPOSE,
                resource_id,
                false,
                row.env.as_deref(),
            )
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
            Ok((ResourceType::Compose, vars))
        }
        "project_group" => {
            project_group::Entity::find_by_id(resource_id.to_owned())
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?
                .ok_or_else(|| not_found("project group"))?;
            let vars = env_var::variables(
                &state.db,
                key,
                env_var::PROJECT_GROUP,
                resource_id,
                false,
                None,
            )
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
            Ok((ResourceType::Project, vars))
        }
        "organization" => {
            organization::Entity::find_by_id(resource_id.to_owned())
                .one(&state.db)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?
                .ok_or_else(|| not_found("organization"))?;
            let vars =
                env_var::variables(&state.db, key, env_var::ORGANIZATION, resource_id, false, None)
                    .await
                    .map_err(|e| ApiError::Internal(e.to_string()))?;
            Ok((ResourceType::Organization, vars))
        }
        other => Err(ApiError::BadRequest(format!(
            "resource_type {other:?} is not application, compose, project_group or organization"
        ))),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialScanRequest {
    pub resource_type: String,
    pub resource_id: String,
}

/// POST /credential-checks: detect only. This path makes no network
/// request (P22.S04): the detector is a pure function of the variables.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/credential-checks",
    operation_id = "devtools_scan_credentials",
    tag = "application",
    request_body = Object,
    responses((status = OK, body = Vec<CredentialResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn scan_credentials(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    Json(body): Json<CredentialScanRequest>,
) -> Result<Json<Vec<CredentialResponse>>, ApiError> {
    let (permission, vars) =
        load_scope_vars(&state, &body.resource_type, &body.resource_id).await?;
    auth.require_permission(Action::Update, permission)?;
    auth.require_sensitive_access()?;
    require_scope(&state, &auth, &body.resource_type, &body.resource_id).await?;
    let mut found_keys: Vec<String> = Vec::new();
    let mut answered: Vec<CredentialResponse> = Vec::new();
    for record in &vars {
        let Some(detected) = detect_credential(&record.key, &record.value) else {
            continue;
        };
        found_keys.push(format!("{}:{}", record.key, detected.kind));
        let existing = credential_check::Entity::find()
            .filter(credential_check::Column::ResourceType.eq(body.resource_type.clone()))
            .filter(credential_check::Column::ResourceId.eq(body.resource_id.clone()))
            .filter(credential_check::Column::EnvKey.eq(record.key.clone()))
            .filter(credential_check::Column::Kind.eq(detected.kind))
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        let row = match existing {
            Some(row) => {
                let changed = row.value_preview != detected.value_preview;
                let mut active = row.into_active_model();
                active.confidence = Set(detected.confidence.to_owned());
                active.value_preview = Set(detected.value_preview.clone());
                if changed {
                    active.verified_status = Set("unverified".to_owned());
                    active.verified_detail = Set(None);
                    active.checked_by = Set(None);
                    active.checked_at = Set(None);
                }
                active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?
            }
            None => credential_check::ActiveModel {
                id: Set(ulid::Ulid::new().to_string()),
                resource_type: Set(body.resource_type.clone()),
                resource_id: Set(body.resource_id.clone()),
                env_key: Set(record.key.clone()),
                kind: Set(detected.kind.to_owned()),
                confidence: Set(detected.confidence.to_owned()),
                value_preview: Set(detected.value_preview.clone()),
                verified_status: Set("unverified".to_owned()),
                verified_detail: Set(None),
                checked_by: Set(None),
                checked_at: Set(None),
                created_at: Set(now()),
            }
            .insert(&state.db)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?,
        };
        answered.push(credential_response(row));
    }
    // Rows for variables or kinds that no longer detect are stale: a
    // removed variable leaves no finding behind.
    let rows = credential_check::Entity::find()
        .filter(credential_check::Column::ResourceType.eq(body.resource_type.clone()))
        .filter(credential_check::Column::ResourceId.eq(body.resource_id.clone()))
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    for row in rows {
        let marker = format!("{}:{}", row.env_key, row.kind);
        if !found_keys.contains(&marker) {
            let _ = credential_check::Entity::delete_by_id(row.id).exec(&state.db).await;
        }
    }
    answered.sort_by(|a, b| a.env_key.cmp(&b.env_key).then(a.kind.cmp(&b.kind)));
    Ok(Json(answered))
}

/// GET /credential-checks/{resource_type}/{resource_id}: its stored
/// findings.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/credential-checks/{resource_type}/{resource_id}",
    params(("resource_type" = String, Path), ("resource_id" = String, Path)),
    operation_id = "devtools_list_credentials",
    tag = "application",
    responses((status = OK, body = Vec<CredentialResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_credentials(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path((resource_type, resource_id)): axum::extract::Path<(String, String)>,
) -> Result<Json<Vec<CredentialResponse>>, ApiError> {
    let (permission, _) = load_scope_vars(&state, &resource_type, &resource_id).await?;
    auth.require_permission(Action::Update, permission)?;
    auth.require_sensitive_access()?;
    require_scope(&state, &auth, &resource_type, &resource_id).await?;
    let rows = credential_check::Entity::find()
        .filter(credential_check::Column::ResourceType.eq(resource_type))
        .filter(credential_check::Column::ResourceId.eq(resource_id))
        .order_by_asc(credential_check::Column::EnvKey)
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(rows.into_iter().map(credential_response).collect()))
}

/// Verify one finding, on an explicit ask. Only kinds with a verifier that
/// does not dial a host out of the value itself are checked.
async fn verify_value(kind: &str, value: &str) -> (String, String) {
    if kind == "github_token" {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build();
        let client = match client {
            Ok(client) => client,
            Err(_) => {
                return ("unknown".to_owned(), "the verifier client could not be made".to_owned());
            }
        };
        match client
            .get("https://api.github.com/user")
            .header("Accept", "application/vnd.github+json")
            .bearer_auth(value)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                ("valid".to_owned(), "GitHub accepted the token".to_owned())
            }
            Ok(response) if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
                ("invalid".to_owned(), "GitHub refused the token".to_owned())
            }
            Ok(response) => {
                ("unknown".to_owned(), format!("GitHub answered {}", response.status()))
            }
            Err(error) => ("unknown".to_owned(), format!("GitHub could not be asked: {error}")),
        }
    } else if kind == "database_url_with_password" {
        (
            "unknown".to_owned(),
            "not verified: checking it would dial the host the value names".to_owned(),
        )
    } else {
        (
            "unknown".to_owned(),
            "no offline verifier for this kind; detection is by shape only".to_owned(),
        )
    }
}

/// POST /credential-checks/{id}/verify: check one stored finding now.
/// This is the only credential path that touches the network.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/credential-checks/{id}/verify",
    params(("id" = String, Path)),
    operation_id = "devtools_verify_credential",
    tag = "application",
    responses((status = OK, body = CredentialResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn verify_credential(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<CredentialResponse>, ApiError> {
    let row = credential_check::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("credential check {id} not found")))?;
    let (permission, vars) = load_scope_vars(&state, &row.resource_type, &row.resource_id).await?;
    auth.require_permission(Action::Update, permission)?;
    auth.require_sensitive_access()?;
    require_scope(&state, &auth, &row.resource_type, &row.resource_id).await?;
    let Some(record) = vars.iter().find(|entry| entry.key == row.env_key) else {
        return Err(ApiError::BadRequest("the variable is no longer there to check".to_owned()));
    };
    let (status, detail) = verify_value(&row.kind, &record.value).await;
    let mut active = row.into_active_model();
    active.verified_status = Set(status);
    active.verified_detail = Set(Some(detail));
    active.checked_by = Set(Some(auth.user_id()));
    active.checked_at = Set(Some(now()));
    let updated = active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(credential_response(updated)))
}

/// The routes of the post-deploy checks and credential scans.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/applications/{id}/scans", post(scan_application).get(list_application_scans))
        .route("/deployments/{id}/scans", get(list_deployment_scans))
        .route("/deployments/{id}/screenshot", post(capture_screenshot_handler).get(get_screenshot))
        .route("/credential-checks", post(scan_credentials))
        .route("/credential-checks/{resource_type}/{resource_id}", get(list_credentials))
        .route("/credential-checks/{id}/verify", post(verify_credential))
}
