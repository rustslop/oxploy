//! The edge cache node (P21.S06, MSH-013).
//!
//! A whoami container stands in for the application on node B, published
//! on a host port the activator proxy dials. A cacheable static asset is
//! served from the edge cache while the origin is down.

use std::collections::HashMap;
use std::time::Duration;

use bollard::models::{ContainerCreateBody, HostConfig, PortBinding};
use bollard::query_parameters::{CreateContainerOptionsBuilder, StopContainerOptionsBuilder};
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
        let project = steps::project(env, &api, "edge-cache").await?;
        let origin_id = start_origin(env, "cached").await?;
        let app_id = env.need_id(
            "application id",
            api.create_application(&CreateApplication {
                name: "cached".to_owned(),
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
                &format!("/applications/{app_id}/scale-to-zero"),
                json!({
                    "enabled": true, "idle_timeout_secs": 600, "origin_port": 18080,
                    "edge_cache_enabled": true, "cache_max_bytes": 1048576,
                    "wake_timeout_secs": 10
                }),
            )
            .await?;
        env.eq("the edge cache is configured", &configured.code(), &200);

        env.section("A static asset is cached at the edge");
        let first = api.get(&format!("/activator/{app_id}/note.txt")).await?;
        env.is(
            "the origin answers the first request",
            first.code() == 200 && first.body.contains("Hostname:"),
            || first.problem(),
        );

        env.section("While the origin is down the cache serves");
        let docker_b = env.node(Node::B)?.clone();
        let stop_options = StopContainerOptionsBuilder::default().t(0).build();
        docker_b
            .stop_container(&origin_id, Some(stop_options))
            .await
            .map_err(|e| Failure::new(format!("the origin could not be stopped: {e}")))?;
        let cached = api.get(&format!("/activator/{app_id}/note.txt")).await?;
        env.is(
            "the cached asset is served with the origin down",
            cached.code() == 200 && cached.body.contains("Hostname:"),
            || cached.problem(),
        );
        let _ = body_of(&cached.body);
        let _ = Duration::from_secs(1);
        Ok(())
    })
}
