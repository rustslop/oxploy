//! A fork preview made by hand (P05.S24, PRV-017).
//!
//! `POST /applications/{id}/preview-deploy` asks GitHub of the pull
//! request and queues its head, pinned, as the webhook does; the
//! redeploy route does the same for the preview it already keeps.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{
    add_domain, enable_previews, github_account, github_app, preview_host, project, wait_preview,
};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::{DOCKERFILE, DOCKERFILE_REPO, GitRepo, PAGE};

/// What the fork's page says.
const FORK_PAGE: &str = "<h1>oxploy-e2e fork</h1>\n";

/// The scenario: a manual fork preview builds the head GitHub names.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let fork = Arc::new(
            GitRepo::write(
                &env.work_dir().join("forkmanual"),
                &[(PAGE, FORK_PAGE), ("Dockerfile", DOCKERFILE)],
            )
            .map_err(Failure::from)?,
        );
        let fork_sha = fork.head().to_string();
        fake.add_repository("acme", "api", &repo);
        fake.add_fork("acme", "api", 7, &fork);
        fake.set_permission("acme", "api", "outsider", "write");
        fake.add_pull(
            "acme",
            "api",
            7,
            PullConfig {
                title: "Fork change".to_owned(),
                head_ref: "feature".to_owned(),
                head_sha: fork_sha.clone(),
                head_full_name: "outsider/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "outsider".to_owned(),
            },
        );
        let github_id = github_account(env, &api, "forkmanual-provider", "1001").await?;
        let project = project(env, &api, "forkmanual").await?;
        let app = github_app(
            &api,
            &project,
            "forkmanualapp",
            "dockerfile",
            "acme",
            "api",
            Some(&github_id),
        )
        .await?;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;
        let host = preview_host(&app.host(), 7);

        let queued = api.post(&format!("applications/{}/preview-deploy", app.id), serde_json::json!({ "branch": "feature", "commit_sha": fork_sha, "pull_request_number": 7 })).await?;
        env.eq("the manual fork preview is accepted", &queued.code(), &202);
        let preview = wait_preview(env, &api, &app.id, 7).await;
        let preview_id = preview.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the manual fork preview deploys", waited.as_str(), "done");
        let _ = env.wait_route(&host, 200, 30).await;
        let answer = env.fetch(&host).await;
        env.eq("what answers is the fork head's page", answer.body.as_str(), FORK_PAGE);

        let redeployed = api
            .post(
                &format!("applications/{}/preview-deploy/{preview_id}/redeploy", app.id),
                serde_json::json!({}),
            )
            .await?;
        env.eq("the redeploy is accepted", &redeployed.code(), &202);
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the redeployed fork preview deploys", waited.as_str(), "done");
        let answer = env.fetch(&host).await;
        env.eq("what answers is still the fork head's page", answer.body.as_str(), FORK_PAGE);
        Ok(())
    })
}
