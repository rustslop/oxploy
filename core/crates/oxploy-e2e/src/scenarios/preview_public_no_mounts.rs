//! A public preview mounts none of the application's mounts (P05.S24,
//! PRV-018).

use futures_util::future::BoxFuture;

use super::steps::{
    PullEvent, accepted, add_domain, enable_previews, github_account, github_app, github_webhook,
    preview_host, project, pull_request_event, wait_preview,
};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::DOCKERFILE_REPO;

/// The scenario: a public preview container has none of the app's mounts.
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
        let github_id = github_account(env, &api, "nomounts-provider", "1001").await?;
        let project = project(env, &api, "nomounts").await?;
        let app =
            github_app(&api, &project, "mountapp", "dockerfile", "acme", "api", Some(&github_id))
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
        let mounted = api.post("mounts", serde_json::json!({ "mount_type": "volume", "service_type": "application", "mount_path": "/srv", "application_id": app.id, "volume_name": "mountapp-data" })).await?;
        accepted("mount the volume", &mounted)?;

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
        let _ = env.wait_route(&preview_host(&app.host(), 7), 200, 30).await;
        let mounted_in_preview = env
            .exec_in(
                &format!("oxploy-{subdomain}"),
                &[],
                &["sh", "-c", "test -d /srv && echo MOUNTED"],
            )
            .await;
        let mounted_in_preview = mounted_in_preview.map_or_else(|_| String::new(), |r| r.stdout);
        env.is(
            "the preview container has no /srv mount",
            !mounted_in_preview.contains("MOUNTED"),
            || format!("output: {mounted_in_preview}"),
        );
        Ok(())
    })
}
