//! Git options (P05.S05): pin a commit, serve it, unpin, serve the tip.
//!
//! Shallow clone, Git LFS and deploy-key cloning are proven against
//! real repositories in the oxploy-infra git tests (`git_options_*`).

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{accepted, add_domain, deploy, git_app, project};
use crate::Failure;
use crate::env::Env;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE, PAGE};

/// What the second version of the sample page says.
const SECOND_PAGE: &str = "<h1>oxploy-e2e second</h1>\n";

/// The scenario: pin to the first commit, serve it, unpin, serve the tip.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "gitoptions").await?;
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        let first = repo.head().to_string();
        repo.commit(&[(PAGE, SECOND_PAGE)], "Second page").map_err(Failure::from)?;
        let url = env.git_url_of(DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, "gitpinapp", "dockerfile", &url).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Deploy pinned to the first commit");
        let pinned = api
            .patch(&format!("applications/{}", app.id), json!({ "git_commit_sha": first }))
            .await?;
        accepted("pin the commit", &pinned)?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the pinned deployment deploys", status.as_str(), "done");
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the pinned commit's page", answer.body.as_str(), FIRST_PAGE);

        env.section("Unpin and deploy the branch tip");
        let cleared =
            api.patch(&format!("applications/{}", app.id), json!({ "git_commit_sha": "" })).await?;
        accepted("clear the pin", &cleared)?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the unpinned deployment deploys", status.as_str(), "done");
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the tip's page", answer.body.as_str(), SECOND_PAGE);

        env.section("A pin that names no commit is refused");
        let bad = api
            .patch(&format!("applications/{}", app.id), json!({ "git_commit_sha": "not-a-sha" }))
            .await?;
        env.is("a malformed pin answers 422", bad.code() == 422, || bad.problem());
        Ok(())
    })
}
