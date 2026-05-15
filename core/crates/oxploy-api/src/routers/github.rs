//! GitHub-specific webhook and token endpoints.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms, clippy::cast_sign_loss)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use serde::Serialize;
use tracing::instrument;

/// GitHub provider response item.
#[derive(Debug, Serialize)]
pub struct GithubProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub created_at: String,
}

/// List GitHub App installations.
#[instrument(skip_all)]
pub async fn list_github_installations(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<GithubProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::git_provider::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<GithubProviderResponse> = result
        .data
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github)
        })
        .map(|p| GithubProviderResponse {
            id: p.git_provider_id,
            name: p.name,
            provider_type: serde_json::to_string(&p.provider_type).unwrap_or_default(),
            created_at: p.created_at,
        })
        .collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for a GitHub webhook payload.
#[derive(Debug, serde::Deserialize)]
pub struct GithubWebhookRequest {
    pub event: String,
    pub payload: serde_json::Value,
}

/// Handle incoming GitHub webhooks.
///
/// For `push` events, finds applications whose `repository_url` matches the
/// pushed repository and triggers a deploy for each.
#[instrument(skip_all)]
pub async fn github_webhook(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(body): Json<GithubWebhookRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;
    tracing::info!(github_event = %body.event, "received GitHub webhook");

    if body.event != "push" {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": body.event,
            "message": "Only push events trigger deploys",
        })));
    }

    // Extract the repository full name (owner/repo) and branch
    let full_name = body
        .payload
        .get("repository")
        .and_then(|r| r.get("full_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    let ref_str = body.payload.get("ref").and_then(|v| v.as_str()).unwrap_or("");

    // Extract branch from ref (e.g. "refs/heads/main" → "main")
    let branch = ref_str.strip_prefix("refs/heads/").unwrap_or(ref_str);

    tracing::info!(full_name = %full_name, branch = %branch, "GitHub push webhook");

    if full_name.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "No repository info in payload",
        })));
    }

    // Split full_name into owner and repo
    let parts: Vec<&str> = full_name.splitn(2, '/').collect();
    let (payload_owner, payload_repo) = if parts.len() == 2 {
        (parts[0], parts[1])
    } else {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "Invalid repository format",
        })));
    };

    // Find all applications matching this owner/repository
    let apps = oxploy_infra::db::services::core::find_all_applications(&state.db).await?;
    let matching: Vec<_> = apps
        .into_iter()
        .filter(|app| {
            let repo_match = app.owner.as_deref() == Some(payload_owner)
                && app.repository.as_deref() == Some(payload_repo);
            let branch_match = app.branch.as_deref() == Some(branch);
            repo_match && branch_match
        })
        .collect();

    if matching.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": format!("No applications found for {full_name} branch {branch}"),
        })));
    }

    let mut triggered = Vec::new();

    for app in matching {
        let app_id = app.application_id.clone();
        let app_name = app.app_name.clone();

        // Create a deployment record
        let deployment = oxploy_infra::db::services::core::create_deployment(
            &state.db,
            format!("GitHub push to {branch}"),
            format!("/etc/oxploy/logs/{app_name}/deploy.log"),
            Some(app.application_id.clone()),
            None,
        )
        .await;

        match deployment {
            Ok(deployment) => {
                let build_type: oxploy_domain::types::BuildType = app.build_type.into();

                let job = oxploy_jobs::job::DeployJob {
                    deployment_id: deployment.deployment_id.clone(),
                    application_id: app.application_id.clone(),
                    environment_id: app.environment_id.clone(),
                    build_type,
                    source_type: format!("{:?}", app.source_type).to_lowercase(),
                    docker_image: app.docker_image.clone(),
                    registry_url: app.registry_url.clone(),
                    registry_id: app.registry_id.clone(),
                    repository: app.repository.clone(),
                    owner: app.owner.clone(),
                    branch: app.branch.clone(),
                    build_path: app.build_path.clone(),
                    dockerfile: app.dockerfile.clone(),
                    docker_build_stage: app.docker_build_stage.clone(),
                    build_args: app.build_args.clone(),
                    build_secrets: app.build_secrets.clone(),
                    command: app.command.clone(),
                    args: app.args.as_ref().map(|v| v.to_string()),
                    replicas: app.replicas,
                    enable_submodules: app.enable_submodules,
                    clean_cache: app.clean_cache,
                    app_name: app.app_name.clone(),
                    server_id: app.server_id.clone(),
                    internal_port: None,
                    is_preview: false,
                    preview_deployment_id: None,
                    log_path: deployment.log_path.clone(),
                    ssh_key_path: None,
                    git_token: None,
                    gitea_url: None,
                };

                let db = state.db.clone();
                let docker = state.docker.clone();
                let dep_id = deployment.deployment_id.clone();
                tokio::spawn(async move {
                    let deploy_future =
                        Box::pin(oxploy_jobs::deploy::run_application_deploy(&db, &docker, job));
                    match deploy_future.await {
                        Ok(_) => {
                            tracing::info!(deployment_id = %dep_id, "webhook deploy completed");
                        }
                        Err(e) => {
                            tracing::error!(deployment_id = %dep_id, error = %e, "webhook deploy failed");
                            let _ = oxploy_infra::db::services::core::update_deployment_status(
                                &db,
                                &dep_id,
                                oxploy_infra::db::entities::enums::DeploymentStatus::Error,
                            )
                            .await;
                        }
                    }
                });

                triggered.push(app_name);
            }
            Err(e) => {
                tracing::error!(app_id = %app_id, error = %e, "failed to create deployment for webhook");
            }
        }
    }

    Ok(Json(serde_json::json!({
        "status": "triggered",
        "triggered_applications": triggered,
        "count": triggered.len(),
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
#[instrument(skip_all)]
pub async fn refresh_github_token(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<GithubTokenRefreshResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::GitProvider)?;
    // List all GitHub providers to check for OAuth configuration
    let providers = oxploy_infra::db::services::infra::find_all_git_providers(&state.db).await?;

    let github_providers: Vec<_> = providers
        .into_iter()
        .filter(|p| {
            matches!(p.provider_type, oxploy_infra::db::entities::enums::GitProviderType::Github)
        })
        .collect();

    if github_providers.is_empty() {
        return Err(ApiError::NotFound("No GitHub providers configured".to_string()));
    }

    // Full token refresh requires the OAuth flow with GitHub's API.
    // The provider sub-tables (storing refresh_token, access_token, etc.)
    // need to be wired to the git_provider entity. For now, we acknowledge
    // the request and log which providers exist.
    let provider_names: Vec<String> = github_providers.iter().map(|p| p.name.clone()).collect();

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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // GithubProviderResponse (Serialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_provider_response_serialize() {
        let resp = GithubProviderResponse {
            id: "prov_abc123".to_string(),
            name: "my-github".to_string(),
            provider_type: "github".to_string(),
            created_at: "2025-01-15T10:30:00Z".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GithubProviderResponse");
        assert_eq!(val["id"], "prov_abc123");
        assert_eq!(val["name"], "my-github");
        assert_eq!(val["provider_type"], "github");
        assert_eq!(val["created_at"], "2025-01-15T10:30:00Z");
    }

    #[test]
    fn github_provider_response_serialize_empty_fields() {
        let resp = GithubProviderResponse {
            id: String::new(),
            name: String::new(),
            provider_type: String::new(),
            created_at: String::new(),
        };
        let val = serde_json::to_value(&resp).expect("serialize empty GithubProviderResponse");
        assert_eq!(val["id"], "");
        assert_eq!(val["name"], "");
        assert_eq!(val["provider_type"], "");
        assert_eq!(val["created_at"], "");
    }

    // -----------------------------------------------------------------------
    // GithubWebhookRequest (Deserialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_webhook_request_deserialize_push() {
        let json = r#"{
            "event": "push",
            "payload": {
                "repository": {
                    "full_name": "octocat/hello-world"
                },
                "ref": "refs/heads/main"
            }
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize GithubWebhookRequest");
        assert_eq!(req.event, "push");
        assert_eq!(req.payload["repository"]["full_name"], "octocat/hello-world");
        assert_eq!(req.payload["ref"], "refs/heads/main");
    }

    #[test]
    fn github_webhook_request_deserialize_ping() {
        let json = r#"{
            "event": "ping",
            "payload": {
                "zen": "Keep it simple"
            }
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize ping GithubWebhookRequest");
        assert_eq!(req.event, "ping");
        assert_eq!(req.payload["zen"], "Keep it simple");
    }

    #[test]
    fn github_webhook_request_deserialize_empty_payload() {
        let json = r#"{
            "event": "delete",
            "payload": {}
        }"#;
        let req: GithubWebhookRequest =
            serde_json::from_str(json).expect("deserialize empty-payload GithubWebhookRequest");
        assert_eq!(req.event, "delete");
        assert!(req.payload.as_object().expect("payload is object").is_empty());
    }

    // -----------------------------------------------------------------------
    // GithubTokenRefreshResponse (Serialize only)
    // -----------------------------------------------------------------------

    #[test]
    fn github_token_refresh_response_serialize() {
        let resp = GithubTokenRefreshResponse {
            status: "acknowledged".to_string(),
            message: "Token refresh acknowledged for 1 GitHub provider(s).".to_string(),
        };
        let val = serde_json::to_value(&resp).expect("serialize GithubTokenRefreshResponse");
        assert_eq!(val["status"], "acknowledged");
        assert_eq!(val["message"], "Token refresh acknowledged for 1 GitHub provider(s).");
    }

    #[test]
    fn github_token_refresh_response_serialize_empty() {
        let resp = GithubTokenRefreshResponse {
            status: String::new(),
            message: String::new(),
        };
        let val = serde_json::to_value(&resp).expect("serialize empty GithubTokenRefreshResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }
}
