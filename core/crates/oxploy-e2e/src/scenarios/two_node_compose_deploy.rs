//! A compose stack assigned to node B deploys on node B (P03.S02) and a
//! stack assigned to an unreachable server fails creating nothing anywhere.

use std::time::Duration;

use futures_util::future::BoxFuture;

use super::steps::{self, WHOAMI, project};
use crate::Failure;
use crate::api::{CreateCompose, CreateServer, DeploymentKind, Id, Page, SshKey, UpdateCompose};
use crate::env::Env;
use crate::nodes::{Node, SSH_USER};

/// The stack's name; its services and containers carry it.
const NAME: &str = "remotstack";

/// The scenario: compose on B, then compose on a dead server.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        crate::docker::init_swarm(&node_b, server.address).await?;
        let project = project(env, &api, "two-node-compose").await?;

        env.section("A compose stack on node B");
        let stack = env.need_id(
            "compose id",
            api.create_compose(&CreateCompose {
                name: NAME.to_owned(),
                project_id: project.clone(),
                server_id: Some(server.id.clone()),
                compose_source_type: Some("raw".to_owned()),
            })
            .await
            .map(|answer| answer.id),
        )?;
        let compose = format!("services:\n  web:\n    image: {WHOAMI}\n");
        let text = api.update_compose(&stack, &UpdateCompose { compose_content: compose }).await?;
        steps::accepted("compose text", &text)?;
        let response = api.deploy_compose(&stack).await?;
        steps::accepted("compose deploy", &response)?;
        let status = env.wait_deploy(DeploymentKind::Compose, &stack, 30).await?;
        let tail = steps::log_tail(env, &format!("compose-{stack}"));
        env.is("a compose stack assigned to node B deploys", status == "done", || {
            format!("ended {status}: {tail}")
        });
        let placed = env
            .wait_for(30, Duration::from_secs(2), || async {
                env.where_is(NAME).await.is_ok_and(|placed| {
                    placed.on(Node::B).iter().any(|thing| thing.starts_with("container "))
                })
            })
            .await;
        env.is("a task of the stack runs on node B", placed, || {
            String::from("no container of the stack on node B within a minute")
        });
        env.assert_only_on(NAME, Node::B).await?;

        env.section("A compose stack on an unreachable server");
        let keys: Page<SshKey> = api.get("ssh-keys").await?.decode()?;
        let generated = env.need(
            "the generated key's id",
            keys.data.iter().find(|key| !key.id.is_empty()).map(|key| key.id.clone()),
        )?;
        let dead = api
            .post_typed(
                "servers",
                &CreateServer {
                    name: "stopped".to_owned(),
                    ip_address: "127.0.0.1".to_owned(),
                    port: Some(1),
                    username: SSH_USER.to_owned(),
                    ssh_key_id: Some(generated),
                    organization_id: "default".to_owned(),
                    jump_server_id: None,
                },
            )
            .await?
            .decode::<Id>()?;
        let lost = env.need_id(
            "unreachable compose id",
            api.create_compose(&CreateCompose {
                name: "loststack".to_owned(),
                project_id: project,
                server_id: Some(dead.id),
                compose_source_type: Some("raw".to_owned()),
            })
            .await
            .map(|answer| answer.id),
        )?;
        let compose = format!("services:\n  web:\n    image: {WHOAMI}\n");
        let text = api.update_compose(&lost, &UpdateCompose { compose_content: compose }).await?;
        steps::accepted("compose text", &text)?;
        let response = api.deploy_compose(&lost).await?;
        steps::accepted("unreachable compose deploy", &response)?;
        let status = env.wait_deploy(DeploymentKind::Compose, &lost, 30).await?;
        env.eq("a compose deploy to an unreachable server fails", status.as_str(), "error");
        let placed = env.where_is("loststack").await?;
        env.is(
            "nothing of the unreachable stack was created anywhere",
            placed.on(Node::A).is_empty() && placed.on(Node::B).is_empty(),
            || placed.describe(),
        );
        Ok(())
    })
}
