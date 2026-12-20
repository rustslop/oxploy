//! A failed preview leaves the application's status alone (P05.S24,
//! PRV-019).

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{
    PullEvent, add_domain, deploy, enable_previews, github_account, github_app, github_webhook,
    project, pull_request_event, wait_preview,
};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE, PAGE};

/// A Dockerfile whose build always fails.
const BROKEN_DOCKERFILE: &str = "FROM busybox:1.37\nRUN false\n";

/// The scenario: a failing preview does not touch the app's status.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo_base = fake.url();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        fake.add_repository("acme", "api", &repo);
        let github_id = github_account(env, &api, "statusown-provider", "1001").await?;
        let project = project(env, &api, "statusown").await?;
        let app =
            github_app(&api, &project, "statusapp", "dockerfile", "acme", "api", Some(&github_id))
                .await?;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the production deploy ends done", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await;
        let app_row: Value = api
            .get(&format!("applications/{}", app.id))
            .await
            .map_or(Value::Null, |r| r.decode().unwrap_or_default());
        env.eq(
            "the application stands running",
            app_row.get("application_status").and_then(Value::as_str).unwrap_or_default(),
            "running",
        );

        env.section("Break the build and open a preview");
        repo.commit(&[("Dockerfile", BROKEN_DOCKERFILE), (PAGE, FIRST_PAGE)], "Break the build")
            .map_err(Failure::from)?;
        let broken_sha = repo.head().to_string();
        repo.add_branch("feature", repo.head());
        fake.add_pull(
            "acme",
            "api",
            9,
            PullConfig {
                title: "Broken".to_owned(),
                head_ref: "feature".to_owned(),
                head_sha: broken_sha.clone(),
                head_full_name: "acme/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "dev1".to_owned(),
            },
        );
        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 9,
            title: "Broken",
            head_ref: "feature",
            head_sha: &broken_sha,
            head_full_name: "acme/api",
            base_ref: "main",
            author: "dev1",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the webhook answers 200", &status, &200);
        let _ = wait_preview(env, &api, &app.id, 9).await;
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the preview deploy fails", waited.as_str(), "error");
        let app_row: Value = api
            .get(&format!("applications/{}", app.id))
            .await
            .map_or(Value::Null, |r| r.decode().unwrap_or_default());
        env.eq(
            "the application still stands running",
            app_row.get("application_status").and_then(Value::as_str).unwrap_or_default(),
            "running",
        );
        Ok(())
    })
}
