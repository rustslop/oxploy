//! Scale to zero (P21.S06, MSH-012).
//!
//! A whoami container stands in for the application on node B, published
//! on a host port the activator proxy dials. An idle app stops; the next
//! request through the activator proxy wakes it and succeeds.

use std::collections::HashMap;
use std::time::Duration;

use bollard::models::{ContainerCreateBody, HostConfig, PortBinding};
use bollard::query_parameters::CreateContainerOptionsBuilder;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::{CreateApplication, Source};
use crate::env::Env;
use crate::nodes::Node;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// Start the stand-in application container on node B, named as the
/// application is, publishing its port on 18080 of that host.
async fn start_origin(env: &Env, app_name: &str) -> Result<String, Failure> {
    let docker_b = env.node(Node::B)?.clone();
    crate::docker::ensure_image(&docker_b, WHOAMI).await?;
    let bindings: HashMap<String, Option<Vec<PortBinding>>> = HashMap::from([(
        "80/tcp".to_owned(),
        Some(vec![PortBinding {
            host_ip: Some("0.0.0.0".to_owned()),
            host_port: Some("18080".to_owned()),
        }]),
    )]);
    let config = ContainerCreateBody {
        image: Some(WHOAMI.to_owned()),
        host_config: Some(HostConfig { port_bindings: Some(bindings), ..HostConfig::default() }),
        ..ContainerCreateBody::default()
    };
    let options = CreateContainerOptionsBuilder::default().name(app_name).build();
    let created = docker_b
        .create_container(Some(options), config)
        .await
        .map_err(|e| Failure::new(format!("origin container could not be created: {e}")))?;
    docker_b
        .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
        .await
        .map_err(|e| Failure::new(format!("origin container could not start: {e}")))?;
    Ok(created.id)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let project = steps::project(env, &api, "scale-to-zero").await?;
        let _origin_id = start_origin(env, "sleepy").await?;
        let app_id = env.need_id(
            "application id",
            api.create_application(&CreateApplication {
                name: "sleepy".to_owned(),
                project_id: project.clone(),
                server_id: Some(server.id.clone()),
                source_type: Some(Source::Docker),
                docker_image: Some(WHOAMI.to_owned()),
                ..CreateApplication::default()
            })
            .await
            .map(|application| application.id),
        )?;

        let configured = api
            .put(
                &format!("applications/{app_id}/scale-to-zero"),
                json!({
                    "enabled": true, "idle_timeout_secs": 2, "max_waiting": 1,
                    "wake_timeout_secs": 20, "origin_port": 18080
                }),
            )
            .await?;
        env.eq("scale-to-zero is configured", &configured.code(), &200);

        // Diagnostics for the origin path: the saved server of the app,
        // and whether the runner itself can reach the published port.
        let saved = api.get(&format!("applications/{app_id}")).await?;
        let saved_server =
            body_of(&saved.body)["server_id"].as_str().unwrap_or_default().to_owned();
        env.is("the app is saved on node B", saved_server == server.id, || {
            format!("server_id is {saved_server:?}, node B is {}", server.id)
        });
        let direct = reqwest::get(format!("http://{}:18080/", server.address)).await;
        let direct_ok = direct.as_ref().is_ok_and(|resp| resp.status().is_success());
        env.is("the runner can reach the published origin port on node B", direct_ok, || {
            format!("direct GET to node B failed: {direct:?}")
        });

        env.section("The first request wakes and is answered");
        let first = api.get(&format!("activator/{app_id}/")).await?;
        env.is(
            "the first request through the activator is answered",
            first.code() == 200 && first.body.contains("Hostname:"),
            || first.problem(),
        );

        env.section("An idle app stops");
        let stopped = env
            .wait_for(30, Duration::from_secs(1), || async {
                match api
                    .post(&format!("applications/{app_id}/scale-to-zero/tick"), json!({}))
                    .await
                {
                    Ok(answer) => body_of(&answer.body)["stopped"] == Value::Bool(true),
                    Err(_) => false,
                }
            })
            .await;
        env.is("the idle tick stops the app", stopped, || "it never went idle".to_owned());

        env.section("The next request wakes it");
        let woken = api.get(&format!("activator/{app_id}/")).await?;
        env.is(
            "the request after sleep succeeds after the wake",
            woken.code() == 200 && woken.body.contains("Hostname:"),
            || woken.problem(),
        );

        env.section("An idle app stops again and a flood beyond the waiting cap gets 503");
        let stopped_again = env
            .wait_for(30, Duration::from_secs(1), || async {
                match api
                    .post(&format!("applications/{app_id}/scale-to-zero/tick"), json!({}))
                    .await
                {
                    Ok(answer) => body_of(&answer.body)["stopped"] == Value::Bool(true),
                    Err(_) => false,
                }
            })
            .await;
        env.is("the idle tick stops the app again", stopped_again, || {
            "it never went idle the second time".to_owned()
        });
        let flood = futures_util::future::join_all((0..16).map(|_| {
            let client = api.clone();
            let path = format!("activator/{app_id}/");
            async move { (client.get(&path).await, path) }
        }))
        .await;
        let mut clean_ok = 0_usize;
        let mut retryable = 0_usize;
        let mut bad: Vec<String> = Vec::new();
        for (answer, _) in flood {
            match answer {
                Ok(response) if response.code() == 200 && response.body.contains("Hostname:") => {
                    clean_ok += 1;
                }
                Ok(response)
                    if response.code() == 503
                        && response.body.contains("retryable")
                        && response.body.contains("retry shortly") =>
                {
                    retryable += 1;
                }
                Ok(response) => bad.push(response.problem()),
                Err(error) => bad.push(error.to_string()),
            }
        }
        env.is(
            "a flood beyond the waiting cap gets a retryable 503, not a hang",
            retryable >= 1,
            || format!("{retryable} retryable 503 answers; bad: {bad:?}"),
        );
        env.is(
            "the requests that were clean_ok or refused all answered cleanly",
            clean_ok >= 1 && bad.is_empty(),
            || format!("clean_ok {clean_ok}, retryable {retryable}, bad: {bad:?}"),
        );
        Ok(())
    })
}
