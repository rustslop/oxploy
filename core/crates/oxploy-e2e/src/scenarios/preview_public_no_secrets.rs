//! A public fork preview (P05.S23, PRV-015).
//!
//! Built for an author who is no collaborator: its container holds
//! the preview overlay's variables alone, never a production env value.

use futures_util::future::BoxFuture;

use super::steps::{
    PullEvent, accepted, add_domain, enable_previews, github_account, github_app, github_webhook,
    preview_host, project, pull_request_event, wait_preview,
};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE};

/// The scenario: a public preview's container holds no production env.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo_base = fake.url();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let head_sha = repo.head().to_string();
        fake.add_repository("acme", "api", &repo);
        fake.add_fork("acme", "api", 7, &repo);
        fake.set_permission("acme", "api", "outsider", "read");
        fake.add_pull(
            "acme",
            "api",
            7,
            PullConfig {
                title: "Drive-by change".to_owned(),
                head_ref: "feature".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "outsider/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "outsider".to_owned(),
            },
        );
        let github_id = github_account(env, &api, "public-provider", "1001").await?;
        let project = project(env, &api, "publicsecrets").await?;
        let app =
            github_app(&api, &project, "publicapp", "dockerfile", "acme", "api", Some(&github_id))
                .await?;
        enable_previews(&api, &app.id).await?;
        // A public preview is one the application allows: without the toggle
        // a non-collaborator fork is blocked, not built (PRV-009).
        let public = api
            .patch(
                &format!("applications/{}", app.id),
                serde_json::json!({ "is_pr_deployments_public_enabled": true }),
            )
            .await?;
        accepted("allow public pull request previews", &public)?;
        add_domain(&api, &app, &app.host()).await?;
        for (key, value, preview) in
            [("PROD_SECRET", "prod-value-123", false), ("PREVIEW_ONLY", "preview-value-456", true)]
        {
            let created = api
                .post(
                    &format!("applications/{}/env-vars", app.id),
                    serde_json::json!({ "key": key, "value": value, "preview": preview }),
                )
                .await?;
            accepted("set an environment variable", &created)?;
        }

        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 7,
            title: "Drive-by change",
            head_ref: "feature",
            head_sha: &head_sha,
            head_full_name: "outsider/api",
            base_ref: "main",
            author: "outsider",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the public fork webhook answers 200", &status, &200);
        let preview = wait_preview(env, &api, &app.id, 7).await;
        let subdomain = preview
            .get("app_name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the public preview deploys", waited.as_str(), "done");
        let host = preview_host(&app.host(), 7);
        let _ = env.wait_route(&host, 200, 30).await;
        let answer = env.fetch(&host).await;
        env.eq("what answers is the repository page", answer.body.as_str(), FIRST_PAGE);
        let printed = env.exec_in(&format!("oxploy-{subdomain}"), &[], &["env"]).await;
        let printed = printed.map_or_else(|_| String::new(), |r| r.stdout);
        env.is(
            "the container holds the preview overlay",
            printed.contains("PREVIEW_ONLY=preview-value-456"),
            || format!("container env: {printed}"),
        );
        env.is(
            "the container holds no production env value",
            !printed.contains("PROD_SECRET"),
            || format!("container env: {printed}"),
        );
        Ok(())
    })
}
