//! AI suggestions over the one catalog (P06.S12): with no network to the
//! registry, a prompt names a bundled template with its format, and
//!
//! deploying the suggestion deploys that template.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::env::Env;

/// The scenario: suggest offline, deploy the suggestion.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "ai-suggest").await?;
        env.section("Suggest with no registry");
        let answer = api.post("compose/ai/suggest", json!({ "prompt": "dozzle" })).await?;
        env.eq("suggest answers", &answer.code(), &200);
        let body: Value = answer.decode()?;
        let suggestions =
            body.get("suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
        let dozzle = suggestions
            .iter()
            .find(|s| s["templateId"] == json!("dozzle"))
            .cloned()
            .unwrap_or(Value::Null);
        env.is("a bundled template is suggested", dozzle["templateId"] == json!("dozzle"), || {
            format!("suggestions were {suggestions:?}")
        });
        env.eq(
            "its format is magic-compose",
            dozzle["format"].as_str().unwrap_or_default(),
            "magic-compose",
        );

        env.section("Deploy the suggestion");
        let deployed = api.post("compose/ai/deploy", json!({
            "template_id": dozzle["templateId"], "format": dozzle["format"], "name": "aisvc", "project_id": project,
        })).await?;
        env.is("the AI deploy is accepted", matches!(deployed.code(), 200 | 202), || {
            deployed.problem()
        });
        let deployed_json: Value = deployed.decode()?;
        let id = env.need(
            "compose id",
            deployed_json.get("composeId").and_then(Value::as_str).map(str::to_owned),
        )?;
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &id, 120).await?;
        env.eq("the suggested template deploys", status.as_str(), "done");
        let running = env.container("aisvc-dozzle").await?;
        env.is("its container runs", running.is_some(), || "no aisvc-dozzle container".to_owned());
        Ok(())
    })
}
