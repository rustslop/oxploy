//! The log of a webhook preview deploy (P05.S21, PRV-013).
//!
//! A preview deployed by a `pull_request` webhook writes its deploy log
//! under `<data dir>/deployments/<preview id>/log`, where a manual
//! preview deploy writes it too.

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{
    PullEvent, add_domain, enable_previews, github_account, github_app, github_webhook,
    preview_host, project, pull_request_event, wait_preview,
};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::DOCKERFILE_REPO;

/// The scenario: webhook and manual previews log in the data dir.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo_base = fake.url();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let head_sha = repo.head().to_string();
        repo.add_branch("feature", repo.head());
        fake.add_repository("acme", "api", &repo);
        let github_id = github_account(env, &api, "logpath-provider", "1001").await?;
        let project = project(env, &api, "logpath").await?;
        let app =
            github_app(&api, &project, "logapp", "dockerfile", "acme", "api", Some(&github_id))
                .await?;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("A webhook preview writes its log in the data dir");
        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 7,
            title: "Log path",
            head_ref: "feature",
            head_sha: &head_sha,
            head_full_name: "acme/api",
            base_ref: "main",
            author: "dev1",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the webhook answers 200", &status, &200);
        let preview = wait_preview(env, &api, &app.id, 7).await;
        let preview_id = preview.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the webhook preview deploys", waited.as_str(), "done");
        let log_path =
            env.work_dir().join("data").join("deployments").join(&preview_id).join("log");
        let log = std::fs::read_to_string(&log_path).unwrap_or_default();
        env.is("its log stands in the data dir", log.contains("index.html"), || {
            format!("no log at {} ({} bytes read)", log_path.display(), log.len())
        });
        let _ = preview_host(&app.host(), 7);

        env.section("A manual preview writes its log in the same place");
        fake.add_pull(
            "acme",
            "api",
            8,
            PullConfig {
                title: "Manual".to_owned(),
                head_ref: "main".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "acme/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "dev1".to_owned(),
            },
        );
        let manual = api
            .post(
                &format!("applications/{}/preview-deploy", app.id),
                serde_json::json!({ "branch": "main", "commit_sha": head_sha, "pull_request_number": 8 }),
            )
            .await.map_err(Failure::from)?;
        env.eq("the manual preview is accepted", &manual.code(), &202);
        let manual_body: Value = manual.decode().map_err(Failure::from)?;
        let manual_id =
            manual_body.get("preview_id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the manual preview deploys", waited.as_str(), "done");
        let manual_log = std::fs::read_to_string(
            env.work_dir().join("data").join("deployments").join(&manual_id).join("log"),
        )
        .unwrap_or_default();
        env.is("its log stands beside the webhook one", manual_log.contains("index.html"), || {
            "no manual preview log in the data dir".to_owned()
        });
        Ok(())
    })
}
