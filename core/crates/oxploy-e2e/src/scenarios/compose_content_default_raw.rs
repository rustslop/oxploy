//! A compose written in `POST /compose` with no source type deploys its
//! own file (P06.S23): no clone is attempted, while a request naming a
//!
//! Git source keeps that source.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{compose_json, compose_log_text, deploy_compose, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: defaulted raw deploys, named Git keeps its source.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "content-default-raw").await?;
        let stack = compose_json(env, &api, json!({
            "name": "defraw", "project_id": project,
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        let compose: Value = api.get(&format!("compose/{stack}")).await?.decode()?;
        env.eq(
            "no source type with content defaults to raw",
            compose["compose_source_type"].as_str().unwrap_or_default(),
            "raw",
        );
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
                "name": "defgit", "project_id": project, "compose_source_type": "github",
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
