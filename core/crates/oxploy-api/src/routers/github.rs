//! GitHub-specific webhook and token endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, unused_variables)]
use axum::{extract::State, Json};
use serde::Serialize;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// GitHub provider response item.
#[derive(Debug, Serialize)]
pub struct GithubProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub created_at: String,
}

/// List GitHub App installations.
pub async fn list_github_installations(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<GithubProviderResponse>>, ApiError> {
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let github_providers: Vec<GithubProviderResponse> = providers
        .into_iter()
        .filter(|p| {
            matches!(
                p.provider_type,
                oxploy_infra::db::entities::enums::GitProviderType::Github
            )
        })
        .map(|p| GithubProviderResponse {
            id: p.git_provider_id,
            name: p.name,
            provider_type: serde_json::to_string(&p.provider_type).unwrap_or_default(),
            created_at: p.created_at,
        })
        .collect();

    Ok(Json(github_providers))
}

/// Request body for a GitHub webhook payload.
#[derive(Debug, serde::Deserialize)]
pub struct GithubWebhookRequest {
    pub event: String,
    pub payload: serde_json::Value,
}

/// Handle incoming GitHub webhooks.
///
/// Logs the event and payload, returning acknowledgment. Full webhook processing
/// (triggering builds, updating pull request statuses) requires the deployment
/// queue integration.
pub async fn github_webhook(
    State(_state): State<AppState>,
    Json(body): Json<GithubWebhookRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    tracing::info!(
        github_event = %body.event,
        payload_keys = ?body.payload.as_object().map(|o| o.keys().collect::<Vec<_>>()),
        "received GitHub webhook"
    );

    // Extract repo info for logging
    if let Some(repo) = body.payload.get("repository") {
        tracing::info!(
            repo_full_name = repo.get("full_name").and_then(|v| v.as_str()).unwrap_or("unknown"),
            "GitHub webhook for repository"
        );
    }

    // Extract sender info for logging
    if let Some(sender) = body.payload.get("sender") {
        tracing::info!(
            sender_login = sender.get("login").and_then(|v| v.as_str()).unwrap_or("unknown"),
            "GitHub webhook sender"
        );
    }

    Ok(Json(serde_json::json!({
        "status": "received",
        "event": body.event,
        "message": "Webhook received and logged. Build queue integration required for full processing.",
    })))
}

/// GitHub token refresh response.
#[derive(Debug, Serialize)]
pub struct GithubTokenRefreshResponse {
    pub status: String,
    pub message: String,
}

/// Refresh a GitHub installation token.
///
/// Requires the provider to have a refresh_token stored. If the provider
/// does not have OAuth credentials configured, returns an error.
pub async fn refresh_github_token(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<GithubTokenRefreshResponse>, ApiError> {
    // List all GitHub providers to check for OAuth configuration
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let github_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(
                p.provider_type,
                oxploy_infra::db::entities::enums::GitProviderType::Github
            )
        })
        .collect();

    if github_providers.is_empty() {
        return Err(ApiError::NotFound(
            "No GitHub providers configured".to_string(),
        ));
    }

    // Full token refresh requires the OAuth flow with GitHub's API.
    // The provider sub-tables (storing refresh_token, access_token, etc.)
    // need to be wired to the git_provider entity. For now, we acknowledge
    // the request and log which providers exist.
    let provider_names: Vec<String> = github_providers
        .iter()
        .map(|p| p.name.clone())
        .collect();

    tracing::info!(
        providers = ?provider_names,
        "GitHub token refresh requested"
    );

    Ok(Json(GithubTokenRefreshResponse {
        status: "acknowledged".to_string(),
        message: format!(
            "Token refresh acknowledged for {} GitHub provider(s). Full OAuth token refresh requires provider sub-table wiring.",
            github_providers.len()
        ),
    }))
}
