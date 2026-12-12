//! A small Python program built with the Heroku buildpacks through pack:
//! it builds, and the image that was built serves the page through the proxy.

use futures_util::future::BoxFuture;

use super::steps::{add_domain, deploy_long, git_app, project};
use crate::Failure;
use crate::env::Env;
use crate::git::{FIRST_PAGE, PY_REPO};

/// The scenario: build with the Heroku buildpacks, serve the page.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "heroku").await?;
        let url = env.git_url_of(PY_REPO);
        let app = git_app(env, &api, &project, "herokuapp", "heroku_buildpacks", &url).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Build from a Git repository with the Heroku buildpacks");
        // A pack build pulls the builder image and installs Python; on the
        // software-emulated test bed that is a quarter of an hour, not seconds.
        let status = deploy_long(env, &api, &app).await?;
        env.eq(
            "the repository builds with the Heroku buildpacks and deploys",
            status.as_str(),
            "done",
        );

        env.section("What the built image serves");
        let status = env.wait_route(&app.host(), 200, 30).await;
        env.eq("the application answers through the proxy", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the page from the repository", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
