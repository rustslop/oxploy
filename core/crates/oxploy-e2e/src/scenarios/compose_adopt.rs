//! Adopting a compose project already on a server (P06.S07): a project
//! Docker holds under its labels is discovered, adopted — its relative
//!
//! bind mount named in `skipped` (CMP-031) — and a deploy of the adopted
//! compose replaces its containers under the same project name.

use std::collections::HashMap;
use std::time::Duration;

use bollard::models::ContainerCreateBody;
use bollard::query_parameters::CreateContainerOptionsBuilder;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{accepted, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: discover, adopt, deploy under the same name.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "compose-adopt").await?;
        env.section("A project Docker already holds");
        // The project lives on this host, where the product's local server
        // reads the file Docker recorded, as it does for any local project.
        let dir = env.work_dir().join("external/adoptme");
        std::fs::create_dir_all(dir.join("html"))?;
        let file = dir.join("docker-compose.yml");
        let content = "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n    volumes:\n      - ./html:/var/www/html\n";
        std::fs::write(&file, content)?;
        let mut labels = HashMap::new();
        labels.insert("com.docker.compose.project".to_owned(), "adoptme".to_owned());
        labels.insert("com.docker.compose.service".to_owned(), "web".to_owned());
        labels
            .insert("com.docker.compose.project.working_dir".to_owned(), dir.display().to_string());
        labels.insert(
            "com.docker.compose.project.config_files".to_owned(),
            file.display().to_string(),
        );
        let docker = env.inner().ok_or_else(|| Failure::new("no inner daemon"))?.clone();
        crate::docker::ensure_image(&docker, "busybox:1.37")
            .await
            .map_err(|e| Failure::new(format!("pull busybox for the external container: {e}")))?;
        let created = docker
            .create_container(
                Some(CreateContainerOptionsBuilder::default().name("adoptme-web-1").build()),
                ContainerCreateBody {
                    image: Some("busybox:1.37".to_owned()),
                    cmd: Some(vec!["sleep".to_owned(), "100000".to_owned()]),
                    labels: Some(labels),
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| Failure::new(format!("create the external container: {e}")))?;
        docker
            .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
            .await
            .map_err(|e| Failure::new(format!("start the external container: {e}")))?;
        let running = env
            .wait_for(20, Duration::from_secs(2), || async {
                env.container("adoptme-web-1").await.is_ok_and(|found| found.is_some())
            })
            .await;
        env.is("the external container runs", running, || "adoptme-web-1 never ran".to_owned());

        env.section("Discover and adopt");
        let discovered: Value = api.get("compose/discover").await?.decode()?;
        let found = discovered
            .get("projects")
            .and_then(Value::as_array)
            .and_then(|rows| rows.iter().find(|row| row["name"] == json!("adoptme")))
            .cloned()
            .unwrap_or(Value::Null);
        env.is(
            "discover lists the project",
            found["kind"] == json!("docker-compose")
                && found["services"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|v| v == &json!("web"))),
            || format!("discover was {discovered}"),
        );
        let adopted = api
            .post("compose/adopt", json!({ "project_name": "adoptme", "project_id": project }))
            .await?;
        env.eq("the project is adopted", &adopted.code(), &200);
        let adopted_json: Value = adopted.decode()?;
        let id = env.need(
            "adopted compose id",
            adopted_json
                .get("compose")
                .and_then(|c| c.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        )?;
        let skipped_text =
            adopted_json.pointer("/adopted/skipped").and_then(Value::as_array).map_or_default(
                |rows| rows.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
            );
        env.is(
            "skipped names the relative bind mount with both directories",
            skipped_text.contains("./html")
                && skipped_text.contains(&dir.display().to_string())
                && skipped_text.contains("code/./html"),
            || format!("skipped was {skipped_text:?}"),
        );

        env.section("Deploy the adopted compose");
        // The lookalike container was made by hand, without the config
        // labels Compose itself writes, so Compose cannot recreate it in
        // place (name conflict). Remove it as a compose stop would, then
        // the deploy must recreate the service under the same project name.
        let manual_id = created.id.clone();
        docker
            .remove_container(
                &manual_id,
                Some(
                    bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                        .force(true)
                        .build(),
                ),
            )
            .await
            .map_err(|e| Failure::new(format!("remove the external container: {e}")))?;
        let response = api.deploy_compose(&id).await?;
        accepted("adopted deploy", &response)?;
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &id, 90).await?;
        let deploy_log = super::steps::compose_log_text(&api, &id).await.unwrap_or_default();
        env.is("the adopted compose deploys", status == "done", || {
            format!("status {status}; log: {deploy_log:.600}")
        });
        let replacement = env.container("adoptme-web-1").await?;
        env.is(
            "a fresh container runs under the same project name",
            replacement.is_some() && replacement.as_deref() != Some(manual_id.as_str()),
            || format!("adoptme-web-1 is {replacement:?}, manual was {manual_id}"),
        );
        Ok(())
    })
}
