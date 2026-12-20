//! A compose delete whose teardown on its server failed (P06.S19): with
//! the server unreachable the delete answers 502 naming it and the row
//!
//! stays; once the server is reachable again the same delete removes the
//! stack. A compose its server holds nothing of is still deleted.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{compose_json, compose_log_text, deploy_compose, project};
use crate::Failure;
use crate::env::Env;
use crate::nodes::{Node, SSH_PORT};

/// The scenario: unreachable, refused, reachable, removed.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let project = project(env, &api, "delete-unreachable").await?;
        let stack = compose_json(env, &api, json!({
            "name": "delremote", "project_id": project, "compose_source_type": "raw", "server_id": server.id,
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        let status = deploy_compose(env, &api, &stack, 90).await?;
        let deploy_log = compose_log_text(&api, &stack).await.unwrap_or_default();
        env.is("the remote stack deploys", status == "done", || {
            format!("status {status}; log: {deploy_log:.600}")
        });

        env.section("With its server unreachable");
        let pointed_away = api
            .patch(
                &format!("servers/{}", server.id),
                json!({ "ip_address": "127.0.0.1", "port": 1 }),
            )
            .await?;
        env.is(
            "the server is pointed at nothing",
            matches!(pointed_away.code(), 200 | 202),
            || pointed_away.problem(),
        );
        let refused = api
            .send(
                reqwest::Method::DELETE,
                &format!("compose/{stack}"),
                None,
                std::time::Duration::from_secs(120),
            )
            .await?;
        env.eq("the delete answers an upstream error", &refused.code(), &502);
        env.is(
            "the error names the server",
            refused.body.contains(&server.id.clone())
                || refused.body.to_lowercase().contains("server"),
            || refused.body.clone(),
        );
        let still = api.get(&format!("compose/{stack}")).await?;
        env.eq("the row stays so the request can be made again", &still.code(), &200);

        env.section("Once the server is back");
        let back = api
            .patch(
                &format!("servers/{}", server.id),
                json!({ "ip_address": server.address.to_string(), "port": SSH_PORT }),
            )
            .await?;
        env.is("the server is pointed back", matches!(back.code(), 200 | 202), || back.problem());
        let deleted = api
            .send(
                reqwest::Method::DELETE,
                &format!("compose/{stack}"),
                None,
                std::time::Duration::from_secs(120),
            )
            .await?;
        env.is(
            "the same delete now removes the stack",
            matches!(deleted.code(), 200 | 202 | 204),
            || deleted.problem(),
        );
        let node_b = env.node(Node::B)?.clone();
        let gone = env
            .wait_for(30, std::time::Duration::from_secs(2), || async {
                crate::docker::inventory(&node_b)
                    .await
                    .is_ok_and(|inv| inv.named("delremote").is_empty())
            })
            .await;
        env.is("nothing of the stack is left on B", gone, || {
            "delremote objects remain on B".to_owned()
        });
        let row = api.get(&format!("compose/{stack}")).await?;
        env.eq("the row is gone", &row.code(), &404);

        env.section("A compose its server holds nothing of");
        let never = compose_json(
            env,
            &api,
            json!({
                "name": "delnever", "project_id": project, "compose_source_type": "raw",
                "compose_content": "services:\n  web:\n    image: busybox:1.37\n",
            }),
        )
        .await?;
        let deleted = api
            .send(
                reqwest::Method::DELETE,
                &format!("compose/{never}"),
                None,
                std::time::Duration::from_secs(60),
            )
            .await?;
        env.is(
            "a never-deployed compose is deleted",
            matches!(deleted.code(), 200 | 202 | 204),
            || deleted.problem(),
        );
        Ok(())
    })
}
