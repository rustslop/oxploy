//! Registry credentials on a Swarm service updated through the API
//! (DCK-022, P11.S17).
//!
//! A Swarm runs on node B (manager) and node C (worker), paused while
//! the service starts. A service with a private image runs on node B,
//! which holds the image and node C does not. The registry credentials are
//! attached to node B as a server, the service's secret is rotated through
//! the API — the rotation's service updates carry the credentials, as a
//! deploy's pull does — and node B is then drained through the API. The
//! task lands on node C, which must pull the private image with the
//! credentials the rotation stored, or it cannot run there at all.

use std::time::Duration;

use base64::Engine as _;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::Id;
use crate::env::Env;
use crate::nodes::Node;

const REGISTRY_USER: &str = "p11duserzz";
const REGISTRY_PASS: &str = "p11d-secret-value";
const HTPASSWD_LINE: &str =
    "p11duserzz:$2b$12$8GjU9B1Nr9shDZgfLH4K/.13lpVA.8sONveyeImXeFSfFGcuHiiPm";
const SERVICE: &str = "p11d-auth-svc";
const SECRET: &str = "p11d-auth-secret";

/// The node id of the service's running task, as the API's tasks answer.
async fn running_task_node(api: &crate::api::ApiClient, server_id: &str) -> Option<String> {
    let answer =
        api.get(&format!("swarm/services/{SERVICE}/tasks?server_id={server_id}")).await.ok()?;
    let body: Value = answer.decode().ok()?;
    body["data"].as_array().and_then(|tasks| {
        tasks
            .iter()
            .find(|task| task["state"] == json!("running"))
            .and_then(|task| task["node_id"].as_str().map(str::to_owned))
    })
}

/// The scenario: rotation stores the credentials, the drain proves them.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_a = env.node(Node::A)?.clone();
        let node_b = env.node(Node::B)?.clone();
        let node_c = env.node(Node::C)?.clone();
        let q = format!("server_id={}", server.id);

        env.section("A private image, held by node B alone");
        let (registry_addr, volume) = env.start_auth_registry_on_network(HTPASSWD_LINE).await?;
        crate::docker::ensure_image(&node_a, WHOAMI).await?;
        let image = format!("{registry_addr}/privwho:latest");
        crate::docker::tag_and_push(
            &node_a,
            WHOAMI,
            &image,
            &registry_addr,
            REGISTRY_USER,
            REGISTRY_PASS,
        )
        .await?;
        crate::docker::pull_with_auth(
            &node_b,
            &image,
            &registry_addr,
            REGISTRY_USER,
            REGISTRY_PASS,
        )
        .await?;
        let on_c = crate::docker::image_present(&node_c, &image).await?;
        env.is("node C does not hold the private image", !on_c, || {
            String::from("node C already holds it, so a moved task proves no pull")
        });

        env.section("A Swarm of node B and node C");
        crate::docker::init_swarm(&node_b, server.address).await?;
        let manager_id = crate::docker::swarm_node_id(&node_b).await?;
        let token = crate::docker::swarm_join_token(&node_b, false).await?;
        crate::docker::join_swarm(&node_c, &format!("{}:2377", server.address), &token).await?;
        let joined = env
            .wait_for(20, Duration::from_secs(2), || async {
                crate::docker::swarm_node_count(&node_b).await.is_ok_and(|count| count == 2)
            })
            .await;
        env.is("node C joined as the second node", joined, || {
            String::from("node B never saw two nodes")
        });
        let worker_id = crate::docker::swarm_node_id(&node_c).await?;
        // Node C is paused until the rotation has stored the credentials:
        // a placement constraint pinning the service to node B would keep
        // it there through the drain, so availability does the pinning.
        let paused = api
            .post(
                &format!("cluster/nodes?{q}"),
                json!({"node_id": worker_id, "availability": "pause"}),
            )
            .await?;
        env.eq("pausing node C answers 200", &paused.code(), &200);
        let paused: Value = paused.decode()?;
        env.eq("node C is paused", &paused["availability"], &json!("pause"));

        env.section("The secret, and the service on node B");
        let made = api
            .post(
                &format!("swarm/secrets?{q}"),
                json!({
                    "name": SECRET,
                    "data": base64::engine::general_purpose::STANDARD.encode("v1"),
                }),
            )
            .await?;
        env.eq("creating the secret answers 200", &made.code(), &200);
        let made: Value = made.decode()?;
        let secret_id = made["id"].as_str().unwrap_or_default().to_owned();
        crate::docker::create_stack_service(
            &node_b,
            SERVICE,
            &image,
            &crate::docker::StackServiceSpec {
                secret: Some((&secret_id, SECRET)),
                ..Default::default()
            },
        )
        .await?;
        let mut placed_on_b = false;
        for _ in 0..30 {
            if running_task_node(&api, &server.id).await.as_deref() == Some(manager_id.as_str()) {
                placed_on_b = true;
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        env.is("the service's task runs on node B", placed_on_b, || {
            String::from("no running task on node B within a minute")
        });

        env.section("The credentials, attached to node B");
        // A project first, so the organization it sits in can be named.
        let _project = steps::project(env, &api, "swarm-auth").await?;
        let organization = steps::organization_of(&api).await?;
        let registry = api
            .post(
                "registry",
                json!({
                    "registry_name": "p11d-auth",
                    "username": REGISTRY_USER,
                    "password": REGISTRY_PASS,
                    "registry_url": format!("http://{registry_addr}"),
                    "registry_type": "self-hosted",
                    "organization_id": organization,
                }),
            )
            .await?;
        env.is("the registry is created", registry.code() == 200, || {
            format!("status {}: {}", registry.code(), registry.problem())
        });
        let registry: Id = registry.decode()?;
        let attached = api
            .put(
                &format!("servers/{}/registries", server.id),
                json!({"registry_ids": [registry.id]}),
            )
            .await?;
        env.eq("attaching it to node B answers 200", &attached.code(), &200);

        env.section("Rotating the secret, then draining node B");
        let rotated = api
            .post(
                &format!("swarm/secrets/{secret_id}/rotate?{q}"),
                json!({"data": base64::engine::general_purpose::STANDARD.encode("v2")}),
            )
            .await?;
        env.eq("rotating the secret answers 200", &rotated.code(), &200);
        let rotated: Value = rotated.decode()?;
        env.is(
            "the rotation moved the service",
            rotated["services"]
                .as_array()
                .is_some_and(|names| names.iter().any(|name| name == &json!(SERVICE))),
            || format!("the rotation answered {rotated}"),
        );
        // Node C can take tasks again, now that the rotation has stored
        // the registry credentials on the service.
        let resumed = api
            .post(
                &format!("cluster/nodes?{q}"),
                json!({"node_id": worker_id, "availability": "active"}),
            )
            .await?;
        env.eq("reactivating node C answers 200", &resumed.code(), &200);
        let resumed: Value = resumed.decode()?;
        env.eq("node C is active", &resumed["availability"], &json!("active"));
        let drained = api
            .post(
                &format!("cluster/nodes?{q}"),
                json!({"node_id": manager_id, "availability": "drain"}),
            )
            .await?;
        env.eq("draining node B answers 200", &drained.code(), &200);
        let drained: Value = drained.decode()?;
        env.eq("node B is drained", &drained["availability"], &json!("drain"));

        env.section("The task runs on node C, which had to pull privately");
        let mut on_c_node = false;
        for _ in 0..45 {
            if running_task_node(&api, &server.id).await.as_deref() == Some(worker_id.as_str()) {
                on_c_node = true;
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        env.is("the task now runs on node C", on_c_node, || {
            String::from("no running task on node C within ninety seconds of the drain")
        });
        let pulled = crate::docker::image_present(&node_c, &image).await?;
        env.is("node C pulled the private image", pulled, || {
            String::from("node C runs the task without holding the image")
        });
        let _ = crate::docker::remove_volume(env.host_docker()?, &volume).await;
        Ok(())
    })
}
