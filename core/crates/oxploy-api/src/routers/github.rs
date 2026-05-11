//! GitHub-specific webhook and token endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::State, Json};
use serde::Serialize;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// GitHub installations response.
#[derive(Debug, Serialize)]
pub struct GithubInstallationsResponse {
    pub status: String,
    pub message: String,
}

/// List GitHub App installations.
pub async fn list_github_installations(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<GithubInstallationsResponse>, ApiError> {
    // Stub: full installation listing requires octocrab integration.
    Ok(Json(GithubInstallationsResponse {
        status: "ok".to_string(),
        message: "endpoint registered".to_string(),
    }))
}

/// Request body for a GitHub webhook payload.
#[derive(Debug, serde::Deserialize)]
pub struct GithubWebhookRequest {
    pub event: String,
    pub payload: serde_json::Value,
}

/// Handle incoming GitHub webhooks.
pub async fn github_webhook(
    State(_state): State<AppState>,
    Json(_body): Json<GithubWebhookRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: full webhook handling requires octocrab integration.
    Ok(Json(serde_json::json!({"status": "ok", "message": "endpoint registered"})))
}

/// Refresh a GitHub installation token.
pub async fn refresh_github_token(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Stub: full token refresh requires octocrab integration.
    Ok(Json(serde_json::json!({"status": "ok", "message": "endpoint registered"})))
}
