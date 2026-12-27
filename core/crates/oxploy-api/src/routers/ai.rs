//! AI provider configuration endpoints.

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use crate::tenancy;
use axum::Json;
use axum::extract::{Path, Query, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::infra as svc;
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for a single AI provider resource.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AiResponse {
    pub id: String,
    pub name: String,
    pub api_url: String,
    pub model: String,
    pub is_enabled: bool,
    pub organization_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::ai::Model> for AiResponse {
    fn from(m: oxploy_infra::db::entities::ai::Model) -> Self {
        Self {
            id: m.ai_id,
            name: m.name,
            api_url: m.api_url,
            model: m.model,
            is_enabled: m.is_enabled,
            organization_id: m.organization_id,
            created_at: m.created_at,
        }
    }
}

/// List all AI provider configurations.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ai",
    operation_id = "ai_list_ai",
    tag = "ai",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<AiResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_ai(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<AiResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let mine: Vec<_> = svc::find_all_ais(&state.db)
        .await?
        .into_iter()
        .filter(|a| tenancy::sees_org(&auth, Some(&a.organization_id)))
        .collect();
    let total = mine.len();
    let items: Vec<AiResponse> = mine.into_iter().map(AiResponse::from).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// Request body for creating an AI configuration.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateAiRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 1000))]
    pub api_url: String,
    #[garde(length(min = 1, max = 255))]
    pub api_key: String,
    #[garde(length(min = 1, max = 255))]
    pub model: String,
    #[garde(skip)]
    pub is_enabled: Option<bool>,
    #[garde(skip)]
    pub organization_id: String,
}

/// Encrypt an AI API key for storage — it is never written unencrypted.
///
/// Without a configured `OXPLOY_DATA_KEY` the write is refused (503) instead
/// of silently storing the key as plaintext (`crypto::encrypt_value` would
/// pass it through unchanged): the operator sets the variable and retries.
fn encrypt_api_key(state: &AppState, plaintext: &str) -> Result<String, ApiError> {
    let Some(key) = state.encryption_key.as_deref() else {
        return Err(ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not configured or invalid — refusing to store the AI API key \
             unencrypted. Set it to a 32-byte hex AES-256 key (see docs/configuration.md) and \
             restart the server."
                .into(),
        ));
    };
    crate::crypto::encrypt_value(Some(key), plaintext).map_err(ApiError::from)
}

/// Create a new AI configuration.
///
/// AI is off by default (`is_enabled` defaults to `false`), the API key is
/// encrypted before it is stored — or the write is refused when no
/// `OXPLOY_DATA_KEY` is configured, never stored as plaintext — and a
/// non-empty custom provider list for the organization acts as an allow-list
/// for `api_url` (upstream `saveAiSettings`).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/ai",
    operation_id = "ai_create_ai",
    tag = "ai",
    request_body = CreateAiRequest,
    responses((status = OK, body = AiResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateAiRequest>,
) -> Result<Json<AiResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    body.validate()?;
    ensure_api_url_allowed(&state, &body.organization_id, &body.api_url).await?;
    let api_key = encrypt_api_key(&state, &body.api_key)?;
    let created = svc::create_ai(
        &state.db,
        body.name,
        body.api_url,
        api_key,
        body.model,
        body.is_enabled.unwrap_or(false),
        body.organization_id,
    )
    .await?;
    Ok(Json(AiResponse::from(created)))
}

/// Get an AI configuration by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ai/{id}",
    operation_id = "ai_get_ai",
    tag = "ai",
    params(("id" = String, Path)),
    responses((status = OK, body = AiResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AiResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let found = svc::find_ai_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("AI configuration {id} not found")))?;
    Ok(Json(AiResponse::from(found)))
}

/// Request body for updating an AI configuration.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateAiRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 1000))]
    pub api_url: Option<String>,
    #[garde(length(max = 255))]
    pub api_key: Option<String>,
    #[garde(length(min = 1, max = 255))]
    pub model: Option<String>,
    #[garde(skip)]
    pub is_enabled: Option<bool>,
}

/// Update an AI configuration by ID.
///
/// A new API key is encrypted before it is stored — or the update is refused
/// when no `OXPLOY_DATA_KEY` is configured, never stored as plaintext; a
/// changed `api_url` must still pass the organization's custom provider
/// allow-list.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/ai/{id}",
    operation_id = "ai_update_ai",
    tag = "ai",
    params(("id" = String, Path)),
    request_body = UpdateAiRequest,
    responses((status = OK, body = AiResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateAiRequest>,
) -> Result<Json<AiResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    body.validate()?;
    let existing = svc::find_ai_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("AI configuration {id} not found")))?;
    if let Some(url) = &body.api_url {
        ensure_api_url_allowed(&state, &existing.organization_id, url).await?;
    }
    let api_key = match &body.api_key {
        Some(key) => Some(encrypt_api_key(&state, key)?),
        None => None,
    };
    let updated = svc::update_ai(
        &state.db,
        &id,
        body.name,
        body.api_url,
        api_key,
        body.model,
        body.is_enabled,
    )
    .await?;
    Ok(Json(AiResponse::from(updated)))
}

/// Reject an `api_url` outside the organization's custom providers.
///
/// An empty (or absent) custom provider list allows any URL; a non-empty
/// one is an allow-list, compared after normalization (trailing slashes and
/// surrounding whitespace do not matter).
async fn ensure_api_url_allowed(
    state: &AppState,
    organization_id: &str,
    api_url: &str,
) -> Result<(), ApiError> {
    let providers = svc::find_ai_custom_providers(&state.db, organization_id).await?;
    if providers.is_empty() {
        return Ok(());
    }
    let needle = svc::normalize_ai_api_url(api_url);
    if providers.iter().any(|p| svc::normalize_ai_api_url(&p.api_url) == needle) {
        return Ok(());
    }
    Err(ApiError::Validation {
        fields: std::collections::HashMap::from([(
            "api_url".to_owned(),
            vec!["this API URL is not in the organization's allowed AI providers".to_owned()],
        )]),
    })
}

/// Delete an AI configuration by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/ai/{id}",
    operation_id = "ai_delete_ai",
    tag = "ai",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    let result = svc::delete_ai(&state.db, &id).await?;
    if result.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("ai configuration {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true, "id": id})))
}

// ---------------------------------------------------------------------------
// Custom providers and enabled list (PLT-016, P16.S05): upstream
// `ai.saveCustomProviders`, `ai.getCustomProviders`, `getEnabledProviders`.
// ---------------------------------------------------------------------------

/// One entry of a custom provider save request.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AiCustomProviderInput {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(min = 1, max = 1000))]
    pub api_url: String,
}

/// Request body for replacing an organization's custom AI providers.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveAiCustomProvidersRequest {
    pub organization_id: String,
    pub providers: Vec<AiCustomProviderInput>,
}

/// The saved form of a custom provider, as returned by the API.
#[derive(Debug, Serialize)]
pub struct AiCustomProviderResponse {
    pub name: String,
    pub api_url: String,
}

impl From<svc::AiCustomProvider> for AiCustomProviderResponse {
    fn from(p: svc::AiCustomProvider) -> Self {
        Self { name: p.name, api_url: p.api_url }
    }
}

/// Replace an organization's custom AI provider list.
///
/// Admin-only, like upstream `adminProcedure`. Every entry needs a name and
/// an `http(s)://` URL; an empty list clears the allow-list (any provider
/// URL is then accepted again).
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/ai/custom-providers",
    operation_id = "ai_save_custom_providers",
    tag = "ai",
    request_body = SaveAiCustomProvidersRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_custom_providers(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<SaveAiCustomProvidersRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    let mut fields = std::collections::HashMap::new();
    for (index, provider) in body.providers.iter().enumerate() {
        provider.validate()?;
        let url = provider.api_url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            fields.insert(
                format!("providers[{index}].api_url"),
                vec!["api_url must be an http:// or https:// URL".to_owned()],
            );
        }
    }
    if !fields.is_empty() {
        return Err(ApiError::Validation { fields });
    }
    let providers: Vec<svc::AiCustomProvider> = body
        .providers
        .into_iter()
        .map(|p| svc::AiCustomProvider {
            name: p.name.trim().to_owned(),
            api_url: p.api_url.trim().to_owned(),
        })
        .collect();
    let saved = svc::save_ai_custom_providers(&state.db, &body.organization_id, &providers)
        .await
        .map_err(|e| match e {
        sea_orm::DbErr::RecordNotFound(_) => {
            ApiError::NotFound(format!("organization {} not found", body.organization_id))
        }
        other => other.into(),
    })?;
    let items: Vec<AiCustomProviderResponse> =
        saved.into_iter().map(AiCustomProviderResponse::from).collect();
    Ok(Json(serde_json::json!({ "providers": items })))
}

/// Query for organization-scoped reads.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct OrganizationQuery {
    pub organization_id: String,
}

/// Ensure the caller may read organization-scoped AI settings.
///
/// Platform admins keep instance-wide access; anyone else must own the
/// organization (`organization.owner_id`) or hold a membership in it.
/// The instance-wide bypass must be the *platform* admin flag, not
/// `is_admin()`: owning any organization resolves to an admin-level
/// member role in that organization, so `is_admin()` alone let an
/// organization owner read every other organization's provider list.
/// Upstream `ai.getCustomProviders` reads
/// `ctx.session.activeOrganizationId` and never takes the org from
/// client input; this endpoint does take it from the query, so the
/// scope must be checked here. A caller with no access gets 403 for
/// existing and unknown org ids alike — existence is not disclosed.
async fn ensure_org_read_access(
    auth: &AuthUser,
    state: &AppState,
    org_id: &str,
) -> Result<(), ApiError> {
    if auth.is_platform_admin() {
        return Ok(());
    }
    use oxploy_infra::db::entities::{member, organization};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let user_id = auth.user_id();
    let is_owner = organization::Entity::find_by_id(org_id.to_owned())
        .one(&state.db)
        .await?
        .is_some_and(|org| org.owner_id == user_id);
    let is_member = !is_owner
        && member::Entity::find()
            .filter(member::Column::OrganizationId.eq(org_id))
            .filter(member::Column::UserId.eq(user_id))
            .one(&state.db)
            .await?
            .is_some();
    if is_owner || is_member {
        Ok(())
    } else {
        Err(ApiError::Forbidden(format!("you do not have access to organization {org_id}")))
    }
}

/// List an organization's custom AI providers.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ai/custom-providers",
    operation_id = "ai_get_custom_providers",
    tag = "ai",
    params(OrganizationQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_custom_providers(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<OrganizationQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    ensure_org_read_access(&auth, &state, &query.organization_id).await?;
    let providers = svc::find_ai_custom_providers(&state.db, &query.organization_id).await?;
    let items: Vec<AiCustomProviderResponse> =
        providers.into_iter().map(AiCustomProviderResponse::from).collect();
    Ok(Json(serde_json::json!({ "providers": items })))
}

/// One enabled provider, as consumers of AI features need it (upstream
/// `getEnabledProviders` returns `{aiId, name, model}`).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EnabledAiResponse {
    pub id: String,
    pub name: String,
    pub model: String,
}

/// List the enabled AI providers — exactly the set AI features may use.
///
/// AI features are optional and off by default: with no enabled provider
/// this list is empty and every AI endpoint refuses to send anything out.
/// Instance-wide, like the provider selector in this router.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ai/enabled",
    operation_id = "ai_list_enabled_ai",
    tag = "ai",
    responses((status = OK, body = Vec<EnabledAiResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_enabled_ai(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<EnabledAiResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let mut providers: Vec<EnabledAiResponse> = svc::find_all_ais(&state.db)
        .await?
        .into_iter()
        .filter(|a| a.is_enabled && tenancy::sees_org(&auth, Some(&a.organization_id)))
        .map(|a| EnabledAiResponse { id: a.ai_id, name: a.name, model: a.model })
        .collect();
    providers.sort_by(|a, b| (&a.id, &a.name).cmp(&(&b.id, &b.name)));
    Ok(Json(providers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_logs_is_char_boundary_safe() {
        // Multibyte payload > 24 KB — naive byte slicing would panic.
        let multibyte = "é".repeat(20_000); // 40_000 bytes
        let truncated = truncate_logs(&multibyte);
        assert!(truncated.starts_with('…'));
        assert!(truncated.ends_with("[truncated]"));
        assert!(truncated.len() < 24_500);

        let short = "small log".to_owned();
        assert_eq!(truncate_logs(&short), short);
    }

    #[test]
    fn test_ai_response_serialize_full() {
        let resp = AiResponse {
            id: "ai_01".into(),
            name: "GPT-4".into(),
            api_url: "https://api.openai.com/v1".into(),
            model: "gpt-4".into(),
            is_enabled: true,
            organization_id: "org-1".into(),
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "ai_01");
        assert_eq!(json["name"], "GPT-4");
        assert_eq!(json["api_url"], "https://api.openai.com/v1");
        assert_eq!(json["model"], "gpt-4");
        assert_eq!(json["is_enabled"], true);
    }

    #[test]
    fn test_ai_response_serialize_disabled() {
        let resp = AiResponse {
            id: "ai_02".into(),
            name: "Claude".into(),
            api_url: "https://api.anthropic.com".into(),
            model: "claude-3".into(),
            is_enabled: false,
            organization_id: "default".into(),
            created_at: "2025-06-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["is_enabled"], false);
    }

    #[test]
    fn test_create_ai_request_deserialize_full() {
        let raw = r#"{"name":"GPT-4","api_url":"https://api.openai.com/v1","api_key":"sk-xxx","model":"gpt-4","organization_id":"org-1"}"#;
        let req: CreateAiRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.name, "GPT-4");
        assert_eq!(req.api_url, "https://api.openai.com/v1");
        assert_eq!(req.api_key, "sk-xxx");
        assert_eq!(req.model, "gpt-4");
        assert!(req.is_enabled.is_none());
    }

    #[test]
    fn test_create_ai_request_deserialize_with_enabled() {
        let raw = r#"{"name":"Claude","api_url":"https://api.anthropic.com","api_key":"sk-yyy","model":"claude-3","is_enabled":false,"organization_id":"org-2"}"#;
        let req: CreateAiRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.is_enabled, Some(false));
    }

    #[test]
    fn test_create_ai_request_validate_valid() {
        let req = CreateAiRequest {
            name: "Test".into(),
            api_url: "https://example.com".into(),
            api_key: "key123".into(),
            model: "gpt-4".into(),
            is_enabled: None,
            organization_id: "org-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_ai_request_validate_empty_name() {
        let req = CreateAiRequest {
            name: String::new(),
            api_url: "https://example.com".into(),
            api_key: "key".into(),
            model: "gpt-4".into(),
            is_enabled: None,
            organization_id: "org".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_ai_request_validate_empty_api_url() {
        let req = CreateAiRequest {
            name: "Test".into(),
            api_url: String::new(),
            api_key: "key".into(),
            model: "gpt-4".into(),
            is_enabled: None,
            organization_id: "org".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_ai_request_validate_empty_model() {
        let req = CreateAiRequest {
            name: "Test".into(),
            api_url: "https://example.com".into(),
            api_key: "key".into(),
            model: String::new(),
            is_enabled: None,
            organization_id: "org".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_ai_request_deserialize_partial() {
        let raw = r#"{"name":"Updated","model":"gpt-4o"}"#;
        let req: UpdateAiRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.name, Some("Updated".into()));
        assert_eq!(req.model, Some("gpt-4o".into()));
        assert!(req.api_url.is_none());
        assert!(req.api_key.is_none());
        assert!(req.is_enabled.is_none());
    }

    #[test]
    fn test_update_ai_request_deserialize_empty() {
        let raw = r#"{}"#;
        let req: UpdateAiRequest = serde_json::from_str(raw).unwrap();
        assert!(req.name.is_none());
        assert!(req.api_url.is_none());
        assert!(req.api_key.is_none());
        assert!(req.model.is_none());
        assert!(req.is_enabled.is_none());
    }

    #[test]
    fn test_update_ai_request_validate_empty_name() {
        let req = UpdateAiRequest {
            name: Some(String::new()),
            api_url: None,
            api_key: None,
            model: Some("gpt-4".into()),
            is_enabled: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_ai_request_validate_valid() {
        let req = UpdateAiRequest {
            name: Some("New Name".into()),
            api_url: Some("https://api.new.com".into()),
            api_key: Some("new-key".into()),
            model: Some("gpt-4o".into()),
            is_enabled: Some(true),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_save_custom_providers_request_deserialize_and_reject_unknown_fields() {
        let raw = r#"{"organization_id":"org-1","providers":[{"name":"FakeAI","api_url":"http://127.0.0.1:9/v1"}]}"#;
        let req: SaveAiCustomProvidersRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.organization_id, "org-1");
        assert_eq!(req.providers.len(), 1);
        assert!(req.providers[0].validate().is_ok());

        let raw = r#"{"organization_id":"org-1","providers":[],"extra":1}"#;
        assert!(serde_json::from_str::<SaveAiCustomProvidersRequest>(raw).is_err());
    }

    #[test]
    fn test_ai_custom_provider_input_rejects_blank_fields() {
        let req =
            AiCustomProviderInput { name: String::new(), api_url: "http://127.0.0.1:9/v1".into() };
        assert!(req.validate().is_err());

        let req = AiCustomProviderInput { name: "FakeAI".into(), api_url: String::new() };
        assert!(req.validate().is_err());
    }
}

// ---------------------------------------------------------------------------
// AI flows (proxy-domains task 11): models, testConnection, analyzeLogs,
// suggestVariants + the provider selector (master-plan B15).
// ---------------------------------------------------------------------------

/// Client for an OpenAI-compatible chat/models API.
struct AiClient {
    base_url: String,
    api_key: String,
    http: reqwest::Client,
}

impl AiClient {
    fn new(base_url: &str, api_key: &str) -> Result<Self, ApiError> {
        let http = reqwest::Client::builder()
            .use_rustls_tls()
            .build()
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            api_key: api_key.to_owned(),
            http,
        })
    }

    async fn list_models(&self) -> Result<Vec<String>, ApiError> {
        let resp = self
            .http
            .get(format!("{}/models", self.base_url))
            .bearer_auth(&self.api_key)
            .send()
            .await
            .map_err(|e| ApiError::Upstream(format!("AI provider request failed: {e}")))?;
        let status = resp.status();
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| ApiError::Upstream(format!("AI provider response parse failed: {e}")))?;
        if !status.is_success() {
            return Err(ApiError::Upstream(format!("AI provider returned {status}")));
        }
        let models = body.pointer("/data").and_then(|d| d.as_array()).map_or_default(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|i| i.as_str()).map(str::to_owned))
                .collect()
        });
        Ok(models)
    }

    async fn chat(&self, model: &str, system: &str, user: &str) -> Result<String, ApiError> {
        let payload = serde_json::json!({
            "model": model,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user },
            ],
            "temperature": 0.2,
        });
        let resp = self
            .http
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&payload)
            .send()
            .await
            .map_err(|e| ApiError::Upstream(format!("AI provider request failed: {e}")))?;
        let status = resp.status();
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| ApiError::Upstream(format!("AI provider response parse failed: {e}")))?;
        if !status.is_success() {
            return Err(ApiError::Upstream(format!("AI provider returned {status}")));
        }
        Ok(body
            .pointer("/choices/0/message/content")
            .and_then(|c| c.as_str())
            .unwrap_or_default()
            .to_owned())
    }
}

/// Query for AI model listing / testing.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct AiQuery {
    pub ai_id: String,
}

async fn load_provider(
    auth: &AuthUser,
    state: &AppState,
    id: &str,
) -> Result<(String, AiClient), ApiError> {
    let provider = find_provider(auth, state, id).await?;
    provider_client(state, &provider)
}

/// Fetch a provider row by id, or 404.
async fn find_provider(
    auth: &AuthUser,
    state: &AppState,
    id: &str,
) -> Result<oxploy_infra::db::entities::ai::Model, ApiError> {
    svc::find_ai_by_id(&state.db, id)
        .await?
        .filter(|a| tenancy::sees_org(auth, Some(&a.organization_id)))
        .ok_or_else(|| ApiError::NotFound(format!("AI configuration {id} not found")))
}

/// Decrypt a provider's key and build its client.
fn provider_client(
    state: &AppState,
    provider: &oxploy_infra::db::entities::ai::Model,
) -> Result<(String, AiClient), ApiError> {
    let api_key = crate::crypto::decrypt_value(state.encryption_key.as_deref(), &provider.api_key)?;
    let client = AiClient::new(&provider.api_url, &api_key)?;
    Ok((provider.model.clone(), client))
}

/// `load_provider`, but only for enabled providers — the enabled list is
/// "exactly the set AI features may use", so the features that send user
/// data (logs, prompts) out must refuse a disabled provider even when its
/// id was passed explicitly (upstream `analyzeLogs` throws "AI provider is
/// not enabled" for the same case). Model listing and connection testing
/// use `load_provider`: they are the admin's verify-before-enable tools and
/// carry no user data.
async fn load_enabled_provider(
    auth: &AuthUser,
    state: &AppState,
    id: &str,
) -> Result<(String, AiClient), ApiError> {
    let provider = find_provider(auth, state, id).await?;
    if !provider.is_enabled {
        return Err(ApiError::BadRequest(format!("AI provider {id} is not enabled")));
    }
    provider_client(state, &provider)
}

/// List the models available to a configured AI provider.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ai/models",
    operation_id = "ai_get_ai_models",
    tag = "ai",
    params(AiQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_ai_models(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<AiQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let (_, client) = load_provider(&auth, &state, &query.ai_id).await?;
    let models = client.list_models().await?;
    Ok(Json(serde_json::json!({ "models": models })))
}

/// Test an AI provider's credentials by listing its models.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ai/test-connection",
    operation_id = "ai_test_ai_connection",
    tag = "ai",
    params(AiQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_ai_connection(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<AiQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let (_, client) = load_provider(&auth, &state, &query.ai_id).await?;
    let models = client.list_models().await?;
    Ok(Json(serde_json::json!({ "ok": true, "modelCount": models.len() })))
}

/// Request body for log analysis.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AnalyzeLogsRequest {
    /// Raw log text (preferred). Mutually exclusive with deploymentId.
    #[serde(default)]
    pub logs: String,
    /// Deployment whose log file should be read.
    #[serde(default)]
    pub deployment_id: Option<String>,
    /// "build" or "runtime" (affects the prompt framing).
    #[serde(default)]
    pub log_type: Option<String>,
    /// Optional AI provider override; must be an enabled provider, and
    /// defaults to the most recently created enabled one.
    pub ai_id: Option<String>,
}

fn truncate_logs(logs: &str) -> String {
    const MAX: usize = 24_000;
    if logs.len() <= MAX {
        return logs.to_owned();
    }
    // Keep the tail — errors usually appear at the end. Advance to a UTF-8
    // char boundary so slicing never panics on multibyte input.
    let mut start = logs.len() - MAX;
    while start < logs.len() && !logs.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}\n[truncated]", &logs[start..])
}

/// Analyze deployment logs and return an actionable summary
/// (proxy-domains task 11).
///
/// Only an enabled provider may be used — implicitly selected or explicitly
/// named via `ai_id`; a disabled provider answers 400 and its key is never
/// used to send logs anywhere.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/ai/analyze-logs",
    operation_id = "ai_analyze_logs",
    tag = "ai",
    request_body = AnalyzeLogsRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn analyze_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AnalyzeLogsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;

    let logs = if !body.logs.is_empty() {
        body.logs.clone()
    } else if let Some(deployment_id) = &body.deployment_id {
        let deployment =
            oxploy_infra::db::services::core::find_deployment_by_id(&state.db, deployment_id)
                .await?
                .ok_or_else(|| {
                    ApiError::NotFound(format!("deployment {deployment_id} not found"))
                })?;
        tenancy::require_deployment(&auth, &state.db, &deployment, Action::Read).await?;
        tokio::fs::read_to_string(&deployment.log_path)
            .await
            .map_err(|e| ApiError::BadRequest(format!("could not read log file: {e}")))?
    } else {
        return Err(ApiError::BadRequest("logs or deploymentId is required".into()));
    };

    let provider_id = match &body.ai_id {
        Some(id) => id.clone(),
        None => select_ai_provider(&auth, &state).await?,
    };
    let (model, client) = load_enabled_provider(&auth, &state, &provider_id).await?;

    let framing = match body.log_type.as_deref() {
        Some("runtime") => "These are runtime logs from a deployed service.",
        _ => "These are build/deploy logs from a Docker build pipeline.",
    };
    let summary = client
        .chat(
            &model,
            "You are a deployment diagnostics assistant. Given service logs, produce a concise actionable summary: what failed or is unhealthy, the most likely root cause, and concrete next steps. Use short bullet points.",
            &format!("{framing}\n\nLogs:\n{}", truncate_logs(&logs)),
        )
        .await?;

    Ok(Json(serde_json::json!({ "summary": summary })))
}

/// Request body for deployment-suggestion variants.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SuggestVariantsRequest {
    #[serde(default)]
    pub prompt: String,
    pub ai_id: Option<String>,
}

/// Suggest deployment variants (e.g. compose/service tweaks) for a request.
///
/// Like `analyze_logs`: only an enabled provider may be used, explicit
/// `ai_id` included.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/ai/suggest-variants",
    operation_id = "ai_suggest_variants",
    tag = "ai",
    request_body = SuggestVariantsRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn suggest_variants(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<SuggestVariantsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    if body.prompt.trim().is_empty() {
        return Err(ApiError::BadRequest("prompt is required".into()));
    }
    let provider_id = match &body.ai_id {
        Some(id) => id.clone(),
        None => select_ai_provider(&auth, &state).await?,
    };
    let (model, client) = load_enabled_provider(&auth, &state, &provider_id).await?;
    let suggestions = client
        .chat(
            &model,
            "You are a deployment assistant. Suggest 2-3 concrete deployment variants (services, ports, env) as concise bullet points for the user's request.",
            &body.prompt,
        )
        .await?;
    Ok(Json(serde_json::json!({ "suggestions": suggestions })))
}

/// Select the enabled AI provider (master-plan B15 selector): the most
/// recently created enabled provider.
async fn select_ai_provider(auth: &AuthUser, state: &AppState) -> Result<String, ApiError> {
    let mut all = svc::find_all_ais(&state.db).await?;
    all.retain(|a| tenancy::sees_org(auth, Some(&a.organization_id)));
    all.iter()
        .filter(|a| a.is_enabled)
        .max_by(|a, b| a.created_at.cmp(&b.created_at))
        .map(|a| a.ai_id.clone())
        .ok_or_else(|| ApiError::Unavailable("no enabled AI provider is configured".into()))
}
