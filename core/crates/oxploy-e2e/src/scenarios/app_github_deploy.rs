//! A private GitHub application deploys with its App token (P05.S19,
//! SRC-012): the clone carries a minted installation token, and no
//! token stands in the deploy answer that queued it.

use futures_util::future::BoxFuture;

use super::steps::{add_domain, github_account, github_app, project};
use crate::Failure;
use crate::api::{ApplicationAction, DeploymentKind};
use crate::env::Env;
use crate::git::{DOCKERFILE_REPO, FIRST_PAGE};

/// The scenario: deploy the private repository through its App account.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        fake.add_repository("acme", "api", &repo);
        fake.require_clone_auth("acme", "api");
        let github_id = github_account(env, &api, "deploy-provider", "1001").await?;
        let project = project(env, &api, "ghdeploy").await?;
        let app = github_app(
            &api,
            &project,
            "ghdeployapp",
            "dockerfile",
            "acme",
            "api",
            Some(&github_id),
        )
        .await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Deploy the private repository");
        let queued = api.application(&app.id, ApplicationAction::Deploy).await?;
        env.is("the deploy is accepted", (200..300).contains(&queued.code()), || queued.problem());
        env.is("no token stands in the queued answer", !queued.body.contains("fake-inst-"), || {
            "the answer carries a token".to_owned()
        });
        let status = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the private repository deploys", status.as_str(), "done");
        env.is(
            "the clone carried the installation token",
            fake.clone_auths().iter().any(|auth| auth.contains("fake-inst-1001")),
            || format!("clone auths: {:?}", fake.clone_auths()),
        );
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("what answers is the repository page", answer.body.as_str(), FIRST_PAGE);
        Ok(())
    })
}
