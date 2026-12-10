//! The two-node topology (P01.S04), in one clean environment.
//!
//! What the runner sets up is checked in every two-node scenario: node B up
//! on the test network, registered as a remote server through the API, and
//! the server asked to reach it over SSH. This scenario shows that the two
//! nodes can be told apart, with a service on each, and says what the product
//! cannot do with a remote server today. Those are reported on purpose: each
//! line names the plan step that fixes it.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::{CreateApplication, CreateServer, Id, Page, Source, SshKey};
use crate::checks::Bug;
use crate::env::Env;
use crate::nodes::{Node, SSH_PORT, SSH_USER};

/// The service the harness puts on node B itself. Nothing the product
/// deploys lands there today.
const SEED: &str = "oxploy-seed";

/// How long a service's task gets to start, two seconds apart: the daemon
/// has to pull the image first.
const TASK_STARTS: (usize, Duration) = (20, Duration::from_secs(2));

/// The checks of the scenario. A prerequisite that is missing stops it:
/// what follows would report false results.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        let project = steps::project(env, &api, "two-node").await?;

        env.section("The two nodes are told apart");
        // What the product deploys locally is on node A: the helper finds it there and not on node B.
        let local = steps::image_app(env, &api, &project, "localapp", WHOAMI).await?;
        let status = steps::deploy(env, &api, &local).await?;
        if status != "done" {
            return Err(env.abort(format!("the deploy of {} ended as {status}", local.name)));
        }
        let _ = env.wait_service(&local.service(), "1/1", 15).await?;
        env.assert_only_on(&local.service(), Node::A).await?;
        // Asked for the other node, the same lookup is refused: the helper does not pass where nothing is.
        let placed = env.where_is(&local.service()).await?;
        env.is(
            "the helper refuses a service that is on node A when it is asked for node B",
            placed.only_on(&local.service(), Node::B).is_err(),
            || String::from("it passed"),
        );

        env.section("A service on node B");
        // Nothing the product deploys lands on node B yet, so the harness puts a service there itself: Swarm first, then the service, both asked from node B's own daemon.
        crate::docker::init_swarm(&node_b, server.address).await?;
        crate::docker::create_service(&node_b, SEED, WHOAMI).await?;
        let running = env
            .wait_for(TASK_STARTS.0, TASK_STARTS.1, || async {
                crate::docker::service(&node_b, SEED)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|service| service.replicas() == "1/1")
            })
            .await;
        let replicas = crate::docker::service(&node_b, SEED)
            .await?
            .map_or_else(String::new, |service| service.replicas());
        env.is("a task of that service runs on node B", running, || {
            format!("its replicas read '{replicas}' after {} seconds", TASK_STARTS.0 * 2)
        });
        env.assert_only_on(SEED, Node::B).await?;
        let placed = env.where_is(SEED).await?;
        env.is(
            "the service's task container is on node B",
            placed.on(Node::B).iter().any(|thing| thing.starts_with("container ")),
            || placed.describe(),
        );

        env.section("An application assigned to the remote server");
        let remote = steps::App {
            id: env.need_id(
                "remote application id",
                api.create_application(&CreateApplication {
                    name: "remoteapp".to_owned(),
                    project_id: project.clone(),
                    server_id: Some(server.id.clone()),
                    source_type: Some(Source::Docker),
                    docker_image: Some(WHOAMI.to_owned()),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "remoteapp".to_owned(),
        };
        let status = steps::deploy(env, &api, &remote).await?;
        // A task takes a few seconds to start, on whichever node the service landed on.
        let _ = env
            .wait_for(TASK_STARTS.0, TASK_STARTS.1, || async {
                env.where_is(&remote.service()).await.is_ok_and(|placed| {
                    placed
                        .on(Node::A)
                        .iter()
                        .chain(placed.on(Node::B))
                        .any(|thing| thing.starts_with("container "))
                })
            })
            .await;
        let placed = env.where_is(&remote.service()).await?;
        let landed = placed.describe();
        match placed.only_on(&remote.service(), Node::B) {
            Ok(()) => env.known_bug(
                || String::from("an application assigned to a remote server deploys to the local host"),
                "P03.S02",
                Bug::Gone,
                "remote server routing",
            ),
            Err(why) if !placed.on(Node::A).is_empty() => env.known_bug(
                || {
                    format!("an application assigned to a remote server deploys to the local host: {why}")
                },
                "P03.S02",
                Bug::Present,
                "remote server routing",
            ),
            Err(why) => env.fail(
                "an application assigned to a remote server is on neither node",
                format!("its deploy ended as {status}: {why}; {landed}"),
            ),
        }

        env.section("What the server answers about the remote server");
        let tested = api.test_server(&server.id).await?;
        env.eq("the server tests the connection to node B", &tested.code(), &200);
        let validated = api.validate_server(&server.id).await?;
        let valid =
            validated.decode::<Value>().is_ok_and(|answer| answer["valid"] == Value::Bool(true));
        match (validated.code(), valid) {
            (200..=299, false) => env.known_bug(
                || {
                    format!(
                        "validate does not vouch for a healthy remote server: {}",
                        validated.problem()
                    )
                },
                "P03.S01",
                Bug::Present,
                "remote server validation",
            ),
            (_, true) => env.known_bug(
                || String::from("validate does not vouch for a healthy remote server"),
                "P03.S01",
                Bug::Gone,
                "remote server validation",
            ),
            (code, _) => env.fail(
                "validate answers about the remote server",
                format!("status {code}: {}", validated.problem()),
            ),
        }

        env.section("A key stored by its public half");
        // The key the server generated for node B is listed with its public half. Stored again through `POST /ssh-keys`, the same public key makes a second key row, and that a second server row for the same node. Node B lets that key in. Whether the server can use the row depends on what it kept of the key.
        let keys: Page<SshKey> = api.get("ssh-keys").await?.decode()?;
        let public = env.need(
            "the generated key's public half",
            keys.data
                .iter()
                .find(|key| !key.public_key.is_empty())
                .map(|key| key.public_key.clone()),
        )?;
        // Without an organization the server files the key under the one it uses by default.
        let stored =
            api.post("ssh-keys", json!({ "name": "public-half", "public_key": public })).await?;
        env.eq("a key can be stored by its public half", &stored.code(), &200);
        let stored: SshKey = stored.decode()?;
        let second = api
            .post_typed(
                "servers",
                &CreateServer {
                    name: "public-half".to_owned(),
                    ip_address: server.address.to_string(),
                    port: Some(i32::from(SSH_PORT)),
                    username: SSH_USER.to_owned(),
                    ssh_key_id: Some(stored.id),
                    organization_id: "default".to_owned(),
                },
            )
            .await?;
        env.eq("a server can be given that key", &second.code(), &200);
        let second: Id = second.decode()?;
        // The answer is read raw: a refusal is the server's words, which a decoded report would lose.
        let report = api.get(&format!("servers/{}/prerequisites", second.id)).await?;
        if (200..300).contains(&report.code()) {
            env.known_bug(
                || {
                    String::from(
                        "a key stored by its public half cannot log in to a server given it",
                    )
                },
                "P03.S01",
                Bug::Gone,
                "a stored key's private half",
            );
        } else {
            env.known_bug(
                || {
                    format!(
                        "a key stored by its public half cannot log in to a server given it: {}",
                        report.problem()
                    )
                },
                "P03.S01",
                Bug::Present,
                "a stored key's private half",
            );
        }
        Ok(())
    })
}
