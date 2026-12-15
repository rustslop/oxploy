//! Build on node A, run on node B, delivered through a local registry (P03.S06).
//!
//! Differing build/target servers without a registry is refused at save time,
//! and with one the image is pushed from A, pulled onto B with `docker login
//! --password-stdin` on whichever server pulls or pushes, its temp config dir
//! cleaned up afterwards.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{self, project};
use crate::Failure;
use crate::api::{CreateApplication, Id, Source};
use crate::env::Env;
use crate::nodes::Node;

/// Whether node B's daemon holds `service` running 1/1.
async fn running_on_b(env: &Env, service: &str) -> bool {
    let Ok(node_b) = env.node(Node::B) else { return false };
    crate::docker::service(node_b, service)
        .await
        .ok()
        .flatten()
        .is_some_and(|service| service.replicas() == "1/1")
}

/// Whether a leftover registry-login temp dir sits in `container`'s /tmp.
async fn registry_temp_left(env: &Env, container: &str) -> bool {
    match env
        .host_exec(container, &[], &["sh", "-c", "ls /tmp | grep -c oxploy-registry || true"])
        .await
    {
        Ok(result) => result.stdout.trim() != "0" && !result.stdout.trim().is_empty(),
        Err(_) => true,
    }
}

/// The scenario: registry up, refusal without one, then build A -> run B.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        crate::docker::init_swarm(&node_b, server.address).await?;
        let project = project(env, &api, "two-node-build").await?;

        env.section("A local registry on the test network");
        let registry_addr = env.start_registry_on_network().await?;
        let http = env.http();
        let up = env
            .wait_for(20, Duration::from_secs(2), || async {
                http.get(format!("http://{registry_addr}/v2/"))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                    .is_ok()
            })
            .await;
        env.is("the registry answers", up, || {
            format!("nothing answered on {registry_addr} within 40 seconds")
        });
        let organization = api
            .list_projects()
            .await?
            .data
            .into_iter()
            .next()
            .map_or_default(|project| project.organization_id);
        let registry = api
            .post(
                "registry",
                json!({
                    "registry_name": "local",
                    "username": "e2e",
                    "password": "e2e-secret",
                    "registry_url": format!("http://{registry_addr}"),
                    "registry_type": "self-hosted",
                    "organization_id": organization,
                }),
            )
            .await?;
        env.eq("the registry is created", &registry.code(), &200);
        let registry: Id = registry.decode()?;

        env.section("Registry login on each server");
        // The stored password is encrypted at rest; a login that decrypts it
        // cleanly succeeds on the panel host, and on node B over SSH - and
        // leaves no temp config dir behind on either.
        let local_login =
            api.post(&format!("registry/{}/test-connection", registry.id), json!({})).await?;
        env.is(
            "registry login on the local server succeeds",
            local_login.code() == 200 && local_login.body.contains("true"),
            || format!("status {}: {}", local_login.code(), local_login.problem()),
        );
        let remote_login = api
            .post(
                &format!("registry/{}/test-connection?server_id={}", registry.id, server.id),
                json!({}),
            )
            .await?;
        env.is(
            "registry login on node B succeeds",
            remote_login.code() == 200 && remote_login.body.contains("true"),
            || format!("status {}: {}", remote_login.code(), remote_login.problem()),
        );
        let b_container = env.remote_container().unwrap_or_default();
        env.is(
            "no registry temp config is left on node B",
            !registry_temp_left(env, &b_container).await,
            || String::from("an oxploy-registry temp dir is still in node B /tmp"),
        );

        env.section("No registry, differing servers: refused at save time");
        let refused = api
            .post_typed(
                "applications",
                &CreateApplication {
                    name: "noregistry".to_owned(),
                    project_id: project.clone(),
                    server_id: Some(server.id.clone()),
                    build_server_id: Some("local".to_owned()),
                    source_type: Some(Source::Docker),
                    docker_image: Some("traefik/whoami:v1.10".to_owned()),
                    ..CreateApplication::default()
                },
            )
            .await?;
        env.eq(
            "saving with differing servers and no registry fails with 422",
            &refused.code(),
            &422,
        );

        env.section("Build on node A, run on node B");
        let url = env.git_url_of(crate::git::DOCKERFILE_REPO);
        let app = steps::App {
            id: env.need_id(
                "application id",
                api.create_application(&CreateApplication {
                    name: "buildapp".to_owned(),
                    project_id: project,
                    server_id: Some(server.id.clone()),
                    build_server_id: Some("local".to_owned()),
                    registry_id: Some(registry.id.clone()),
                    build_type: Some("dockerfile".to_owned()),
                    source_type: Some(Source::Git),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "buildapp".to_owned(),
        };
        let source = api
            .save_git_provider(
                &app.id,
                &crate::api::SaveGitProvider {
                    custom_git_url: url,
                    custom_git_branch: crate::git::BRANCH.to_owned(),
                    custom_git_build_path: "/".to_owned(),
                },
            )
            .await?;
        steps::accepted("Git source", &source)?;
        let status = steps::deploy(env, &api, &app).await?;
        let tail = steps::log_tail(env, &app.id);
        env.is("the build-on-A app deploys on node B", status == "done", || {
            format!("ended {status}: {tail}")
        });
        let service = app.service();
        let running =
            env.wait_for(30, Duration::from_secs(2), || running_on_b(env, &service)).await;
        env.is("its task runs on node B", running, || {
            String::from("no 1/1 task on node B within a minute")
        });
        env.assert_only_on(&service, Node::B).await?;
        let catalog = http
            .get(format!("http://{registry_addr}/v2/_catalog"))
            .timeout(Duration::from_secs(10))
            .send()
            .await;
        let catalog_text = match catalog {
            Ok(response) => response.text().await.unwrap_or_default(),
            Err(error) => error.to_string(),
        };
        env.is(
            "the built image is in the local registry",
            catalog_text.contains("buildapp"),
            || format!("catalog answered {catalog_text:?}"),
        );
        let health = api.health().await;
        env.is("the server still answers afterwards", health.is_ok(), || {
            String::from("health check failed")
        });
        Ok(())
    })
}
