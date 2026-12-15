//! Preview lifecycle (P05.S06, P05.S17): a pull request opened, pushed
//! to again and closed against the fake GitHub.
//!
//! The second push rebuilds the same preview under the same id and
//! subdomain with the new branch and title, the type listing names its
//! deployments, and closing the pull request leaves no service, route,
//! image or build directory behind.

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{
    PullEvent, accepted, add_domain, enable_previews, github_account, github_app, github_webhook,
    preview_host, previews_of, project, pull_request_event, pull_request_number_of, wait_preview,
};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::docker::image_tags;
use crate::env::Env;
use crate::fake_github::PullConfig;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE};

/// The scenario: open, push again, close; nothing left behind.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo_base = fake.url();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let head_sha = repo.head().to_string();
        repo.add_branch("feature", repo.head());
        repo.add_branch("feature-two", repo.head());
        fake.add_repository("acme", "api", &repo);
        fake.add_pull(
            "acme",
            "api",
            7,
            PullConfig {
                title: "First title".to_owned(),
                head_ref: "feature".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "acme/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "dev1".to_owned(),
            },
        );
        let github_id = github_account(env, &api, "lifecycle-provider", "1001").await?;
        let project = project(env, &api, "lifecycle").await?;
        let app =
            github_app(&api, &project, "previewapp", "dockerfile", "acme", "api", Some(&github_id))
                .await?;
        enable_previews(&api, &app.id).await?;
        add_domain(&api, &app, &app.host()).await?;
        let host = preview_host(&app.host(), 7);

        env.section("A pull request opens its preview");
        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 7,
            title: "First title",
            head_ref: "feature",
            head_sha: &head_sha,
            head_full_name: "acme/api",
            base_ref: "main",
            author: "dev1",
            owner: "acme",
            repo: "api",
        });
        let (status, body) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the opened webhook answers 200", &status, &200);
        let _ = body;
        let preview = wait_preview(env, &api, &app.id, 7).await;
        let preview_id = preview.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        env.is("the preview stands", !preview_id.is_empty(), || {
            format!("no preview row: {preview}")
        });
        let subdomain =
            preview.get("app_name").and_then(Value::as_str).unwrap_or_default().to_owned();
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the preview deploy ends done", waited.as_str(), "done");
        let _ = env.wait_route(&host, 200, 30).await;
        let answer = env.fetch(&host).await;
        env.eq("the preview serves the repository page", answer.body.as_str(), FIRST_PAGE);

        env.section("A push to the pull request rebuilds the same preview");
        fake.add_pull(
            "acme",
            "api",
            7,
            PullConfig {
                title: "Second title".to_owned(),
                head_ref: "feature-two".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "acme/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "dev1".to_owned(),
            },
        );
        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "synchronize",
            number: 7,
            title: "Second title",
            head_ref: "feature-two",
            head_sha: &head_sha,
            head_full_name: "acme/api",
            base_ref: "main",
            author: "dev1",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the synchronize webhook answers 200", &status, &200);
        let updated = env
            .wait_for(100, std::time::Duration::from_secs(3), || async {
                let rows = previews_of(&api, &app.id).await;
                rows.iter().any(|row| {
                    row.get("pull_request_title").and_then(Value::as_str) == Some("Second title")
                })
            })
            .await;
        env.is("the preview row takes the new title", updated, || {
            "the title never changed".to_owned()
        });
        let again = previews_of(&api, &app.id).await;
        env.eq("still one preview row", &again.len(), &1);
        env.eq(
            "under the same id",
            again.first().and_then(|row| row.get("id")).and_then(Value::as_str).unwrap_or_default(),
            preview_id.as_str(),
        );
        env.eq(
            "under the same subdomain",
            again
                .first()
                .and_then(|row| row.get("app_name"))
                .and_then(Value::as_str)
                .unwrap_or_default(),
            subdomain.as_str(),
        );
        env.eq(
            "with the new branch",
            again
                .first()
                .and_then(|row| row.get("branch"))
                .and_then(Value::as_str)
                .unwrap_or_default(),
            "feature-two",
        );
        let listed = api.get("deployments/type/preview").await?;
        accepted("list preview deployments by type", &listed)?;
        env.is(
            "the type listing names the preview deploy",
            listed.body.contains(&preview_id),
            || "the listing does not name the preview".to_owned(),
        );
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the rebuilt preview ends done", waited.as_str(), "done");

        env.section("Closing the pull request tears the preview down");
        let deployments_before =
            api.deployments(DeploymentKind::Application, &app.id).await.unwrap_or_default();
        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "closed",
            number: 7,
            title: "Second title",
            head_ref: "feature-two",
            head_sha: &head_sha,
            head_full_name: "acme/api",
            base_ref: "main",
            author: "dev1",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the closed webhook answers 200", &status, &200);
        let gone = env.wait_until_gone(&subdomain, 60).await?;
        env.is("no service or container of the preview is left", gone.is_empty(), || {
            format!("left: {gone:?}")
        });
        let status = env.wait_route(&host, 404, 30).await;
        env.eq("the preview route is gone", &status, &404);
        let image_gone = env
            .wait_for(30, std::time::Duration::from_secs(2), || async {
                match env.inner().cloned() {
                    Some(docker) => image_tags(&docker)
                        .await
                        .unwrap_or_default()
                        .iter()
                        .all(|tag| !tag.contains(&subdomain)),
                    None => true,
                }
            })
            .await;
        let tags = match env.inner().cloned() {
            Some(docker) => image_tags(&docker).await.unwrap_or_default(),
            None => Vec::new(),
        };
        env.is(
            "no image of the preview is left",
            image_gone && !tags.iter().any(|tag| tag.contains(&subdomain)),
            || format!("tags: {}", tags.join(", ")),
        );
        let build_dirs_left = deployments_before
            .iter()
            .filter_map(|dep| dep.deployment_id.clone())
            .any(|id| std::path::Path::new("/tmp").join(format!("oxploy-build-{id}")).exists());
        env.is("no build directory of the preview is left", !build_dirs_left, || {
            "a build directory stands".to_owned()
        });
        let rows = previews_of(&api, &app.id).await;
        env.is("the preview row is gone", rows.is_empty(), || format!("{} rows left", rows.len()));

        env.section("The preview limit and the preview URL template");
        let patched = api
            .patch(
                &format!("applications/{}", app.id),
                serde_json::json!({
                    "preview_limit": 1,
                    "preview_url_template": "{{pr_id}}-t.{{domain}}",
                }),
            )
            .await?;
        accepted("set the preview limit and URL template", &patched)?;
        fake.add_pull(
            "acme",
            "api",
            11,
            PullConfig {
                title: "Templated".to_owned(),
                head_ref: "main".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "acme/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "dev1".to_owned(),
            },
        );
        let queued = api
            .post(
                &format!("applications/{}/preview-deploy", app.id),
                serde_json::json!({ "branch": "main", "commit_sha": head_sha.clone(), "pull_request_number": 11 }),
            )
            .await?;
        env.eq("a manual preview under the limit is accepted", &queued.code(), &202);
        let templated = wait_preview(env, &api, &app.id, 11).await;
        env.is("the templated preview stands", !templated.is_null(), || {
            "no preview row".to_owned()
        });
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the templated preview deploys", waited.as_str(), "done");
        let host11 = format!("11-t.{}", app.host());
        let _ = env.wait_route(&host11, 200, 30).await;
        let answer = env.fetch(&host11).await;
        env.eq("the preview serves under the templated host", answer.body.as_str(), FIRST_PAGE);

        fake.add_pull(
            "acme",
            "api",
            12,
            PullConfig {
                title: "Over the limit".to_owned(),
                head_ref: "main".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "acme/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "dev1".to_owned(),
            },
        );
        let over = api
            .post(
                &format!("applications/{}/preview-deploy", app.id),
                serde_json::json!({ "branch": "main", "commit_sha": head_sha.clone(), "pull_request_number": 12 }),
            )
            .await?;
        env.eq("a manual preview over the limit answers 409", &over.code(), &409);

        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 12,
            title: "Over the limit",
            head_ref: "main",
            head_sha: &head_sha,
            head_full_name: "acme/api",
            base_ref: "main",
            author: "dev1",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the over-limit webhook answers 200", &status, &200);
        let commented = env
            .wait_for(20, std::time::Duration::from_secs(3), || async {
                fake.comments()
                    .iter()
                    .any(|comment| comment.number == 12 && comment.body.contains("preview(s)"))
            })
            .await;
        env.is("the webhook leaves the preview-limit comment", commented, || {
            "no limit comment on pull request 12".to_owned()
        });
        let rows = previews_of(&api, &app.id).await;
        env.is(
            "the webhook queued no preview over the limit",
            !rows.iter().any(|row| pull_request_number_of(row) == Some(12)),
            || "a pull request 12 preview stands".to_owned(),
        );

        env.section("Public pull request deployments, turned on");
        let patched = api
            .patch(
                &format!("applications/{}", app.id),
                serde_json::json!({ "preview_limit": 10, "is_pr_deployments_public_enabled": false }),
            )
            .await?;
        accepted("turn public previews off and raise the limit", &patched)?;
        fake.set_permission("acme", "api", "outsider", "read");
        fake.add_fork("acme", "api", 13, &repo);
        fake.add_pull(
            "acme",
            "api",
            13,
            PullConfig {
                title: "Stranger change".to_owned(),
                head_ref: "feature".to_owned(),
                head_sha: head_sha.clone(),
                head_full_name: "outsider/api".to_owned(),
                base_ref: "main".to_owned(),
                author: "outsider".to_owned(),
            },
        );
        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "opened",
            number: 13,
            title: "Stranger change",
            head_ref: "feature",
            head_sha: &head_sha,
            head_full_name: "outsider/api",
            base_ref: "main",
            author: "outsider",
            owner: "acme",
            repo: "api",
        });
        let (status, _) = github_webhook(env, "pull_request", &payload).await?;
        env.eq("the stranger fork webhook answers 200", &status, &200);
        let blocked = env
            .wait_for(20, std::time::Duration::from_secs(3), || async {
                fake.comments()
                    .iter()
                    .any(|comment| comment.number == 13 && comment.body.contains("blocked for"))
            })
            .await;
        env.is("a stranger fork is blocked while public previews are off", blocked, || {
            "no blocked comment on pull request 13".to_owned()
        });

        let patched = api
            .patch(
                &format!("applications/{}", app.id),
                serde_json::json!({ "is_pr_deployments_public_enabled": true }),
            )
            .await?;
        accepted("turn public previews on", &patched)?;
        let payload = pull_request_event(PullEvent {
            repo_base: &repo_base,
            action: "synchronize",
            number: 13,
            title: "Stranger change",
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
        let preview13 = wait_preview(env, &api, &app.id, 13).await;
        env.is("the public fork preview stands", !preview13.is_null(), || {
            "no preview row".to_owned()
        });
        let waited = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the public fork preview deploys", waited.as_str(), "done");
        let host13 = format!("13-t.{}", app.host());
        let _ = env.wait_route(&host13, 200, 30).await;
        let answer = env.fetch(&host13).await;
        env.eq("what answers is the repository page", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
