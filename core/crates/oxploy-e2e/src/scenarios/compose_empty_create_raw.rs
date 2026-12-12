//! A compose created empty deploys the file its editor writes (P06.S28):
//! created with a name alone it is `raw` from its first row, a deploy
//!
//! after the editor saved a file runs the stored file with no clone,
//! while a request naming a Git source keeps that source.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{accepted, compose_json, compose_log_text, deploy_compose, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: empty create, editor save, deploy.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "empty-create-raw").await?;
        let stack =
            compose_json(env, &api, json!({ "name": "emptyraw", "project_id": project })).await?;
        let compose: Value = api.get(&format!("compose/{stack}")).await?.decode()?;
        env.eq(
            "a name alone creates a raw compose",
            compose["compose_source_type"].as_str().unwrap_or_default(),
            "raw",
        );
        let saved = api.patch(&format!("compose/{stack}"), json!({
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        accepted("the editor save", &saved)?;
        let status = deploy_compose(env, &api, &stack, 60).await?;
        env.eq("the stored file deploys", status.as_str(), "done");
        let log = compose_log_text(&api, &stack).await?;
        env.is(
            "no clone was attempted",
            !log.to_lowercase().contains("git clone") && !log.contains("Cloning"),
            || format!("log starts: {log:.200}"),
        );
        let git_stack = compose_json(
            env,
            &api,
            json!({
                "name": "emptygit", "project_id": project, "compose_source_type": "github",
                "owner": "e2eowner", "repository": "secretrepo",
            }),
        )
        .await?;
        let compose: Value = api.get(&format!("compose/{git_stack}")).await?.decode()?;
        env.eq(
            "a named Git source is kept",
            compose["compose_source_type"].as_str().unwrap_or_default(),
            "github",
        );
        Ok(())
    })
}
