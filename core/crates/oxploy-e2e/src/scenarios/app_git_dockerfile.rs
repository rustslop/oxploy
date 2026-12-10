//! A public Git repository with a Dockerfile: it builds, and the image that
//! was built serves the repository's page through the proxy.

use futures_util::future::BoxFuture;

use super::steps::{add_domain, deploy, git_app, project};
use crate::Failure;
use crate::env::Env;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE};

/// The scenario: build from the repository, serve its page.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "git").await?;
        let url = env.git_url_of(DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, "gitapp", "dockerfile", &url).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Build from a Git repository");
        let status = deploy(env, &api, &app).await?;
        env.eq("Dockerfile from a public Git URL builds and deploys", status.as_str(), "done");

        env.section("What the built image serves");
        let status = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the application answers through the proxy", &status, &200);
        let answer = env.fetch(&app.host()).await;
        // The base image has no page; only an image built from the repository can answer with this one.
        env.eq("what answers is the page from the repository", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
