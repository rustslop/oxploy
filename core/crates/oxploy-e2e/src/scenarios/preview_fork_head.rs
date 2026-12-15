//! A collaborator's fork preview (P05.S23, PRV-014).
//!
//! Built from the head of the pull request, fetched as
//! `refs/pull/<number>/head` of the base repository, and served under
//! the preview address.

use std::sync::Arc;

use futures_util::future::BoxFuture;

use super::steps::{
    PullEvent, add_domain, enable_previews, github_account, github_app, github_webhook,
    preview_host, project, pull_request_event, wait_preview,
};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::{DOCKERFILE, DOCKERFILE_REPO, GitRepo, PAGE};

/// What the fork's page says.
const FORK_PAGE: &str = "<h1>oxploy-e2e fork</h1>\n";

/// The scenario: a collaborator fork builds its own head.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo_base = fake.url();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let fork = Arc::new(
            GitRepo::write(
                &env.work_dir().join("fork7"),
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
        let github_id = github_account(env, &api, "forkhead-provider", "1001").await?;
        let project = project(env, &api, "forkhead").await?;
        let app =
            github_app(&api, &project, "forkapp", "dockerfile", "acme", "api", Some(&github_id))
                .await?;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;

        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 7,
            title: "Fork change",
            head_ref: "feature",
            head_sha: &fork_sha,
            head_full_name: "outsider/api",
            base_ref: "main",
            author: "outsider",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the fork webhook answers 200", &status, &200);
        let preview = wait_preview(env, &api, &app.id, 7).await;
        env.is("the fork preview stands", !preview.is_null(), || "no preview row".to_owned());
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the fork preview deploys", waited.as_str(), "done");
        let host = preview_host(&app.host(), 7);
        let _ = env.wait_route(&host, 200, 30).await;
        let answer = env.fetch(&host).await;
        env.eq("what answers is the fork head's page", answer.body.as_str(), FORK_PAGE);
        Ok(())
    })
}
