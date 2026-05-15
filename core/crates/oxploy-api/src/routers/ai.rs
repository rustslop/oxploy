//! AI provider configuration endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::infra as svc;
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for a single AI provider resource.
#[derive(Debug, Serialize)]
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
pub async fn list_ai(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<AiResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let result = svc::paginate::<oxploy_infra::db::entities::ai::Entity>(
        &state.db,
        params.page as u64,
        params.limit(),
    )
    .await?;
    let items: Vec<AiResponse> = result.data.into_iter().map(AiResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating an AI configuration.
#[derive(Debug, Deserialize, Validate)]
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

/// Create a new AI configuration.
#[instrument(skip_all)]
pub async fn create_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateAiRequest>,
) -> Result<Json<AiResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    body.validate()?;
    let created = svc::create_ai(
        &state.db,
        body.name,
        body.api_url,
        body.api_key,
        body.model,
        body.is_enabled.unwrap_or(true),
        body.organization_id,
    )
    .await?;
    Ok(Json(AiResponse::from(created)))
}

/// Get an AI configuration by ID.
#[instrument(skip_all)]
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
#[instrument(skip_all)]
pub async fn update_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateAiRequest>,
) -> Result<Json<AiResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    body.validate()?;
    let updated = svc::update_ai(
        &state.db,
        &id,
        body.name,
        body.api_url,
        body.api_key,
        body.model,
        body.is_enabled,
    )
    .await?;
    Ok(Json(AiResponse::from(updated)))
}

/// Delete an AI configuration by ID.
#[instrument(skip_all)]
pub async fn delete_ai(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    let result = svc::delete_ai(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": result.rows_affected > 0, "id": id})))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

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
            name: "".into(),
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
            api_url: "".into(),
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
            model: "".into(),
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
            name: Some("".into()),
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
}
