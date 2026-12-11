//! A repository with no Dockerfile, built with Railpack.
//!
//! It builds, and the image that was built serves the page through the
//! proxy. The test bed has less than the 4 GiB Railpack asks for, so
//! the deploy log says so.

use futures_util::future::BoxFuture;

use super::steps::{add_domain, deploy_long, git_app, project};
use crate::Failure;
use crate::env::Env;
use crate::git::{FIRST_PAGE, NIXPACKS_REPO};

/// The scenario: build with Railpack from the page alone, serve it.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "railpack").await?;
        let url = env.git_url_of(NIXPACKS_REPO);
        let app = git_app(env, &api, &project, "railpackapp", "railpack", &url).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Build from a Git repository with Railpack");
        let status = deploy_long(env, &api, &app).await?;
        env.eq(
            "a repository without a Dockerfile builds with Railpack and deploys",
            status.as_str(),
            "done",
        );
        let log = env.deployment_log(&app.id);
        env.is(
            "the deploy log warns the build host has under 4 GiB of RAM",
            log.contains("GiB of RAM"),
            || {
                format!(
                    "deploy log tail: {}",
                    log.chars().skip(log.chars().count().saturating_sub(400)).collect::<String>()
                )
            },
        );

        env.section("What the built image serves");
        let status = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the application answers through the proxy", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the page from the repository", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
