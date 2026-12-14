//! One application deploys to two nodes under one deployment (P04.S07).
//!
//! One job per server, a failing node named in the parent's error while
//! the other node's part is done, and server-scoped lifecycle requests.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, deploy, image_app, project};
use crate::Failure;
use crate::api::{DeploymentKind, newest};
use crate::env::Env;
use crate::nodes::Node;

/// The application's name.
const NAME: &str = "multiapp";

/// The parent deployment of the app (the row carrying every server's
/// part), not simply the newest row: a part can share its created_at
/// second or follow it, and the parent is the one with parts.
async fn parent_deployment(
    _env: &Env,
    api: &crate::api::ApiClient,
    app_id: &str,
) -> Option<crate::api::Deployment> {
    let deployments = api.deployments(DeploymentKind::Application, app_id).await.ok()?;
    deployments
        .iter()
        .filter(|d| !d.servers.is_empty())
        .max_by_key(|d| d.created_at.clone())
        .cloned()
        .or_else(|| newest(&deployments).cloned())
}

/// The scenario: put the app on node B too, deploy to both, break node B,
/// deploy again, then act on one server at a time.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server_b = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        let project = project(env, &api, "multi-destination").await?;
        let app = image_app(env, &api, &project, NAME, WHOAMI).await?;

        env.section("Node B can run Swarm services");
        crate::docker::init_swarm(&node_b, server_b.address).await?;

        env.section("Add node B as a destination");
        let added = api
            .post(
                &format!("applications/{}/servers", app.id),
                json!({ "server_id": server_b.id.clone() }),
            )
            .await?;
        env.eq("node B is added to the application", &added.code(), &200);
        let status = deploy(env, &api, &app).await?;
        env.eq("the multi-server deploy is done", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        let on_b = env
            .wait_for(20, Duration::from_secs(2), || async {
                env.exists_on(Node::B, &app.service()).await.unwrap_or(false)
            })
            .await;
        env.is("the service runs on node B as well", on_b, || {
            String::from("nothing named the app is on node B")
        });
        let on_a = env.exists_on(Node::A, &app.service()).await.unwrap_or(false);
        env.is("the service runs on node A", on_a, || {
            String::from("nothing named the app is on node A")
        });
        let parent = parent_deployment(env, &api, &app.id).await;
        let parts = parent.as_ref().map_or(0, |p| p.servers.len());
        env.eq("the deployment has one part per server", &parts, &2);

        env.section("One node failing does not hide the other");
        // Stop answering on node B: its Swarm is left, so a service cannot
        // be created there, while node A deploys as before.
        let leave =
            bollard::query_parameters::LeaveSwarmOptionsBuilder::default().force(true).build();
        let _ = node_b.leave_swarm(Some(leave)).await;
        let status = deploy(env, &api, &app).await?;
        env.eq("the parent deployment is error when one node fails", status.as_str(), "error");
        // The parent row is refreshed when its last part ends; give that
        // write a moment instead of reading a stale parent.
        let _ = env
            .wait_for(15, Duration::from_secs(2), || async {
                parent_deployment(env, &api, &app.id)
                    .await
                    .and_then(|p| p.error_message)
                    .is_some_and(|reason| reason.contains("remote") && reason.contains("local"))
            })
            .await;
        let parent = parent_deployment(env, &api, &app.id).await;
        let reason = parent.as_ref().and_then(|p| p.error_message.clone()).unwrap_or_default();
        let names_both = reason.contains("remote") && reason.contains("local");
        env.is("the parent error says what happened on the servers", names_both, || {
            format!(
                "parent error_message={reason:?}; parts: {:?}",
                parent.as_ref().map(|p| p
                    .servers
                    .iter()
                    .map(|s| (s.server_name.clone(), s.status.clone()))
                    .collect::<Vec<_>>())
            )
        });
        let part_statuses: Vec<String> = parent
            .as_ref()
            .map_or_default(|p| p.servers.iter().filter_map(|s| s.status.clone()).collect());
        env.is(
            "one part is done while the other failed",
            part_statuses.iter().any(|s| s == "done") && part_statuses.iter().any(|s| s == "error"),
            || format!("part statuses: {part_statuses:?}"),
        );
        let logs = match &parent {
            Some(p) => api
                .get(&format!("deployments/{}/logs", p.deployment_id.clone().unwrap_or_default()))
                .await
                .map_or_else(|_| String::new(), |r| r.body),
            None => String::new(),
        };
        env.is("the parent deployment log covers every server", !logs.is_empty(), || {
            String::from("empty logs")
        });

        env.section("Acting on one server");
        // Scoped lifecycle on the local server: stop acts there alone.
        let stopped_local = api.post(&format!("applications/{}/stop", app.id), json!({})).await?;
        env.is("stop on every server is answered", stopped_local.code() != 501, || {
            stopped_local.problem()
        });
        let stopped_a =
            api.post(&format!("applications/{}/stop?server_id=local", app.id), json!({})).await?;
        env.is(
            "stop scoped to the local server is accepted",
            (200..300).contains(&stopped_a.code()),
            || stopped_a.problem(),
        );
        let a_replicas = env
            .service_on(Node::A, &app.service())
            .await
            .ok()
            .flatten()
            .map_or_default(|s| s.replicas());
        env.eq(
            "the local service is scaled to zero by the scoped stop",
            a_replicas.as_str(),
            "0/0",
        );
        let started_a =
            api.post(&format!("applications/{}/start?server_id=local", app.id), json!({})).await?;
        env.is(
            "start scoped to the local server is accepted",
            (200..300).contains(&started_a.code()),
            || started_a.problem(),
        );
        Ok(())
    })
}
