//! A private GitHub application read with its App token (P05.S18,
//! SRC-011): the patch editor and preset detection clone it through
//! the account's installation, and without an account they cannot.

use futures_util::future::BoxFuture;

use super::steps::{github_account, github_app, project};
use crate::Failure;
use crate::env::Env;
use crate::git::DOCKERFILE_REPO;

/// The scenario: ensure-repo and detect-preset through the App token.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let fake =
            env.fake_github().ok_or_else(|| env.abort("the fake GitHub never started"))?.clone();
        let repo = env.need("the dockerfile sample repository", env.git_repo(DOCKERFILE_REPO))?;
        fake.add_repository("acme", "api", &repo);
        fake.require_clone_auth("acme", "api");
        let github_id = github_account(env, &api, "patch-provider", "1001").await?;
        let project = project(env, &api, "patchrepo").await?;
        let app =
            github_app(&api, &project, "patchghapp", "dockerfile", "acme", "api", Some(&github_id))
                .await?;

        env.section("Ensure the patch repo through the App token");
        let ensured = api
            .post(&format!("applications/{}/patches/ensure-repo", app.id), serde_json::json!({}))
            .await?;
        env.is("ensure-repo answers 200", ensured.code() == 200, || ensured.problem());
        let listed =
            api.get(&format!("applications/{}/patches/repo-directories?path=", app.id)).await?;
        env.is(
            "its listing shows the repository's files",
            listed.code() == 200 && listed.body.contains("index.html"),
            || listed.problem(),
        );
        let preset = api
            .post(&format!("applications/{}/detect-preset", app.id), serde_json::json!({}))
            .await?;
        env.is(
            "detect-preset answers 200 with the preset",
            preset.code() == 200 && preset.body.contains("dockerfile"),
            || preset.problem(),
        );
        env.is(
            "the clone carried the installation token",
            fake.clone_auths().iter().any(|auth| auth.contains("fake-inst-1001")),
            || format!("clone auths: {:?}", fake.clone_auths()),
        );

        env.section("Without an App account the private repository stays shut");
        let bare =
            github_app(&api, &project, "patchbare", "dockerfile", "acme", "api", None).await?;
        let refused = api
            .post(&format!("applications/{}/patches/ensure-repo", bare.id), serde_json::json!({}))
            .await?;
        env.is("ensure-repo without an account is refused", refused.code() != 200, || {
            format!("answered {}", refused.code())
        });
        Ok(())
    })
}
