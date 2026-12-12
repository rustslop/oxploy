//! A preview of a git-source application (P05.S24, PRV-020).
//!
//! Deployed again, its preview clones the branch on its row, not the
//! application's configured branch.

use futures_util::future::BoxFuture;

use super::steps::{
    accepted, add_domain, enable_previews, git_app, preview_host, project, wait_preview,
};
use crate::Failure;
use crate::api::{DeploymentKind, SaveGitProvider};
use crate::env::Env;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE, PAGE};

/// What the second version of the sample page says.
const SECOND_PAGE: &str = "<h1>oxploy-e2e second</h1>\n";

/// The scenario: redeploying a git-source preview keeps its branch.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "gitsourcebranch").await?;
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let first_sha = repo.head().to_string();
        let url = env.git_url_of(DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, "branchapp", "dockerfile", &url).await?;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;
        let host = preview_host(&app.host(), 9);

        let queued = api.post(&format!("applications/{}/preview-deploy", app.id), serde_json::json!({ "branch": "main", "commit_sha": first_sha, "pull_request_number": 9 })).await?;
        env.eq("the manual preview is accepted", &queued.code(), &202);
        let preview = wait_preview(env, &api, &app.id, 9).await;
        let preview_id =
            preview.get("id").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the preview deploys", waited.as_str(), "done");
        let _ = env.wait_route(&host, 200, 30).await;
        let answer = env.fetch(&host).await;
        env.eq("the preview serves the first page", answer.body.as_str(), FIRST_PAGE);

        env.section("Redeploy after the configured branch moved");
        repo.commit(&[(PAGE, SECOND_PAGE)], "Second page").map_err(Failure::from)?;
        let moved = api
            .save_git_provider(
                &app.id,
                &SaveGitProvider {
                    custom_git_url: url.clone(),
                    custom_git_branch: "no-such-branch".to_owned(),
                    custom_git_build_path: "/".to_owned(),
                },
            )
            .await?;
        accepted("move the configured branch", &moved)?;
        let redeployed = api
            .post(
                &format!("applications/{}/preview-deploy/{preview_id}/redeploy", app.id),
                serde_json::json!({}),
            )
            .await?;
        env.eq("the redeploy is accepted", &redeployed.code(), &202);
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the redeployed preview deploys", waited.as_str(), "done");
        let answer = env.fetch(&host).await;
        env.eq(
            "what answers is the new page on the preview's branch",
            answer.body.as_str(),
            SECOND_PAGE,
        );
        Ok(())
    })
}
