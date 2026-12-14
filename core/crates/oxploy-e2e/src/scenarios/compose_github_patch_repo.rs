//! Clone a GitHub compose with its App token (P06.S14): `ensure-repo` on
//! a compose bound to a GitHub App installed on a private repository
//!
//! lists the repository's files, cloned with an installation token
//! minted for the clone. The GitHub here is the harness's fake: its API
//! mints the token and its clone answers only with it.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{fake_github, github_app_account, project};
use crate::Failure;
use crate::env::Env;

/// Owner and repository the fake GitHub holds.
const OWNER: &str = "e2eowner";
const REPO: &str = "secretrepo";

/// The scenario: account, compose, ensure-repo, list its files.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "github-patch").await?;
        let file =
            "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n";
        let fake =
            fake_github(env, &[("docker-compose.yml", file), ("README.md", "private\n")]).await?;
        let github_id = github_app_account(env, &api, &fake.url()).await?;
        let stack = {
            let body = json!({
                "name": "ghpatch", "project_id": project, "compose_source_type": "github",
                "owner": OWNER, "repository": REPO, "github_id": github_id,
            });
            let created = api.post("compose", body).await?;
            env.is("the GitHub compose is made", matches!(created.code(), 200 | 201), || {
                created.problem()
            });
            let created_json: Value = created.decode()?;
            env.need(
                "compose id",
                created_json.get("id").and_then(Value::as_str).map(str::to_owned),
            )?
        };

        env.section("Ensure the patch repository");
        let ensured = api.post(&format!("compose/{stack}/patches/ensure-repo"), json!({})).await?;
        env.eq("ensure-repo answers 200", &ensured.code(), &200);
        let ensured_json: Value = ensured.decode()?;
        env.is("it cloned the repository", ensured_json["ok"].as_bool() == Some(true), || {
            format!("answer was {ensured_json}")
        });
        env.eq("on its branch", ensured_json["branch"].as_str().unwrap_or_default(), "main");
        let seen = fake.seen();
        env.is("a token was minted for the clone", seen.minted >= 1, || format!("seen: {seen:?}"));
        env.is("the clone carried the minted token", seen.authorized_clones >= 1, || {
            format!("seen: {seen:?}")
        });
        let listing: Value =
            api.get(&format!("compose/{stack}/patches/repo-directories?path=/")).await?.decode()?;
        let names: Vec<String> =
            listing.get("entries").and_then(Value::as_array).map_or_default(|rows| {
                rows.iter()
                    .filter_map(|r| r.get("name").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            });
        env.is(
            "the listing shows the repository's files",
            names.contains(&"docker-compose.yml".to_owned())
                && names.contains(&"README.md".to_owned()),
            || format!("entries: {names:?}"),
        );
        fake.stop().await;
        Ok(())
    })
}
