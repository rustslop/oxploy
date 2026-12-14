//! A server behind a jump host deploys successfully (P03.S07).
//!
//! Node C is registered with node B as its `jump_server_id`, reached through
//! B over SSH `direct-tcpip`, and an application assigned to it lands only there.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{self, WHOAMI, project};
use crate::Failure;
use crate::api::{
    CreateApplication, CreateServer, GenerateSshKey, Id, Prerequisites, Source, SshKey,
};
use crate::env::Env;
use crate::nodes::{Node, SSH_PORT, SSH_USER};

/// Whether `docker` holds `service` running 1/1.
async fn running_on(docker: &bollard::Docker, service: &str) -> bool {
    crate::docker::service(docker, service)
        .await
        .ok()
        .flatten()
        .is_some_and(|service| service.replicas() == "1/1")
}

/// The scenario: register node C behind node B, deploy there, check placement.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let jump = env.need("node B server id", env.remote_server())?;
        let node_c = env.third_node().ok_or_else(|| Failure::new("node C was not started"))?;
        let docker_c = env.node(Node::C)?.clone();
        let project = project(env, &api, "jump-host").await?;

        env.section("Registering node C behind node B");
        // The organization of node B's server row, where node C's row belongs too.
        let jump_row: Value = api.get(&format!("servers/{}", jump.id)).await?.decode()?;
        let organization = jump_row["organization_id"]
            .as_str()
            .or_else(|| jump_row["organizationId"].as_str())
            .unwrap_or_default()
            .to_owned();
        let made = api
            .post_typed(
                "ssh-keys/generate",
                &GenerateSshKey {
                    name: "behind-jump".to_owned(),
                    organization_id: Some(organization.clone()),
                },
            )
            .await?;
        let key: SshKey = made.decode()?;
        // Put the generated public half on node C, as an operator would.
        let c_container = env.third_container().unwrap_or_default();
        let installed = env
            .host_exec(
                &c_container,
                &[format!("OXPLOY_E2E_PUBLIC_KEY={}", key.public_key)],
                &["sh", "-c", "printf '%s\\n' \"$OXPLOY_E2E_PUBLIC_KEY\" >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys"],
            )
            .await;
        env.is(
            "the generated public key is on node C",
            installed.as_ref().is_ok_and(|result| result.succeeded()),
            || match &installed {
                Err(error) => format!("the install could not run: {error}"),
                Ok(result) => format!("exit {:?}: {}", result.exit_code, result.output()),
            },
        );
        let behind = api
            .post_typed(
                "servers",
                &CreateServer {
                    name: "behind-jump".to_owned(),
                    ip_address: node_c.address.to_string(),
                    port: Some(i32::from(SSH_PORT)),
                    username: SSH_USER.to_owned(),
                    ssh_key_id: Some(key.id),
                    organization_id: organization,
                    jump_server_id: Some(jump.id.clone()),
                },
            )
            .await?;
        env.eq("node C is registered behind node B", &behind.code(), &200);
        let behind: Id = behind.decode()?;
        let report = api.get(&format!("servers/{}/prerequisites", behind.id)).await?;
        env.eq("prerequisites through the jump host are answered", &report.code(), &200);
        let version = crate::docker::daemon_version(&docker_c).await.unwrap_or_default();
        if report.code() == 200 {
            let report: Prerequisites = report.decode()?;
            env.is(
                "the report names node C's Docker daemon",
                !version.is_empty() && report.docker_version.contains(&version),
                || {
                    format!(
                        "it says '{}'; node C's daemon is version {version}",
                        report.docker_version
                    )
                },
            );
        }
        let validated = api.validate_server(&behind.id).await?;
        let answer: Value = validated.decode()?;
        env.eq(
            "validate vouches for node C through the jump host",
            &answer["valid"],
            &Value::Bool(true),
        );

        env.section("An application on node C");
        crate::docker::init_swarm(&docker_c, node_c.address).await?;
        let app = steps::App {
            id: env.need_id(
                "application id",
                api.create_application(&CreateApplication {
                    name: "jumpapp".to_owned(),
                    project_id: project,
                    server_id: Some(behind.id.clone()),
                    source_type: Some(Source::Docker),
                    docker_image: Some(WHOAMI.to_owned()),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "jumpapp".to_owned(),
        };
        let status = steps::deploy(env, &api, &app).await?;
        let tail = steps::log_tail(env, &app.id);
        env.is("the application behind the jump host deploys", status == "done", || {
            format!("ended {status}: {tail}")
        });
        let service = app.service();
        let running =
            env.wait_for(30, Duration::from_secs(2), || running_on(&docker_c, &service)).await;
        env.is("its task runs on node C", running, || {
            String::from("no 1/1 task on node C within a minute")
        });
        let on_c = crate::docker::inventory(&docker_c).await.map(|inv| inv.named(&service));
        env.is(
            "node C holds the service",
            on_c.as_ref().is_ok_and(|held| !held.is_empty()),
            || match &on_c {
                Err(error) => format!("node C could not be asked: {error}"),
                Ok(held) => format!("node C holds {} ", held.join(", ")),
            },
        );
        let placed = env.where_is(&service).await?;
        env.is(
            "neither node A nor node B holds the service",
            placed.on(Node::A).is_empty() && placed.on(Node::B).is_empty(),
            || placed.describe(),
        );
        Ok(())
    })
}
