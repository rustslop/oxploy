//! Pre- and post-deploy commands (P05.S08): each hook's output reaches
//! the deploy log, and a failing pre-deploy command stops the deploy
//! with the old version still serving.

use futures_util::future::BoxFuture;

use super::steps::{accepted, add_domain, deploy, git_app, project};
use crate::Failure;
use crate::env::Env;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE, PAGE};

/// What the second version of the sample page says.
const SECOND_PAGE: &str = "<h1>oxploy-e2e second</h1>\n";

/// The scenario: hooks run, log, and a failing pre-deploy stops the deploy.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "hooks").await?;
        let url = env.git_url_of(DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, "hooksapp", "dockerfile", &url).await?;
        add_domain(&api, &app, &app.host()).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("v1 deploys", status.as_str(), "done");
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("v1 serves the first page", answer.body.as_str(), FIRST_PAGE);

        env.section("Both hooks run and write to the deploy log");
        let patched = api
            .patch(
                &format!("applications/{}", app.id),
                serde_json::json!({
                    "pre_deploy_command": "echo pre-hook-marker",
                    "pre_deploy_container": "oxploy-hooksapp.1",
                    "post_deploy_command": "echo post-hook-marker",
                    "post_deploy_container": "oxploy-hooksapp.1",
                }),
            )
            .await?;
        accepted("set the deploy hooks", &patched)?;
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        repo.commit(&[(PAGE, SECOND_PAGE)], "Second page").map_err(Failure::from)?;
        let status = deploy(env, &api, &app).await?;
        env.eq("v2 deploys with both hooks", status.as_str(), "done");
        let log = env.deployment_log(&app.id);
        env.is(
            "the pre-deploy hook's output is in the log",
            log.contains("pre-hook-marker"),
            || "no pre-hook-marker in the deploy log".to_owned(),
        );
        env.is(
            "the post-deploy hook's output is in the log",
            log.contains("post-hook-marker"),
            || "no post-hook-marker in the deploy log".to_owned(),
        );
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("v2 serves the second page", answer.body.as_str(), SECOND_PAGE);

        env.section("A failing pre-deploy command leaves the old version alone");
        let patched = api
            .patch(
                &format!("applications/{}", app.id),
                serde_json::json!({ "pre_deploy_command": "echo about-to-fail && false", "pre_deploy_container": "oxploy-hooksapp.1" }),
            )
            .await?;
        accepted("make the pre-deploy hook fail", &patched)?;
        repo.commit(&[(PAGE, FIRST_PAGE)], "Third page, back to the first")
            .map_err(Failure::from)?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the deploy fails at the pre-deploy hook", status.as_str(), "error");
        let log = env.deployment_log(&app.id);
        env.is("the failing hook's output is in the log", log.contains("about-to-fail"), || {
            "no about-to-fail in the deploy log".to_owned()
        });
        let status = env.wait_route(&app.host(), 200, 30).await;
        env.eq("the old version still answers through the proxy", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is still the second page", answer.body.as_str(), SECOND_PAGE);
        Ok(())
    })
}
