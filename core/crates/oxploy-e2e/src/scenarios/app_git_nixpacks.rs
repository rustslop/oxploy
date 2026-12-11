//! The same page with no Dockerfile, so Nixpacks has to write the build:
//! it builds, and the image that was built serves the page through the proxy.
//!
//! The builder needs the `nixpacks` binary on the host the server runs
//! on; the published image carries it pinned (core/Dockerfile), and the
//! test bed installs the same pin on its VM.

use futures_util::future::BoxFuture;

use super::steps::{add_domain, deploy_long, git_app, project};
use crate::Failure;
use crate::env::Env;
use crate::git::{FIRST_PAGE, NIXPACKS_REPO};

/// The scenario: build from the page alone, serve it.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "nixpacks").await?;
        let url = env.git_url_of(NIXPACKS_REPO);
        let app = git_app(env, &api, &project, "nixpacksapp", "nixpacks", &url).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Build from a Git repository with Nixpacks");
        let status = deploy_long(env, &api, &app).await?;
        env.eq(
            "a repository without a Dockerfile builds with Nixpacks and deploys",
            status.as_str(),
            "done",
        );

        env.section("What the built image serves");
        let status = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the application answers through the proxy", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the page from the repository", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
