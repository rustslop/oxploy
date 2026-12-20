//! Moving a stateless stack to another server (P06.S07): a stack with a
//! named volume is refused with the volume named, and one without moves —
//!
//! its containers end up on the target node.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{compose_json, deploy_compose, project};
use crate::Failure;
use crate::env::Env;
use crate::nodes::Node;

/// The scenario: refuse the volume, move the stateless stack.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let project = project(env, &api, "compose-move").await?;

        env.section("A stack with a named volume");
        let with_volume = compose_json(env, &api, json!({
            "name": "movevol", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n    volumes:\n      - data:/data\nvolumes:\n  data:\n",
        })).await?;
        let _ = deploy_compose(env, &api, &with_volume, 60).await?;
        let refused = api
            .post(
                &format!("compose/{with_volume}/move-stateless"),
                json!({ "target_server_id": server.id }),
            )
            .await?;
        env.eq("a stack with a volume cannot move stateless", &refused.code(), &422);
        env.is("the refusal names the volume", refused.body.contains("data"), || {
            refused.body.clone()
        });

        env.section("A stateless stack moves");
        let stateless = compose_json(env, &api, json!({
            "name": "movefree", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        let status = deploy_compose(env, &api, &stateless, 60).await?;
        env.eq("the stateless stack deploys here first", status.as_str(), "done");
        let moved = api
            .post(
                &format!("compose/{stateless}/move-stateless"),
                json!({ "target_server_id": server.id }),
            )
            .await?;
        env.is("the move is accepted", matches!(moved.code(), 200 | 202), || moved.problem());
        let on_b = env.node(Node::B)?.clone();
        let landed = env
            .wait_for(60, Duration::from_secs(3), || async {
                crate::docker::inventory(&on_b).await.is_ok_and(|inv| {
                    inv.named("movefree-web").iter().any(|n| n.starts_with("container"))
                })
            })
            .await;
        env.is("its container runs on the target node after the move", landed, || {
            "movefree-web never appeared on node B".to_owned()
        });
        let compose: serde_json::Value =
            api.get(&format!("compose/{stateless}")).await?.decode()?;
        env.eq(
            "the compose now belongs to the target server",
            compose["server_id"].as_str().unwrap_or_default(),
            server.id.as_str(),
        );
        Ok(())
    })
}
