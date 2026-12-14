//! The log of a token, template or import deploy is written in the data
//! dir (P06.S24): each deployment's `log_path` is
//!
//! `<data dir>/deployments/compose-<id>/log`, where a manual deploy
//! writes it, and `GET /deployments/{id}/logs` answers from there.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{accepted, compose_json, deploy_compose, project};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::env::Env;

/// A sleeper stack's file.
const FILE: &str =
    "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n";

/// The newest deployment log path of a compose, from the deployments API.
async fn newest_log_path(api: &crate::api::ApiClient, id: &str) -> Result<String, Failure> {
    let deployments: Value = api.get(&format!("deployments/compose/{id}")).await?.decode()?;
    let rows = deployments.as_array().cloned().unwrap_or_default();
    Ok(rows
        .iter()
        .filter_map(|r| r.get("log_path"))
        .find_map(Value::as_str)
        .unwrap_or_default()
        .to_owned())
}

/// Check one compose's newest deployment log path and its logs answer.
async fn check_log_path(env: &mut Env, api: &crate::api::ApiClient, what: &str, id: &str) {
    let path = newest_log_path(api, id).await.unwrap_or_default();
    let suffix = format!("deployments/compose-{id}/log");
    env.is(&format!("{what} deployment log is in the data dir"), path.ends_with(&suffix), || {
        format!("log_path was {path:?}")
    });
    let on_disk = env.deployment_log(&format!("compose-{id}"));
    env.is(&format!("{what} deployment log is readable there"), !on_disk.is_empty(), || {
        "the log file is empty or missing".to_owned()
    });
}

/// The scenario: token, template, import, manual — one log home.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "deploy-log-path").await?;

        env.section("Manual deploy (the home the others must match)");
        let manual = compose_json(env, &api, json!({
            "name": "logmanual", "project_id": project, "compose_source_type": "raw", "compose_content": FILE,
        })).await?;
        let status = deploy_compose(env, &api, &manual, 60).await?;
        env.eq("the manual deploy ends", status.as_str(), "done");
        check_log_path(env, &api, "manual", &manual).await;

        env.section("Deploy by token");
        let token_stack = compose_json(env, &api, json!({
            "name": "logtoken", "project_id": project, "compose_source_type": "raw", "compose_content": FILE,
        })).await?;
        let token_response =
            api.post(&format!("compose/{token_stack}/refresh-token"), json!({})).await?;
        accepted("refresh token", &token_response)?;
        let token_json: Value = token_response.decode()?;
        let token = env.need(
            "refresh token",
            token_json.get("refreshToken").and_then(Value::as_str).map(str::to_owned),
        )?;
        let deployed = env.anonymous()?.post(&format!("compose-deploy/{token}"), json!({})).await?;
        env.is("the token deploy is accepted", matches!(deployed.code(), 200 | 202), || {
            deployed.problem()
        });
        let status = env.wait_deploy(DeploymentKind::Compose, &token_stack, 60).await?;
        env.eq("the token deploy ends", status.as_str(), "done");
        check_log_path(env, &api, "token", &token_stack).await;

        env.section("Deploy from a template");
        let templated = api
            .post(
                "compose/templates/deploy",
                json!({
                    "name": "logtemplate", "project_id": project, "compose_content": FILE,
                }),
            )
            .await?;
        env.is("the template deploy is accepted", matches!(templated.code(), 200 | 202), || {
            templated.problem()
        });
        let templated_json: Value = templated.decode()?;
        let template_id = env.need(
            "compose id",
            templated_json.get("composeId").and_then(Value::as_str).map(str::to_owned),
        )?;
        let status = env.wait_deploy(DeploymentKind::Compose, &template_id, 60).await?;
        env.eq("the template deploy ends", status.as_str(), "done");
        check_log_path(env, &api, "template", &template_id).await;

        env.section("Deploy by import");
        let imported = api
            .post(
                "compose/import",
                json!({
                    "name": "logimport", "project_id": project, "compose_content": FILE,
                }),
            )
            .await?;
        env.is("the import deploy is accepted", matches!(imported.code(), 200 | 202), || {
            imported.problem()
        });
        let imported_json: Value = imported.decode()?;
        let import_id = env.need(
            "compose id",
            imported_json
                .get("composeId")
                .or_else(|| imported_json.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        )?;
        let status = env.wait_deploy(DeploymentKind::Compose, &import_id, 60).await?;
        env.eq("the import deploy ends", status.as_str(), "done");
        check_log_path(env, &api, "import", &import_id).await;
        Ok(())
    })
}
