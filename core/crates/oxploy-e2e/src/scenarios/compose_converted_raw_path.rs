//! `converted-compose` finds the deployed file of a raw compose with a
//! `composePath` (P06.S21): after a randomized deploy it answers the
//!
//! `docker-compose.yml` the deploy wrote, suffixed names and all, not the
//! stored file.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    accepted, compose_converted, compose_json, deploy_compose, deployed_compose_file, project,
};
use crate::Failure;
use crate::env::Env;

/// The stored file.
const STORED: &str =
    "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n";

/// The scenario: deploy randomized, then compare the three files.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "converted-raw-path").await?;
        let stack = compose_json(
            env,
            &api,
            json!({
                "name": "convpath", "project_id": project, "compose_source_type": "raw",
                "compose_content": STORED, "compose_path": "sub/dir.yml",
            }),
        )
        .await?;
        let patched = api.patch(&format!("compose/{stack}"), json!({ "randomize": true })).await?;
        accepted("randomize", &patched)?;
        let status = deploy_compose(env, &api, &stack, 90).await?;
        env.eq("the randomized stack deploys", status.as_str(), "done");
        let on_disk = deployed_compose_file(env, "convpath");
        env.is("the deploy wrote docker-compose.yml", !on_disk.is_empty(), || {
            "no deployed file in the code directory".to_owned()
        });
        let converted = compose_converted(&api, &stack).await?;
        env.is("converted-compose answers the deployed file", converted == on_disk, || {
            format!("converted starts: {converted:.200}")
        });
        env.is(
            "it is not the stored file",
            converted != STORED && on_disk.contains("web-"),
            || "the deployed file carries no suffixed service name".to_owned(),
        );
        Ok(())
    })
}
