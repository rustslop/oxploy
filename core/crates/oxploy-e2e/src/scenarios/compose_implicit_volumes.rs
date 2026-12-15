//! The volumes a Coolify compose leaves implicit (P06.S11):
//! `uptime-kuma.yaml` mounts `uptime-kuma-data` with no top-level
//!
//! `volumes:`, and the deploy declares it so `docker compose up` creates
//! the volume instead of refusing the project.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{deployed_compose_file, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: deploy the file shape, read the written file, see the volume.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "implicit-volumes").await?;
        env.section("Deploy uptime-kuma.yaml as compose content");
        let file = "services:\n  uptime-kuma:\n    image: 'louislam/uptime-kuma:2'\n    environment:\n      - SERVICE_FQDN_UPTIMEKUMA_3001\n    volumes:\n      - 'uptime-kuma-data:/app/data'\n";
        let deployed = api
            .post(
                "compose/templates/deploy",
                json!({
                    "name": "kuma", "project_id": project, "compose_content": file,
                }),
            )
            .await?;
        env.is("the template deploy is accepted", matches!(deployed.code(), 200 | 202), || {
            deployed.problem()
        });
        let deployed_json: Value = deployed.decode()?;
        let id = env.need(
            "compose id",
            deployed_json.get("composeId").and_then(Value::as_str).map(str::to_owned),
        )?;
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &id, 150).await?;
        env.eq("uptime-kuma deploys with its undeclared volume mounted", status.as_str(), "done");
        let written = deployed_compose_file(env, "kuma");
        env.is(
            "the written file declares the volume at the top level",
            written.contains("\nvolumes:") && written.contains("uptime-kuma-data:"),
            || format!("written file starts: {written:.300}"),
        );
        let objects = env.objects_named("uptime-kuma-data").await?;
        env.is(
            "docker created the volume",
            objects.iter().any(|o| o.starts_with("volume ")),
            || format!("objects: {objects:?}"),
        );
        Ok(())
    })
}
