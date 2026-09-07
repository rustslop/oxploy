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

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// Verify a GitHub webhook `X-Hub-Signature-256` header against the raw
/// request body (wiring-fixes task 12).
///
/// GitHub signs webhooks with HMAC-SHA256 when a webhook secret is
/// configured. Returns `Ok(())` when the signature matches (or the header is
/// absent and no secret is enforced), and an error message otherwise.
fn verify_github_signature(
    signature_header: Option<&str>,
    secret: &str,
    body: &[u8],
) -> Result<(), String> {
    let Some(header) = signature_header else {
        return Err("missing X-Hub-Signature-256 header".to_owned());
    };
    let Some(hex_sig) = header.strip_prefix("sha256=") else {
        return Err("malformed X-Hub-Signature-256 header".to_owned());
    };

    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|e| format!("invalid hmac key: {e}"))?;
    mac.update(body);
    let computed = mac.finalize().into_bytes();
    let computed_hex: String = computed.iter().map(|b| format!("{b:02x}")).collect();

    // Constant-time-ish comparison via length + byte equality on hex strings.
    if computed_hex.len() == hex_sig.len()
        && computed_hex.bytes().zip(hex_sig.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
    {
        Ok(())
    } else {
        Err("webhook signature mismatch".to_owned())
    }
}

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
/// Public endpoint (no session auth — git servers cannot authenticate);
/// integrity is enforced via the `X-Hub-Signature-256` HMAC when a webhook
/// secret is configured on any GitHub provider (wiring-fixes task 12).
///
/// Accepts either GitHub's native delivery format (raw event payload +
/// `X-GitHub-Event` header) or the oxploy envelope `{event, payload}`.
///
/// Event handling (notifications-git tasks 2–3/6):
/// - `ping` → acknowledged, no deploy
/// - `push` → skip-ci keyword check, then watch-path-gated deploys for
///   matching applications
/// - `registry_package` → deploy matching docker-source applications
///   (GHCR image pushed)
/// - `pull_request` (opened/synchronize) → preview deployment on the PR
///   branch for applications with previews enabled
#[instrument(skip_all)]
pub async fn github_webhook(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    // 1. Parse the event + payload.
    let header_event =
        headers.get("x-github-event").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let signature = headers.get("x-hub-signature-256").and_then(|v| v.to_str().ok());

    let parsed: Option<GithubWebhookRequest> =
        serde_json::from_slice::<GithubWebhookRequest>(&body).ok();
    let (event, payload) = if let Some(req) = parsed {
        let event = header_event.unwrap_or(req.event);
        (event, req.payload)
    } else {
        let Some(event) = header_event else {
            return Err(ApiError::BadRequest(
                "missing X-GitHub-Event header and body is not an {event,payload} envelope"
                    .to_owned(),
            ));
        };
        let payload: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("invalid webhook payload: {e}")))?;
        (event, payload)
    };

    tracing::info!(github_event = %event, "received GitHub webhook");

    // 2. Verify the HMAC signature when any provider has a webhook secret.
    // Fail-closed stopgap (decider round 6): with no secret configured the
    // endpoint is disabled (503) unless OXPLOY_WEBHOOK_ALLOW_UNSIGNED=true
    // explicitly opts back into the legacy warn-and-accept behavior.
    let secrets = load_github_webhook_secrets(&state).await?;
    if secrets.is_empty() {
        if !super::git_provider::webhook_unsigned_allowed() {
            tracing::warn!(
                "no GitHub webhook secret configured — rejecting webhook (fail-closed stopgap)"
            );
            return Err(super::git_provider::webhook_unsigned_rejected("GitHub"));
        }
        tracing::warn!(
            "no GitHub webhook secret configured — accepting unsigned webhook (configure a \
             GitHub provider webhook secret to enforce HMAC verification)"
        );
    } else if body.is_empty() {
        // GitHub always signs non-empty bodies; an empty body with secrets
        // configured cannot be verified.
        return Err(ApiError::BadRequest("empty webhook body".to_owned()));
    } else {
        let valid =
            secrets.iter().any(|secret| verify_github_signature(signature, secret, &body).is_ok());
        if !valid {
            tracing::warn!("GitHub webhook signature verification failed");
            return Err(ApiError::BadRequest("webhook signature verification failed".to_owned()));
        }
    }

    // 3. Ping handshake (notifications-git task 2).
    if event == "ping" {
        return Ok(Json(serde_json::json!({
            "status": "ok",
            "message": "Ping received, webhook is active",
        })));
    }

    if event != "push" && event != "registry_package" && event != "pull_request" {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "event": event,
            "message": "Only push, registry_package, and pull_request events trigger deploys",
        })));
    }

    // 4. Extract the repository (owner/repo).
    let full_name = payload
        .get("repository")
        .and_then(|r| r.get("full_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if full_name.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "No repository info in payload",
        })));
    }

    let Some((payload_owner, payload_repo)) = full_name.split_once('/') else {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": "Invalid repository format",
        })));
    };

    // 5. GHCR package push: deploy matching docker-source applications
    // (upstream [refreshToken].ts registry_package handling).
    if event == "registry_package" {
        let triggered = super::git_provider::spawn_matching_deploys_any_branch(
            &state,
            "GitHub registry_package",
            payload_owner,
            payload_repo,
        )
        .await?;
        return Ok(Json(serde_json::json!({
            "status": "triggered",
            "triggered_applications": triggered,
            "count": triggered.len(),
        })));
    }

    // 6. Skip-ci keyword gate on the head commit message (task 2).
    let commit_message = oxploy_providers::webhook::push_commit_message(
        oxploy_providers::webhook::GitProvider::Github,
        &payload,
    );
    if oxploy_providers::webhook::has_skip_keyword(&commit_message) {
        return Ok(Json(serde_json::json!({
            "status": "skipped",
            "message": "Deployment skipped: commit message contains skip keyword",
        })));
    }

    // 7. Pull-request previews (task 6).
    if event == "pull_request" {
        let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("");
        if action != "opened" && action != "synchronize" {
            return Ok(Json(serde_json::json!({
                "status": "ignored",
                "action": action,
                "message": "Only opened/synchronize pull requests trigger preview deploys",
            })));
        }
        let pr = payload.get("pull_request").cloned().unwrap_or_default();
        let pr_number = pr
            .get("number")
            .and_then(|v| v.as_u64())
            .or_else(|| payload.get("number").and_then(|v| v.as_u64()))
            .unwrap_or_default();
        let pr_branch =
            pr.get("head").and_then(|h| h.get("ref")).and_then(|v| v.as_str()).unwrap_or_default();
        let base_branch =
            pr.get("base").and_then(|b| b.get("ref")).and_then(|v| v.as_str()).unwrap_or_default();
        let pr_title = pr.get("title").and_then(|v| v.as_str()).unwrap_or_default();
        let pr_url = pr.get("html_url").and_then(|v| v.as_str()).unwrap_or_default();

        let previews = super::git_provider::spawn_matching_previews(
            &state,
            payload_owner,
            payload_repo,
            base_branch,
            pr_number,
            pr_branch,
            pr_title,
            pr_url,
        )
        .await?;

        // Best-effort PR status comment via the GitHub App installation
        // token when one is configured (task 5/6); never blocks the deploy.
        if !previews.is_empty() {
            let db = state.db.clone();
            let owner_owned = payload_owner.to_owned();
            let repo_owned = payload_repo.to_owned();
            let previews_for_comment = previews.clone();
            tokio::spawn(async move {
                post_pr_start_comment(
                    &db,
                    &owner_owned,
                    &repo_owned,
                    pr_number,
                    &previews_for_comment,
                )
                .await;
            });
        }

        return Ok(Json(serde_json::json!({
            "status": "triggered",
            "previews": previews,
            "count": previews.len(),
        })));
    }

    // 8. Push: branch extraction + changed files for watch-path gating.
    let ref_str = payload.get("ref").and_then(|v| v.as_str()).unwrap_or("");
    let branch = ref_str.strip_prefix("refs/heads/").unwrap_or(ref_str);

    tracing::info!(full_name = %full_name, branch = %branch, "GitHub push webhook");

    let changed_files = oxploy_providers::webhook::push_changed_files(
        oxploy_providers::webhook::GitProvider::Github,
        &payload,
    );

    let triggered = super::git_provider::spawn_matching_deploys(
        &state,
        "GitHub",
        payload_owner,
        payload_repo,
        branch,
        &changed_files,
    )
    .await?;

    if triggered.is_empty() {
        return Ok(Json(serde_json::json!({
            "status": "ignored",
            "message": format!("No applications found for {full_name} branch {branch}"),
        })));
    }

    Ok(Json(serde_json::json!({
        "status": "triggered",
        "triggered_applications": triggered,
        "count": triggered.len(),
    })))
}

/// Post the "preview building" comment on a PR using a GitHub App
/// installation token (best-effort — logged and skipped when no app is
/// configured).
async fn post_pr_start_comment(
    db: &sea_orm::DatabaseConnection,
    owner: &str,
    repo: &str,
    pr_number: u64,
    previews: &[String],
) {
    use sea_orm::EntityTrait;
    let Ok(providers) = oxploy_infra::db::entities::github::Entity::find().all(db).await else {
        return;
    };
    for p in providers {
        let (Some(app_id), Some(key), Some(inst)) =
            (p.github_app_id, p.github_private_key.as_deref(), p.github_installation_id.as_deref())
        else {
            continue;
        };
        let Ok(inst_id) = inst.parse::<u64>() else { continue };
        let Ok(app_client) =
            oxploy_providers::github::GitHubClient::new_app(i64::from(app_id), key)
        else {
            continue;
        };
        let Ok(client) = app_client.installation(inst_id) else { continue };
        let body = format!(
            "Oxploy preview deployment started for {} preview(s): {}",
            previews.len(),
            previews.join(", ")
        );
        if let Err(e) = client.post_issue_comment(owner, repo, pr_number, &body).await {
            tracing::warn!(owner, repo, pr_number, error = %e, "failed to post PR preview comment");
        }
        return;
    }
}

/// Load all configured GitHub webhook secrets for HMAC verification.
async fn load_github_webhook_secrets(state: &AppState) -> Result<Vec<String>, ApiError> {
    use sea_orm::EntityTrait;
    let providers = oxploy_infra::db::entities::github::Entity::find()
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load github providers: {e}")))?;
    Ok(providers
        .into_iter()
        .filter_map(|p| p.github_webhook_secret)
        .filter(|s| !s.is_empty())
        .collect())
}

/// Query parameters for listing GitHub repositories.
#[derive(Debug, serde::Deserialize)]
pub struct ListGithubReposParams {
    /// Items per page.
    #[serde(default = "default_github_per_page")]
    pub per_page: i64,
}

fn default_github_per_page() -> i64 {
    30
}

/// List GitHub repositories visible to the configured GitHub App
/// installation (notifications-git task 4 — parity with the other three
/// providers' repo pickers; dokploy utils/providers/github.ts:240).
#[instrument(skip_all)]
pub async fn list_repositories(
    auth: AuthUser,
    Query(params): Query<ListGithubReposParams>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use sea_orm::EntityTrait;
    auth.require_permission(Action::Read, ResourceType::GitProvider)?;

    let providers = oxploy_infra::db::entities::github::Entity::find()
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load github providers: {e}")))?;

    let mut all_repos = Vec::new();
    for p in &providers {
        let (Some(app_id), Some(key), Some(inst)) =
            (p.github_app_id, p.github_private_key.as_deref(), p.github_installation_id.as_deref())
        else {
            continue;
        };
        let Ok(inst_id) = inst.parse::<u64>() else { continue };
        let Ok(app_client) =
            oxploy_providers::github::GitHubClient::new_app(i64::from(app_id), key)
        else {
            continue;
        };
        let Ok(client) = app_client.installation(inst_id) else {
            continue;
        };
        match client.list_repositories(params.per_page.clamp(1, 100) as u32).await {
            Ok(repos) => {
                for r in repos {
                    all_repos.push(serde_json::json!({
                        "full_name": r.full_name,
                        "private": r.private,
                        "default_branch": r.default_branch,
                        "description": r.description,
                        "clone_url": r.clone_url,
                        "ssh_url": r.ssh_url,
                    }));
                }
            }
            Err(e) => {
                tracing::warn!(provider = %p.github_id, error = %e, "GitHub repo listing failed");
            }
        }
    }

    let total = all_repos.len();
    Ok(Json(serde_json::json!({
        "repositories": all_repos,
        "total": total,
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
        let resp = GithubTokenRefreshResponse { status: String::new(), message: String::new() };
        let val = serde_json::to_value(&resp).expect("serialize empty GithubTokenRefreshResponse");
        assert_eq!(val["status"], "");
        assert_eq!(val["message"], "");
    }
}
