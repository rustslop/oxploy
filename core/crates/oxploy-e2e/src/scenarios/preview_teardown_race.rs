//! A preview deploy torn down mid-build (P05.S23, PRV-016).
//!
//! Whatever point of the deploy the teardown lands at, nothing of the
//! preview is left: no service, route file or image.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{
    PullEvent, add_domain, enable_previews, github_account, github_app, github_webhook,
    preview_host, project, pull_request_event, wait_preview,
};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::docker::image_tags;
use crate::env::Env;
use crate::git::{FIRST_PAGE, GitRepo, PAGE};

/// A Dockerfile whose build takes a while by construction.
const SLOW_DOCKERFILE: &str = "FROM busybox:1.37\nRUN sleep 45\nCOPY index.html /www/index.html\nCMD [\"/bin/busybox\", \"httpd\", \"-f\", \"-p\", \"80\", \"-h\", \"/www\"]\n";

/// The scenario: close the pull request while its preview still builds.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo_base = fake.url();
        let slow = Arc::new(
            GitRepo::write(
                &env.work_dir().join("slow7"),
                &[(PAGE, FIRST_PAGE), ("Dockerfile", SLOW_DOCKERFILE)],
            )
            .map_err(Failure::from)?,
        );
        let head_sha = slow.head().to_string();
        slow.add_branch("feature", slow.head());
        fake.add_repository("acme", "api", &slow);
        let github_id = github_account(env, &api, "slow-provider", "1001").await?;
        let project = project(env, &api, "slowpreview").await?;
        let app =
            github_app(&api, &project, "slowapp", "dockerfile", "acme", "api", Some(&github_id))
                .await?;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;
        let host = preview_host(&app.host(), 7);

        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 7,
            title: "Slow",
            head_ref: "feature",
            head_sha: &head_sha,
            head_full_name: "acme/api",
            base_ref: "main",
            author: "dev1",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the opened webhook answers 200", &status, &200);
        let preview = wait_preview(env, &api, &app.id, 7).await;
        let subdomain =
            preview.get("app_name").and_then(Value::as_str).unwrap_or_default().to_owned();
        env.is("the preview stands", !subdomain.is_empty(), || "no preview row".to_owned());
        // Let the build get properly under way, then close the pull request.
        let _ = env
            .wait_for(20, std::time::Duration::from_secs(3), || async {
                let rows =
                    api.deployments(DeploymentKind::Application, &app.id).await.unwrap_or_default();
                rows.first().is_some_and(|row| row.status.as_deref() == Some("running"))
            })
            .await;
        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "closed",
            number: 7,
            title: "Slow",
            head_ref: "feature",
            head_sha: &head_sha,
            head_full_name: "acme/api",
            base_ref: "main",
            author: "dev1",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the closed webhook answers 200", &status, &200);
        // The deploy may end cancelled, failed, or done-then-removed; the
        // settlement is judged on what is left, not on how it ended.
        let _ = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await;
        let gone = env.wait_until_gone(&subdomain, 60).await?;
        env.is("no service or container of the preview is left", gone.is_empty(), || {
            format!("left: {gone:?}")
        });
        let status = env.wait_route(&host, 404, 30).await;
        env.eq("no route of the preview is left", &status, &404);
        let tags = match env.inner().cloned() {
            Some(docker) => image_tags(&docker).await.unwrap_or_default(),
            None => Vec::new(),
        };
        env.is(
            "no image of the preview is left",
            !tags.iter().any(|tag| tag.contains(&subdomain)),
            || format!("tags: {}", tags.join(", ")),
        );
        Ok(())
    })
}
