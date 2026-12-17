//! Swarm secrets, configs, stacks, services, tasks and node update on a
//! disposable node B (DCK-019, DCK-020, P11.S13).
//!
//! Node B's own daemon gets a Swarm started on it by the harness, as the
//! two-node smoke scenario does, and everything after that goes through the
//! panel's routes with `server_id` naming node B: a secret and a config are
//! made (their data never comes back), a service taking both is put on the
//! node by the harness, rotations move that service onto new data under the
//! same names, and the stack those objects belong to is listed, inspected
//! and removed through the API.

use std::time::Duration;

use base64::Engine as _;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;
use crate::nodes::Node;

use reqwest::Method;

const STACK: &str = "p11dstack";
const SERVICE: &str = "p11d-svc";
const SECRET: &str = "p11d-secret";
const CONFIG: &str = "p11d-config";

fn b64(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text)
}

/// The id of the named secret or config in a list answer, where it is there.
fn object_id(list: &Value, name: &str) -> Option<String> {
    list["data"]
        .as_array()?
        .iter()
        .find(|object| object["name"] == json!(name))
        .and_then(|object| object["id"].as_str().map(str::to_owned))
}

/// The scenario: secrets and configs created, rotated and removed, a stack
/// listed and removed, its service's tasks read, and its node updated.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        let q = format!("server_id={}", server.id);

        env.section("A Swarm on node B");
        crate::docker::init_swarm(&node_b, server.address).await?;
        let active = env
            .wait_for(15, Duration::from_secs(2), || async {
                crate::docker::swarm_state(&node_b).await.is_ok_and(|state| state == "active")
            })
            .await;
        env.is("node B's Swarm is active", active, || String::from("it never became active"));
        let node_id = crate::docker::swarm_node_id(&node_b).await?;

        env.section("A secret and a config, made through the API");
        let secret_data = b64("p11d-secret-v1-value");
        let made = api
            .post(
                &format!("swarm/secrets?{q}"),
                json!({
                    "name": SECRET,
                    "data": secret_data,
                    "labels": {"com.docker.stack.namespace": STACK},
                }),
            )
            .await?;
        env.eq("creating the secret answers 200", &made.code(), &200);
        let secret: Value = made.decode()?;
        let secret_id = env.need("the secret's id", secret["id"].as_str().map(str::to_owned))?;
        env.is("the secret's data is not in the answer", !made.body.contains(&secret_data), || {
            format!("the answer carried the data: {}", made.body)
        });
        let made = api
            .post(
                &format!("swarm/configs?{q}"),
                json!({
                    "name": CONFIG,
                    "data": b64("p11d-config-v1"),
                    "labels": {"com.docker.stack.namespace": STACK},
                }),
            )
            .await?;
        env.eq("creating the config answers 200", &made.code(), &200);
        let config: Value = made.decode()?;
        let config_id = env.need("the config's id", config["id"].as_str().map(str::to_owned))?;

        let labelled = api
            .patch(
                &format!("swarm/secrets/{secret_id}?{q}"),
                json!({"labels": {"com.docker.stack.namespace": STACK, "p11d": "one"}}),
            )
            .await?;
        env.eq("labelling the secret answers 200", &labelled.code(), &200);
        let labelled: Value = labelled.decode()?;
        env.eq("the new label is on the secret", &labelled["labels"]["p11d"], &json!("one"));

        env.section("A service taking both, put on node B by the harness");
        crate::docker::create_stack_service(
            &node_b,
            SERVICE,
            "busybox:stable",
            &crate::docker::StackServiceSpec {
                secret: Some((&secret_id, SECRET)),
                config: Some((&config_id, CONFIG)),
                stack: Some(STACK),
                args: &["sleep", "300"],
                ..Default::default()
            },
        )
        .await?;
        let running = env
            .wait_for(30, Duration::from_secs(2), || async {
                crate::docker::service(&node_b, SERVICE)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|service| service.replicas() == "1/1")
            })
            .await;
        env.is("the service's task runs on node B", running, || {
            String::from("no 1/1 task within a minute")
        });

        env.section("Stacks, services and tasks through the API");
        let stacks = api.get(&format!("swarm/stacks?{q}")).await?;
        env.eq("listing the stacks answers 200", &stacks.code(), &200);
        let stacks: Value = stacks.decode()?;
        let stack = stacks["data"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["name"] == json!(STACK)));
        env.is(
            "the stack is listed with one service, one secret and one config",
            stack.is_some_and(|item| {
                item["services"] == json!(1)
                    && item["secrets"] == json!(1)
                    && item["configs"] == json!(1)
            }),
            || format!("the stacks answered {stacks}"),
        );
        let inspected = api.get(&format!("swarm/stacks/{STACK}?{q}")).await?;
        env.eq("inspecting the stack answers 200", &inspected.code(), &200);
        let missing = api.get(&format!("swarm/stacks/p11d-nope?{q}")).await?;
        env.eq("an unknown stack is a 404", &missing.code(), &404);

        let service = api.get(&format!("swarm/services/{SERVICE}?{q}")).await?;
        env.eq("inspecting the service answers 200", &service.code(), &200);
        let service: Value = service.decode()?;
        env.eq("the service is the harness's busybox one", &service["name"], &json!(SERVICE));
        let tasks = api.get(&format!("swarm/services/{SERVICE}/tasks?{q}")).await?;
        env.eq("listing the service's tasks answers 200", &tasks.code(), &200);
        let tasks: Value = tasks.decode()?;
        let task_id = env.need(
            "the running task's id",
            tasks["data"]
                .as_array()
                .and_then(|items| items.first())
                .and_then(|task| task["id"].as_str().map(str::to_owned)),
        )?;
        env.is(
            "the task is running on node B",
            tasks["data"][0]["state"] == json!("running")
                && tasks["data"][0]["node_id"] == json!(node_id),
            || format!("the tasks answered {tasks}"),
        );
        let filtered = api.get(&format!("swarm/tasks?{q}&service={SERVICE}")).await?;
        env.eq("listing tasks by service answers 200", &filtered.code(), &200);
        let one = api.get(&format!("swarm/tasks/{task_id}?{q}")).await?;
        env.eq("inspecting the task answers 200", &one.code(), &200);
        let one: Value = one.decode()?;
        env.eq("the inspected task is the same one", &one["id"], &json!(task_id));

        env.section("Removals need a confirm, and in-use objects refuse");
        let refusal = api.delete(&format!("swarm/secrets/{secret_id}?{q}")).await?;
        env.eq("removing the secret without confirm is a 422", &refusal.code(), &422);
        let refusal = api.delete(&format!("swarm/secrets/{secret_id}?{q}&confirm=true")).await?;
        env.eq("removing a secret a service takes is a 409", &refusal.code(), &409);
        env.is("the 409 names the service", refusal.body.contains(SERVICE), || {
            format!("it answered {}", refusal.body)
        });

        env.section("Rotating the secret and the config moves the service");
        let rotated = api
            .post(
                &format!("swarm/secrets/{secret_id}/rotate?{q}"),
                json!({"data": b64("p11d-secret-v2-value")}),
            )
            .await?;
        env.eq("rotating the secret answers 200", &rotated.code(), &200);
        let rotated: Value = rotated.decode()?;
        let new_secret_id =
            env.need("the rotated secret's new id", rotated["new_id"].as_str().map(str::to_owned))?;
        env.is(
            "the rotation moved the service and changed the id",
            new_secret_id != secret_id
                && rotated["services"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name == &json!(SERVICE))),
            || format!("the rotation answered {rotated}"),
        );
        let running = env
            .wait_for(30, Duration::from_secs(2), || async {
                crate::docker::service(&node_b, SERVICE)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|service| service.replicas() == "1/1")
            })
            .await;
        env.is("the service runs again after the rotation", running, || {
            String::from("no 1/1 task within a minute of rotating")
        });
        let listed = api.get(&format!("swarm/secrets?{q}")).await?;
        let listed: Value = listed.decode()?;
        env.is(
            "neither the old secret nor its temporary one is listed",
            object_id(&listed, SECRET).as_deref() == Some(new_secret_id.as_str())
                && object_id(&listed, &format!("{SECRET}-tmp")).is_none(),
            || format!("the secrets answered {listed}"),
        );

        let rotated = api
            .post(
                &format!("swarm/configs/{config_id}/rotate?{q}"),
                json!({"data": b64("p11d-config-v2")}),
            )
            .await?;
        env.eq("rotating the config answers 200", &rotated.code(), &200);
        let rotated: Value = rotated.decode()?;
        let new_config_id =
            env.need("the rotated config's new id", rotated["new_id"].as_str().map(str::to_owned))?;
        env.is(
            "the config rotation moved the service and changed the id",
            new_config_id != config_id && rotated["old_id"] == json!(config_id),
            || format!("the rotation answered {rotated}"),
        );
        let running = env
            .wait_for(30, Duration::from_secs(2), || async {
                crate::docker::service(&node_b, SERVICE)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|service| service.replicas() == "1/1")
            })
            .await;
        env.is("the service runs again after the config rotation", running, || {
            String::from("no 1/1 task within a minute of rotating the config")
        });

        env.section("Rotating a secret nothing uses");
        let made = api
            .post(&format!("swarm/secrets?{q}"), json!({"name": "p11d-unused", "data": b64("x")}))
            .await?;
        env.eq("making an unused secret answers 200", &made.code(), &200);
        let made: Value = made.decode()?;
        let unused_id = made["id"].as_str().unwrap_or_default().to_owned();
        let rotated = api
            .post(&format!("swarm/secrets/{unused_id}/rotate?{q}"), json!({"data": b64("y")}))
            .await?;
        env.eq("rotating it answers 200", &rotated.code(), &200);
        let rotated: Value = rotated.decode()?;
        env.is(
            "no service was moved and the id changed",
            rotated["services"] == json!([])
                && rotated["new_id"].as_str().is_some_and(|id| id != unused_id),
            || format!("the rotation answered {rotated}"),
        );
        let unused_new = rotated["new_id"].as_str().unwrap_or_default().to_owned();
        let removed = api.delete(&format!("swarm/secrets/{unused_new}?{q}&confirm=true")).await?;
        env.eq("removing the unused secret answers 200", &removed.code(), &200);
        let gone = api.get(&format!("swarm/secrets/{unused_new}?{q}")).await?;
        env.eq("the removed secret is a 404", &gone.code(), &404);

        env.section("The node, updated through the API");
        let updated = api
            .post(
                &format!("cluster/nodes?{q}"),
                json!({"node_id": node_id, "label_add": {"p11d": "yes"}}),
            )
            .await?;
        env.eq("labelling the node answers 200", &updated.code(), &200);
        let updated: Value = updated.decode()?;
        env.eq("the label is on the node", &updated["labels"]["p11d"], &json!("yes"));
        let updated = api
            .post(
                &format!("cluster/nodes?{q}"),
                json!({"node_id": node_id, "availability": "pause"}),
            )
            .await?;
        env.eq("pausing the node answers 200", &updated.code(), &200);
        let updated: Value = updated.decode()?;
        env.eq("the node is paused", &updated["availability"], &json!("pause"));
        let updated = api
            .post(
                &format!("cluster/nodes?{q}"),
                json!({"node_id": node_id, "availability": "active", "label_rm": ["p11d"]}),
            )
            .await?;
        env.eq("reactivating the node answers 200", &updated.code(), &200);
        let updated: Value = updated.decode()?;
        env.is(
            "the node is active again and the label is gone",
            updated["availability"] == json!("active") && updated["labels"].get("p11d").is_none(),
            || format!("the update answered {updated}"),
        );

        env.section("A plain service removed through the API");
        crate::docker::create_service(&node_b, "p11d-plain", "busybox:stable").await?;
        let refusal = api.delete(&format!("swarm/services/p11d-plain?{q}")).await?;
        env.eq("removing it without confirm is a 422", &refusal.code(), &422);
        let removed = api.delete(&format!("swarm/services/p11d-plain?{q}&confirm=true")).await?;
        env.eq("removing it with confirm answers 200", &removed.code(), &200);

        env.section("The stack, removed through the API");
        let refusal = api
            .send(
                Method::DELETE,
                &format!("swarm/stacks/{STACK}?{q}"),
                Some(json!({"confirm": false}).to_string()),
                Duration::from_secs(60),
            )
            .await?;
        env.eq("removing the stack without confirm is a 422", &refusal.code(), &422);
        let removed = api
            .send(
                Method::DELETE,
                &format!("swarm/stacks/{STACK}?{q}"),
                Some(json!({"confirm": true}).to_string()),
                Duration::from_secs(180),
            )
            .await?;
        env.eq("removing the stack answers 200", &removed.code(), &200);
        let removed: Value = removed.decode()?;
        env.is(
            "its service, secret and config were removed",
            removed["services"]
                .as_array()
                .is_some_and(|names| names.iter().any(|name| name == &json!(SERVICE)))
                && removed["secrets"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name == &json!(SECRET)))
                && removed["configs"]
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name == &json!(CONFIG))),
            || format!("the removal answered {removed}"),
        );
        let gone = api.get(&format!("swarm/stacks/{STACK}?{q}")).await?;
        env.eq("the stack is a 404 afterwards", &gone.code(), &404);
        let gone = api.get(&format!("swarm/secrets/{new_secret_id}?{q}")).await?;
        env.eq("its rotated secret is a 404 afterwards", &gone.code(), &404);
        Ok(())
    })
}
