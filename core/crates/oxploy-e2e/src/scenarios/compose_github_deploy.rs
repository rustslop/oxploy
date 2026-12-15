//! Clone a private GitHub compose for its deploy with its App token
//! (P06.S22): `POST /compose/{id}/deploy` of a `github` compose bound to
//!
//! a GitHub App mints an installation token as the job runs, clones the
//! private repository with it, and deploys — and the saved job payload
//! holds no token. The GitHub here is the harness's fake.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{compose_log_text, deploy_compose, fake_github, github_app_account, project};
use crate::Failure;
use crate::env::Env;
use crate::git::FAKE_GITHUB_TOKEN;

/// Owner and repository the fake GitHub holds.
const OWNER: &str = "e2eowner";
const REPO: &str = "secretrepo";

/// The scenario: account, compose, deploy, check the job payload.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "github-deploy").await?;
        let file =
            "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n";
        let fake = fake_github(env, &[("docker-compose.yml", file)]).await?;
        let github_id = github_app_account(env, &api, &fake.url()).await?;
        let stack =
            {
                let created = api.post("compose", json!({
                "name": "ghdeploy", "project_id": project, "compose_source_type": "github",
                "owner": OWNER, "repository": REPO, "github_id": github_id,
            })).await?;
                env.is("the GitHub compose is made", matches!(created.code(), 200 | 201), || {
                    created.problem()
                });
                let created_json: Value = created.decode()?;
                env.need(
                    "compose id",
                    created_json.get("id").and_then(Value::as_str).map(str::to_owned),
                )?
            };
        let status = deploy_compose(env, &api, &stack, 90).await?;
        env.eq("the private GitHub compose deploys", status.as_str(), "done");
        let seen = fake.seen();
        env.is("the job minted a token as it ran", seen.minted >= 1, || format!("seen: {seen:?}"));
        env.is("the clone carried the minted token", seen.authorized_clones >= 1, || {
            format!("seen: {seen:?}")
        });
        let running = env.container("ghdeploy-web").await?;
        env.is("its container runs", running.is_some(), || "no ghdeploy-web container".to_owned());
        // The job payload is read back through the deployments API: the
        // token must not be saved in it.
        let log = compose_log_text(&api, &stack).await?;
        env.is("the token is nowhere in the deploy log", !log.contains(FAKE_GITHUB_TOKEN), || {
            "the token leaked into the log".to_owned()
        });
        fake.stop().await;
        Ok(())
    })
}
