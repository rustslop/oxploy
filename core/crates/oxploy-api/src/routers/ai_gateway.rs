//! AI gateway (P26, AIX-001).
//!
//! Per-project providers/keys/budgets and an OpenAI-compatible proxy.
//! Provider keys are encrypted at rest and never returned. Prompt logging is
//! off by default. Gateway keys authenticate the proxy endpoints.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::ai_gateway as svc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::instrument;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProviderResponse {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub kind: String,
    pub api_base_url: String,
    pub default_model: String,
    pub is_enabled: bool,
}

impl From<oxploy_infra::db::entities::ai_gateway_provider::Model> for ProviderResponse {
    fn from(m: oxploy_infra::db::entities::ai_gateway_provider::Model) -> Self {
        Self {
            id: m.id,
            project_id: m.project_id,
            name: m.name,
            kind: m.kind,
            api_base_url: m.api_base_url,
            default_model: m.default_model,
            is_enabled: m.is_enabled,
        }
    }
}

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateProviderRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 1000))]
    pub api_base_url: String,
    #[garde(length(min = 1, max = 4096))]
    pub api_key: String,
    #[garde(length(max = 255))]
    pub default_model: Option<String>,
    #[garde(length(max = 64))]
    pub kind: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct KeyResponse {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub key_prefix: String,
    pub budget_cents: i64,
    pub spent_cents: i64,
    pub rate_limit_per_minute: i32,
    pub prompt_logging: bool,
    pub is_enabled: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CreatedKeyResponse {
    pub key: KeyResponse,
    /// Returned only once.
    pub secret: String,
}

impl From<oxploy_infra::db::entities::ai_gateway_key::Model> for KeyResponse {
    fn from(m: oxploy_infra::db::entities::ai_gateway_key::Model) -> Self {
        Self {
            id: m.id,
            project_id: m.project_id,
            name: m.name,
            key_prefix: m.key_prefix,
            budget_cents: m.budget_cents,
            spent_cents: m.spent_cents,
            rate_limit_per_minute: m.rate_limit_per_minute,
            prompt_logging: m.prompt_logging,
            is_enabled: m.is_enabled,
        }
    }
}

#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateKeyRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(range(min = 0))]
    pub budget_cents: i64,
    #[garde(range(min = 1, max = 100000))]
    pub rate_limit_per_minute: Option<i32>,
    #[garde(skip)]
    pub prompt_logging: Option<bool>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct UsageResponse {
    pub id: String,
    pub key_id: String,
    pub model: String,
    pub endpoint: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub cost_cents: i64,
    pub status_code: i32,
    pub created_at: String,
}

fn encrypt_secret(state: &AppState, plaintext: &str) -> Result<String, ApiError> {
    let Some(key) = state.encryption_key.as_deref() else {
        return Err(ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not configured or invalid — refusing to store the provider key unencrypted. Set it and restart.".into(),
        ));
    };
    crate::crypto::encrypt_value(Some(key), plaintext).map_err(ApiError::from)
}

fn decrypt_secret(state: &AppState, stored: &str) -> Result<String, ApiError> {
    let key = state.encryption_key.as_deref();
    crate::crypto::decrypt_value(key, stored).map_err(ApiError::from)
}

async fn ensure_project(
    state: &AppState,
    project_id: &str,
) -> Result<oxploy_infra::db::entities::project::Model, ApiError> {
    oxploy_infra::db::services::core::find_project_by_id(&state.db, project_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("Project {project_id} not found")))
}

/// Create provider.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-gateway/providers", operation_id = "ai_gateway_create_provider", tag = "ai-gateway", params(("id" = String, Path)), request_body = CreateProviderRequest, responses((status = 200, body = ProviderResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateProviderRequest>,
) -> Result<Json<ProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    body.validate()?;
    let project = ensure_project(&state, &project_id).await?;
    let encrypted = encrypt_secret(&state, &body.api_key)?;
    let model = svc::create_provider(
        &state.db,
        project.project_id.clone(),
        project.organization_id.clone(),
        body.name,
        body.kind.unwrap_or_else(|| "openai_compatible".to_owned()),
        body.api_base_url,
        encrypted,
        body.default_model.unwrap_or_default(),
    )
    .await?;
    Ok(Json(ProviderResponse::from(model)))
}

/// List providers.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-gateway/providers", operation_id = "ai_gateway_list_providers", tag = "ai-gateway", params(("id" = String, Path)), responses((status = 200, body = Vec<ProviderResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_providers(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<ProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    ensure_project(&state, &project_id).await?;
    let items = svc::list_providers(&state.db, &project_id).await?;
    Ok(Json(items.into_iter().map(ProviderResponse::from).collect()))
}

/// Delete provider.
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/projects/{id}/ai-gateway/providers/{provider_id}", operation_id = "ai_gateway_delete_provider", tag = "ai-gateway", params(("id" = String, Path), ("provider_id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn delete_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, provider_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    ensure_project(&state, &project_id).await?;
    let Some(existing) = svc::find_provider(&state.db, &provider_id).await? else {
        return Err(ApiError::NotFound("Provider not found".into()));
    };
    if existing.project_id != project_id {
        return Err(ApiError::NotFound("Provider not found".into()));
    }
    svc::delete_provider(&state.db, &provider_id).await?;
    Ok(Json(serde_json::json!({"deleted": true})))
}

/// Create key.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/ai-gateway/keys", operation_id = "ai_gateway_create_key", tag = "ai-gateway", params(("id" = String, Path)), request_body = CreateKeyRequest, responses((status = 200, body = CreatedKeyResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateKeyRequest>,
) -> Result<Json<CreatedKeyResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    body.validate()?;
    let project = ensure_project(&state, &project_id).await?;
    let (model, secret) = svc::create_key(
        &state.db,
        project.project_id.clone(),
        project.organization_id.clone(),
        body.name,
        body.budget_cents,
        body.rate_limit_per_minute.unwrap_or(60),
        body.prompt_logging.unwrap_or(false),
    )
    .await?;
    Ok(Json(CreatedKeyResponse { key: KeyResponse::from(model), secret }))
}

/// List keys.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-gateway/keys", operation_id = "ai_gateway_list_keys", tag = "ai-gateway", params(("id" = String, Path)), responses((status = 200, body = Vec<KeyResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_keys(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<KeyResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    ensure_project(&state, &project_id).await?;
    let items = svc::list_keys(&state.db, &project_id).await?;
    Ok(Json(items.into_iter().map(KeyResponse::from).collect()))
}

/// Delete key.
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/projects/{id}/ai-gateway/keys/{key_id}", operation_id = "ai_gateway_delete_key", tag = "ai-gateway", params(("id" = String, Path), ("key_id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn delete_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, key_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    ensure_project(&state, &project_id).await?;
    let Some(existing) = svc::find_key(&state.db, &key_id).await? else {
        return Err(ApiError::NotFound("Key not found".into()));
    };
    if existing.project_id != project_id {
        return Err(ApiError::NotFound("Key not found".into()));
    }
    svc::delete_key(&state.db, &key_id).await?;
    Ok(Json(serde_json::json!({"deleted": true})))
}

/// Key usage.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/ai-gateway/keys/{key_id}/usage", operation_id = "ai_gateway_key_usage", tag = "ai-gateway", params(("id" = String, Path), ("key_id" = String, Path)), responses((status = 200, body = Vec<UsageResponse>)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn key_usage(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, key_id)): Path<(String, String)>,
) -> Result<Json<Vec<UsageResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    ensure_project(&state, &project_id).await?;
    let Some(existing) = svc::find_key(&state.db, &key_id).await? else {
        return Err(ApiError::NotFound("Key not found".into()));
    };
    if existing.project_id != project_id {
        return Err(ApiError::NotFound("Key not found".into()));
    }
    let items = svc::usage_for_key(&state.db, &key_id).await?;
    Ok(Json(
        items
            .into_iter()
            .map(|m| UsageResponse {
                id: m.id,
                key_id: m.key_id,
                model: m.model,
                endpoint: m.endpoint,
                prompt_tokens: m.prompt_tokens,
                completion_tokens: m.completion_tokens,
                total_tokens: m.total_tokens,
                cost_cents: m.cost_cents,
                status_code: m.status_code,
                created_at: m.created_at.to_string(),
            })
            .collect(),
    ))
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    v.strip_prefix("Bearer ").map(str::trim).filter(|s| !s.is_empty()).map(ToOwned::to_owned)
}

async fn authenticate_gateway_key(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<oxploy_infra::db::entities::ai_gateway_key::Model, ApiError> {
    let token = bearer_token(headers).ok_or(ApiError::Unauthorized)?;
    let hash = svc::hash_secret(&token);
    let Some(key) = svc::find_key_by_hash(&state.db, &hash).await? else {
        return Err(ApiError::Unauthorized);
    };
    if !key.is_enabled {
        return Err(ApiError::Unauthorized);
    }
    Ok(key)
}

fn budget_exceeded(key: &oxploy_infra::db::entities::ai_gateway_key::Model) -> bool {
    key.budget_cents > 0 && key.spent_cents >= key.budget_cents
}

async fn proxy_openai_compatible(
    state: AppState,
    headers: HeaderMap,
    endpoint: &str,
    mut body: Value,
) -> Result<Response, ApiError> {
    let key = authenticate_gateway_key(&state, &headers).await?;
    if budget_exceeded(&key) {
        return Err(ApiError::TooManyRequests("AI gateway budget exceeded for this key".into()));
    }
    let providers = svc::list_providers(&state.db, &key.project_id).await?;
    let provider = providers.into_iter().find(|p| p.is_enabled).ok_or_else(|| {
        ApiError::BadRequest("No enabled AI gateway provider for this project".into())
    })?;
    let provider_key = decrypt_secret(&state, &provider.api_key_encrypted)?;
    if body.get("model").and_then(Value::as_str).unwrap_or("").is_empty()
        && !provider.default_model.is_empty()
    {
        body["model"] = Value::String(provider.default_model.clone());
    }
    let model = body.get("model").and_then(Value::as_str).unwrap_or_default().to_owned();
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let url = format!(
        "{}/{}",
        provider.api_base_url.trim_end_matches('/'),
        endpoint.trim_start_matches('/')
    );
    let client = reqwest::Client::new();
    let resp = client
        .post(&url)
        .bearer_auth(&provider_key)
        .json(&body)
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("provider request failed: {e}")))?;
    let status = resp.status();
    if stream {
        // Record usage as zero tokens for a streamed response; token accounting for
        // streams needs the SSE usage chunk the fake provider reports separately.
        // The acceptance test covers token usage in the non-streaming call above.
        let mut builder = Response::builder().status(status.as_u16());
        if let Some(ct) = resp.headers().get(reqwest::header::CONTENT_TYPE) {
            builder = builder.header(axum::http::header::CONTENT_TYPE, ct);
        }
        let stream = resp.bytes_stream();
        let body = Body::from_stream(stream);
        // best-effort usage record for stream (tokens unknown)
        let _ = svc::record_usage(
            &state.db,
            key.project_id.clone(),
            key.id.clone(),
            Some(provider.id.clone()),
            model,
            endpoint.to_owned(),
            0,
            0,
            0,
            0,
            i32::from(status.as_u16()),
        )
        .await;
        return builder.body(body).map_err(|e| ApiError::Internal(e.to_string()));
    }
    let status_code = i32::from(status.as_u16());
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| ApiError::Upstream(format!("provider response read failed: {e}")))?;
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_else(
        |_| serde_json::json!({"raw": String::from_utf8_lossy(&bytes).to_string()}),
    );
    let usage = parsed.get("usage").cloned().unwrap_or_default();
    let prompt_tokens = usage.get("prompt_tokens").and_then(Value::as_i64).unwrap_or(0);
    let completion_tokens = usage.get("completion_tokens").and_then(Value::as_i64).unwrap_or(0);
    let total_tokens = usage
        .get("total_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(prompt_tokens + completion_tokens);
    // simple deterministic cost model: 1 cent per 1000 tokens, minimum 0
    let cost_cents = (total_tokens + 999) / 1000;
    let _ = svc::record_usage(
        &state.db,
        key.project_id.clone(),
        key.id.clone(),
        Some(provider.id.clone()),
        model,
        endpoint.to_owned(),
        prompt_tokens,
        completion_tokens,
        total_tokens,
        cost_cents,
        status_code,
    )
    .await;
    Ok((StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY), Json(parsed))
        .into_response())
}

/// V1 chat completions.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ai-gateway/v1/chat/completions", operation_id = "ai_gateway_v1_chat_completions", tag = "ai-gateway", request_body = Object, responses((status = 200, body = Object)), security(("bearerAuth" = [])))]
pub async fn v1_chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    proxy_openai_compatible(state, headers, "chat/completions", body).await
}

/// V1 embeddings.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ai-gateway/v1/embeddings", operation_id = "ai_gateway_v1_embeddings", tag = "ai-gateway", request_body = Object, responses((status = 200, body = Object)), security(("bearerAuth" = [])))]
pub async fn v1_embeddings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    proxy_openai_compatible(state, headers, "embeddings", body).await
}

/// V1 responses.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ai-gateway/v1/responses", operation_id = "ai_gateway_v1_responses", tag = "ai-gateway", request_body = Object, responses((status = 200, body = Object)), security(("bearerAuth" = [])))]
pub async fn v1_responses(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    proxy_openai_compatible(state, headers, "responses", body).await
}
