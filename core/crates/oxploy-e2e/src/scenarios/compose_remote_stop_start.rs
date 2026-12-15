//! Whole-stack stop, start and delete on the compose's server (P06.S10):
//! a compose on server B is stopped, started and removed there, and
//!
//! nothing changes on server A.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{accepted, compose_json, compose_log_text, deploy_compose, project};
use crate::Failure;
use crate::env::Env;
use crate::nodes::Node;

/// The scenario: lifecycle on the remote node alone.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let project = project(env, &api, "remote-stop-start").await?;
        let stack = compose_json(env, &api, json!({
            "name": "remotestack", "project_id": project, "compose_source_type": "raw", "server_id": server.id,
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        let status = deploy_compose(env, &api, &stack, 90).await?;
        let deploy_log = compose_log_text(&api, &stack).await.unwrap_or_default();
        env.is("the remote stack deploys", status == "done", || {
            format!("status {status}; log: {deploy_log:.600}")
        });
        env.assert_only_on("remotestack-web", Node::B).await?;
        let node_b = env.node(Node::B)?.clone();
        let before = crate::docker::container_id(&node_b, "remotestack-web").await?;
        env.is("the container runs on B", before.is_some(), || "no container on B".to_owned());

        env.section("Stop and start on B");
        let stopped = api.post(&format!("compose/{stack}/stop"), json!({})).await?;
        accepted("stop", &stopped)?;
        let down = env
            .wait_for(20, Duration::from_secs(2), || async {
                crate::docker::container_id(&node_b, "remotestack-web")
                    .await
                    .is_ok_and(|found| found.is_none())
            })
            .await;
        env.is("stop stops the containers on B", down, || {
            "the container still runs on B".to_owned()
        });
        let started = api.post(&format!("compose/{stack}/start"), json!({})).await?;
        accepted("start", &started)?;
        let back = env
            .wait_for(30, Duration::from_secs(2), || async {
                crate::docker::container_id(&node_b, "remotestack-web")
                    .await
                    .is_ok_and(|found| found == before)
            })
            .await;
        env.is("start brings back the same container on B", back, || {
            "the container did not come back with its ID".to_owned()
        });

        env.section("Delete on B");
        let deleted = api
            .send(
                reqwest::Method::DELETE,
                &format!("compose/{stack}"),
                None,
                Duration::from_secs(60),
            )
            .await?;
        env.is("the delete is accepted", matches!(deleted.code(), 200 | 202 | 204), || {
            deleted.problem()
        });
        let gone_b = env
            .wait_for(30, Duration::from_secs(2), || async {
                crate::docker::inventory(&node_b)
                    .await
                    .is_ok_and(|inv| inv.named("remotestack").is_empty())
            })
            .await;
        env.is("the stack is removed on B", gone_b, || {
            "remotestack objects remain on B".to_owned()
        });
        let placed = env.where_is("remotestack").await?;
        env.is(
            "nothing of the stack is on A or left on B",
            placed.on(Node::A).is_empty() && placed.on(Node::B).is_empty(),
            || placed.describe(),
        );
        Ok(())
    })
}
