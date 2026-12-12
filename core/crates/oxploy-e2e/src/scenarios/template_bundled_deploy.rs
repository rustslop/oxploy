//! A template deployed from the file Oxploy holds (P06.S16): a bundled
//! template deploys as a `raw` compose, its log names no clone, and its
//!
//! containers run from the stored file.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{compose_log_text, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: deploy a bundled template, check its source and log.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "template-bundled").await?;
        let deployed = api.post("compose/templates/deploy", json!({
            "name": "bundledsvc", "project_id": project, "template_id": "dozzle", "format": "magic-compose",
        })).await?;
        env.is("the template deploy is accepted", matches!(deployed.code(), 200 | 202), || {
            deployed.problem()
        });
        let deployed_json: Value = deployed.decode()?;
        let id = env.need(
            "compose id",
            deployed_json.get("composeId").and_then(Value::as_str).map(str::to_owned),
        )?;
        let compose: Value = api.get(&format!("compose/{id}")).await?.decode()?;
        env.eq(
            "the compose is raw: it deploys the file Oxploy holds",
            compose["compose_source_type"].as_str().unwrap_or_default(),
            "raw",
        );
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &id, 120).await?;
        env.eq("the bundled template deploys", status.as_str(), "done");
        let log = compose_log_text(&api, &id).await?;
        env.is(
            "the deploy log names no clone",
            !log.to_lowercase().contains("git clone") && !log.contains("Cloning"),
            || format!("log starts: {log:.200}"),
        );
        let running = env.container("bundledsvc-dozzle").await?;
        env.is("its container runs from the stored file", running.is_some(), || {
            "no bundledsvc-dozzle container".to_owned()
        });
        Ok(())
    })
}
