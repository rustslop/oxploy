//! A pull-request webhook for a git-source application on github.com
//! (P05.S29, PRV-026). WAITING.
//!
//! The account such an application is asked through must be on GitHub
//! itself (`on_github_itself`), so the fake enterprise account is never
//! asked and its clone host is the real github.com - neither can be
//! served by the harness today.

use futures_util::future::BoxFuture;

use super::steps::{
    PullEvent, accepted, add_domain, enable_previews, github_account, github_webhook, preview_host,
    project, pull_request_event, wait_preview,
};
use crate::Failure;
use crate::api::{DeploymentKind, SaveGitProvider};
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE};

/// The scenario: the webhook queues a preview cloned through the account.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let head_sha = repo.head().to_string();
        fake.add_repository("org", "api", &repo);
        fake.grant("1001", "org", "api");
        fake.add_pull(
            "org",
            "api",
            7,
            PullConfig {
                title: "Title".to_owned(),
                head_ref: "feature".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "org/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "dev1".to_owned(),
            },
        );
        let github_id = github_account(env, &api, "webhook-provider", "1001").await?;
        let project = project(env, &api, "gitsourcewebhook").await?;
        let created = api.post("applications", serde_json::json!({ "name": "webhookapp", "project_id": project, "build_type": "dockerfile", "source_type": "git" })).await?;
        accepted("create the application", &created)?;
        let created: serde_json::Value = created.decode()?;
        let id =
            created.get("id").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
        let app = super::steps::App { id: id.clone(), name: "webhookapp".to_owned() };
        let saved = api
            .save_git_provider(
                &app.id,
                &SaveGitProvider {
                    custom_git_url: "https://github.com/org/api.git".to_owned(),
                    custom_git_branch: "main".to_owned(),
                    custom_git_build_path: "/".to_owned(),
                },
            )
            .await?;
        accepted("set the git source", &saved)?;
        let _ = github_id;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;

        let payload = pull_request_event(PullEvent {
            repo_base: "https://github.com",
            action: "opened",
            number: 7,
            title: "Title",
            head_ref: "feature",
            head_sha: &head_sha,
            head_full_name: "org/api",
            base_ref: "main",
            author: "dev1",
            owner: "org",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the webhook answers 200", &status, &200);
        let preview = wait_preview(env, &api, &app.id, 7).await;
        env.is("the preview stands", !preview.is_null(), || "no preview row".to_owned());
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the preview deploys", waited.as_str(), "done");
        let host = preview_host(&app.host(), 7);
        let _ = env.wait_route(&host, 200, 30).await;
        let answer = env.fetch(&host).await;
        env.eq("what answers is the repository page", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
