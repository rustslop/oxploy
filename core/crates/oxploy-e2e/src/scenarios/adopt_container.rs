//! Adopting a running container (P05.S11, APP-021).
//!
//! A container found on the server becomes a managed application
//! copying its image, env, ports, mounts and labels, and a redeploy of
//! the adopted application keeps them and serves.

use std::collections::HashMap;

use bollard::models::{ContainerCreateBody, HostConfig, PortBinding};
use bollard::query_parameters::CreateContainerOptionsBuilder;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{WHOAMI, WHOAMI_ANSWERS, add_domain, deploy, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: start a container by hand, adopt it, redeploy it.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "adopt").await?;
        // Cloned, so the handle does not borrow `env` across its own checks.
        let docker = env
            .inner()
            .cloned()
            .ok_or_else(|| env.abort("the throwaway Docker daemon never answered"))?;
        crate::docker::ensure_image(&docker, WHOAMI).await.map_err(Failure::from)?;
        let container_name = format!("adoptme-{}", env.run_id());

        env.section("Start a container Oxploy does not manage");
        let config = ContainerCreateBody {
            image: Some(WHOAMI.to_owned()),
            env: Some(vec![
                "ADOPTED_MARKER=from-container".to_owned(),
                "OTHER_SETTING=1".to_owned(),
            ]),
            labels: Some(HashMap::from([("team".to_owned(), "adopters".to_owned())])),
            host_config: Some(HostConfig {
                port_bindings: Some(HashMap::from([(
                    "80/tcp".to_owned(),
                    Some(vec![PortBinding {
                        host_ip: Some("127.0.0.1".to_owned()),
                        host_port: Some("18080".to_owned()),
                    }]),
                )])),
                ..HostConfig::default()
            }),
            ..ContainerCreateBody::default()
        };
        let options = CreateContainerOptionsBuilder::default().name(&container_name).build();
        let created = docker
            .create_container(Some(options), config)
            .await
            .map_err(|e| Failure::new(format!("create the container to adopt: {e}")))?;
        docker
            .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
            .await
            .map_err(|e| Failure::new(format!("start the container to adopt: {e}")))?;

        env.section("Adopt it as a managed application");
        let adopted = api.post("applications/adopt", json!({ "container_id": container_name, "project_id": project, "name": "adoptedapp" })).await?;
        env.is("the container is adopted", (200..300).contains(&adopted.code()), || {
            adopted.problem()
        });
        let body: Value = adopted.decode().unwrap_or_default();
        let counts = body.get("adopted");
        env.is(
            "its published port was copied",
            counts.and_then(|c| c.get("ports")).and_then(Value::as_u64) == Some(1),
            || format!("adopted: {body}"),
        );
        env.is(
            "its label was copied",
            counts.and_then(|c| c.get("labels")).and_then(Value::as_u64).is_some_and(|n| n >= 1),
            || format!("adopted: {body}"),
        );
        let app_id = body
            .get("application")
            .and_then(|a| a.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(app_id) = app_id else {
            return Err(Failure::new(format!("adopt answered without an application: {body}")));
        };
        let environment = api.environment(&app_id).await.unwrap_or_default();
        env.is(
            "its environment was copied",
            environment.env.contains("ADOPTED_MARKER=from-container"),
            || format!("environment: {}", environment.env),
        );

        env.section("Redeploy the adopted application");
        // The hand-started container still holds its published port; the
        // managed service takes the port over when it deploys.
        docker
            .remove_container(
                &created.id,
                Some(
                    bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                        .force(true)
                        .build(),
                ),
            )
            .await
            .map_err(|e| Failure::new(format!("remove the adopted container: {e}")))?;
        let app = super::steps::App { id: app_id, name: "adoptedapp".to_owned() };
        add_domain(&api, &app, &app.host()).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the adopted application deploys", status.as_str(), "done");
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.is(
            "what answers is the adopted container's image",
            answer.body.contains(WHOAMI_ANSWERS),
            || format!("answer: {}", answer.body),
        );
        let environment = api.environment(&app.id).await.unwrap_or_default();
        env.is(
            "its environment survived the redeploy",
            environment.env.contains("ADOPTED_MARKER=from-container"),
            || format!("environment: {}", environment.env),
        );
        Ok(())
    })
}
