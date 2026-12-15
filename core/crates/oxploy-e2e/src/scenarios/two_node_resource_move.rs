//! Moving an application between servers (P05.S09).
//!
//! A DB-backed app (its data in a named volume) moves from node A to
//! node B with the data intact, a move cancelled mid-copy leaves the
//! source working and a later move completes from where things stand.
//! Cloning with volume data is proven at the end.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{add_domain, deploy, git_app, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;
use crate::git::DOCKERFILE_REPO;
use crate::nodes::Node;

/// The marker written into the application's volume.
const MARKER: &str = "moved-data-123";

/// Poll a transfer until its status is terminal, or the rounds run out.
async fn wait_transfer(env: &Env, api: &ApiClient, id: &str) -> Result<Value, Failure> {
    let mut last = Value::Null;
    for _ in 0..200 {
        let response = api.get(&format!("transfers/{id}")).await?;
        if let Ok(body) = response.decode::<Value>() {
            let status = body.get("status").and_then(Value::as_str).unwrap_or_default().to_owned();
            last = body;
            if ["completed", "failed", "cancelled"].contains(&status.as_str()) {
                return Ok(last);
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    Err(env.abort(format!("transfer {id} never ended: {last}")))
}

/// Read the marker from the app's container on `node`.
async fn read_marker(env: &Env, node: Node, service: &str) -> String {
    let Ok(docker) = env.node(node) else { return String::new() };
    let Ok(Some(container)) = crate::docker::container_id(docker, service).await else {
        return String::new();
    };
    crate::docker::exec(docker, &container, &[], &["cat", "/srv/marker.txt"])
        .await
        .map_or_else(|_| String::new(), |r| r.stdout)
}

/// The scenario: move A to B, cancel a move back, move again, clone.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server_b = env.need("remote server id", env.remote_server())?;
        let project = project(env, &api, "move").await?;
        let url = env.git_url_of(DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, "moveapp", "dockerfile", &url).await?;
        add_domain(&api, &app, &app.host()).await?;
        let mounted = api.post("mounts", json!({ "mount_type": "volume", "service_type": "application", "mount_path": "/srv", "application_id": app.id, "volume_name": "moveapp-data" })).await?;
        env.is("the volume mount is created", (200..300).contains(&mounted.code()), || {
            mounted.problem()
        });
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys on node A", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await;
        env.assert_only_on(&app.service(), Node::A).await?;

        env.section("Write data into the volume");
        let written = env.exec_in(&app.service(), &[], &["sh", "-c", &format!("printf %s {MARKER} > /srv/marker.txt && dd if=/dev/urandom of=/srv/big.bin bs=1048576 count=24 2>/dev/null")]).await?;
        env.is("the marker and the bulk file are written", written.succeeded(), || {
            format!("exit: {:?}", written.exit_code)
        });

        // A provisioned remote server is a Swarm manager (the product
        // provisions it that way, P03); the harness's node B starts as a
        // plain daemon, so init Swarm on it before anything deploys
        // there, as two_node_smoke does for its seed service.
        let node_b = env.node(Node::B)?.clone();
        let swarm = crate::docker::init_swarm(&node_b, server_b.address).await;
        let swarm_text = match &swarm {
            Ok(()) => String::new(),
            Err(error) => format!("{error:?}"),
        };
        env.is("node B is a swarm manager", swarm.is_ok(), || swarm_text);

        env.section("Move the application from node A to node B");
        let moved = api
            .post(
                &format!("applications/{}/move-server", app.id),
                json!({ "target_server_id": server_b.id, "copy_volume_data": true }),
            )
            .await?;
        env.is("the move is queued", (200..300).contains(&moved.code()), || moved.problem());
        let moved_body: Value = moved.decode().unwrap_or_default();
        let transfer_id = moved_body
            .get("transfer_id")
            .or_else(|| moved_body.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(transfer_id) = transfer_id else {
            return Err(Failure::new(format!(
                "the move answered without a transfer id: {moved_body}"
            )));
        };
        let done = wait_transfer(env, &api, &transfer_id).await?;
        env.is(
            "the move completes",
            done.get("status").and_then(Value::as_str) == Some("completed"),
            || {
                format!(
                    "status={:?} phase={:?} error={:?}",
                    done.get("status"),
                    done.get("phase"),
                    done.get("error"),
                )
            },
        );
        env.assert_only_on(&app.service(), Node::B).await?;
        let on_b = read_marker(env, Node::B, &app.service()).await;
        env.eq("the volume data arrived on node B", on_b.as_str(), MARKER);

        env.section("Cancel the move back: node B keeps working");
        let back = api
            .post(
                &format!("applications/{}/move-server", app.id),
                json!({ "target_server_id": "local", "copy_volume_data": true }),
            )
            .await?;
        env.is("the move back is queued", (200..300).contains(&back.code()), || back.problem());
        let back_body: Value = back.decode().unwrap_or_default();
        let back_id = back_body
            .get("transfer_id")
            .or_else(|| back_body.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(back_id) = back_id else {
            return Err(Failure::new(format!(
                "the move back answered without a transfer id: {back_body}"
            )));
        };
        // Wait until the worker is actually copying, then cancel it there.
        let copying = env
            .wait_for(100, Duration::from_secs(3), || async {
                let Ok(response) = api.get(&format!("transfers/{back_id}")).await else {
                    return false;
                };
                let Ok(body) = response.decode::<Value>() else { return false };
                let phase = body.get("phase").and_then(Value::as_str).unwrap_or_default();
                ["copying_volumes", "stopping_source"].contains(&phase)
            })
            .await;
        env.is("the move back reached its copying phase", copying, || {
            "the phase never left pending".to_owned()
        });
        let cancelled = api.post(&format!("transfers/{back_id}/cancel"), json!({})).await?;
        env.is("the cancel is accepted", (200..300).contains(&cancelled.code()), || {
            cancelled.problem()
        });
        let ended = wait_transfer(env, &api, &back_id).await?;
        let end_status = ended.get("status").and_then(Value::as_str).unwrap_or_default().to_owned();
        env.is("the cancelled move did not complete", end_status != "completed", || {
            format!("it ended as {end_status}")
        });
        env.assert_only_on(&app.service(), Node::B).await?;
        let still_b = read_marker(env, Node::B, &app.service()).await;
        env.eq("node B still serves the application's data", still_b.as_str(), MARKER);

        env.section("Move it home again, with its data");
        let home = api
            .post(
                &format!("applications/{}/move-server", app.id),
                json!({ "target_server_id": "local", "copy_volume_data": true }),
            )
            .await?;
        env.is("the move home is queued", (200..300).contains(&home.code()), || home.problem());
        let home_body: Value = home.decode().unwrap_or_default();
        let home_id = home_body
            .get("transfer_id")
            .or_else(|| home_body.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(home_id) = home_id else {
            return Err(Failure::new(format!(
                "the move home answered without a transfer id: {home_body}"
            )));
        };
        let done = wait_transfer(env, &api, &home_id).await?;
        env.eq(
            "the move home completes",
            done.get("status").and_then(Value::as_str).unwrap_or_default(),
            "completed",
        );
        env.assert_only_on(&app.service(), Node::A).await?;
        let on_a = read_marker(env, Node::A, &app.service()).await;
        env.eq("the data is home again on node A", on_a.as_str(), MARKER);

        env.section("Clone the application with its volume data");
        let cloned = api
            .post(
                &format!("applications/{}/clone", app.id),
                json!({ "name": "moveclone", "copy_volume_data": true }),
            )
            .await?;
        env.is("the clone is queued", (200..300).contains(&cloned.code()), || cloned.problem());
        let clone_body: Value = cloned.decode().unwrap_or_default();
        env.is(
            "the clone's domains were cleared",
            clone_body.get("domains_cleared").and_then(Value::as_bool) == Some(true),
            || format!("clone answer: {clone_body}"),
        );
        if let Some(tid) = clone_body.get("transfer_id").and_then(Value::as_str).map(str::to_owned)
        {
            let done = wait_transfer(env, &api, &tid).await?;
            env.eq(
                "the clone's data copy completes",
                done.get("status").and_then(Value::as_str).unwrap_or_default(),
                "completed",
            );
        }
        Ok(())
    })
}
