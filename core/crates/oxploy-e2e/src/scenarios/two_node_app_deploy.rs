//! An application assigned to node B deploys on node B (P03.S02).
//!
//! A deploy to an unreachable server fails and creates nothing anywhere, and
//! cancelling a remote git build stops it before its service exists.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{self, WHOAMI, project};
use crate::Failure;
use crate::api::{ApplicationAction, CreateApplication, CreateServer, Id, Page, Source, SshKey};
use crate::env::Env;
use crate::nodes::{Node, SSH_USER};

/// How long a service's task gets to start on node B, two seconds apart.
const TASK_STARTS: (usize, Duration) = (30, Duration::from_secs(2));

/// Whether node B's daemon holds `service` running 1/1.
async fn running_on_b(env: &Env, service: &str) -> bool {
    let Ok(node_b) = env.node(Node::B) else { return false };
    crate::docker::service(node_b, service)
        .await
        .ok()
        .flatten()
        .is_some_and(|service| service.replicas() == "1/1")
}

/// The scenario: image app on B, unreachable deploy, cancelled build.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        // Swarm on node B, as provisioning does: the product deploys services there.
        crate::docker::init_swarm(&node_b, server.address).await?;
        let project = project(env, &api, "two-node-app").await?;

        env.section("An image application on node B");
        let app = steps::App {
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
        let status = steps::deploy(env, &api, &app).await?;
        let tail = steps::log_tail(env, &app.id);
        env.is("an application assigned to node B deploys", status == "done", || {
            format!("ended {status}: {tail}")
        });
        let service = app.service();
        let running =
            env.wait_for(TASK_STARTS.0, TASK_STARTS.1, || running_on_b(env, &service)).await;
        env.is("its task runs on node B", running, || {
            String::from("no 1/1 task of the service on node B within the wait")
        });
        env.assert_only_on(&app.service(), Node::B).await?;

        env.section("A deploy to an unreachable server");
        // A dead server row: the connection is refused at once. The deploy must fail
        // and create nothing on either node, never fall back to the local host.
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
        let lost = steps::App {
            id: env.need_id(
                "unreachable application id",
                api.create_application(&CreateApplication {
                    name: "lostapp".to_owned(),
                    project_id: project.clone(),
                    server_id: Some(dead.id),
                    source_type: Some(Source::Docker),
                    docker_image: Some(WHOAMI.to_owned()),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "lostapp".to_owned(),
        };
        let status = steps::deploy(env, &api, &lost).await?;
        env.eq("a deploy to an unreachable server fails", status.as_str(), "error");
        let placed = env.where_is(&lost.service()).await?;
        env.is(
            "nothing of the unreachable application was created anywhere",
            placed.on(Node::A).is_empty() && placed.on(Node::B).is_empty(),
            || placed.describe(),
        );

        env.section("Cancelling a remote build");
        // A git build on node B takes as long as its clone and image pull; cancelling
        // it straight after the deploy is asked for stops it before any service.
        let url = env.git_url_of(crate::git::DOCKERFILE_REPO);
        let building = steps::App {
            id: env.need_id(
                "building application id",
                api.create_application(&CreateApplication {
                    name: "slowbuild".to_owned(),
                    project_id: project.clone(),
                    server_id: Some(server.id.clone()),
                    build_type: Some("dockerfile".to_owned()),
                    source_type: Some(Source::Git),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "slowbuild".to_owned(),
        };
        let source = api
            .save_git_provider(
                &building.id,
                &crate::api::SaveGitProvider {
                    custom_git_url: url,
                    custom_git_branch: crate::git::BRANCH.to_owned(),
                    custom_git_build_path: "/".to_owned(),
                },
            )
            .await?;
        steps::accepted("Git source", &source)?;
        let answer = api.application(&building.id, ApplicationAction::Deploy).await?;
        steps::accepted("remote git deploy", &answer)?;
        let cancelled =
            api.post(&format!("applications/{}/cancel-deployment", building.id), json!({})).await?;
        env.eq("cancelling the remote deploy is accepted", &cancelled.code(), &200);
        let ended =
            env.wait_deploy(crate::api::DeploymentKind::Application, &building.id, 30).await?;
        env.eq("the cancelled remote deploy ends cancelled", ended.as_str(), "cancelled");
        let placed = env.where_is(&building.service()).await?;
        env.is(
            "no service of the cancelled build exists anywhere",
            placed.on(Node::A).is_empty() && placed.on(Node::B).is_empty(),
            || placed.describe(),
        );
        Ok(())
    })
}
