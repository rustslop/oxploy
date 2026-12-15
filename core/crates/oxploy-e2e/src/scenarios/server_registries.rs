//! Registry credentials attached to a server, used by a deploy on it
//! (SRV-023, P11.S06).
//!
//! A registry that refuses anonymous pulls runs on the test network with
//! htpasswd credentials. The whoami image is pushed to it from node
//! A, so node B has never held it; the credentials are attached to node B
//! as a server (the application names no registry), and a docker-image
//! application assigned to node B then deploys there: the pull only
//! succeeds with the attached credentials, and neither the username nor
//! the password is in the deploy log or in any answer.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::{CreateApplication, Id, Source};
use crate::env::Env;
use crate::nodes::Node;

/// The registry account the htpasswd line holds, and its password: neither
/// may ever be written to a log or an answer.
const REGISTRY_USER: &str = "p11duserzz";
const REGISTRY_PASS: &str = "p11d-secret-value";
const HTPASSWD_LINE: &str =
    "p11duserzz:$2b$12$8GjU9B1Nr9shDZgfLH4K/.13lpVA.8sONveyeImXeFSfFGcuHiiPm";

/// The scenario: private image pushed from A, pulled onto B by a deploy.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_a = env.node(Node::A)?.clone();
        let node_b = env.node(Node::B)?.clone();
        // The application deploys as a Swarm service: node B needs its
        // Swarm before the panel is asked to put one there.
        crate::docker::init_swarm(&node_b, server.address).await?;

        env.section("A registry that refuses anonymous pulls");
        let (registry_addr, volume) = env.start_auth_registry_on_network(HTPASSWD_LINE).await?;
        let http = env.http();
        let refused = env
            .wait_for(20, Duration::from_secs(2), || async {
                http.get(format!("http://{registry_addr}/v2/"))
                    .timeout(Duration::from_secs(3))
                    .send()
                    .await
                    .is_ok_and(|answer| answer.status() == reqwest::StatusCode::UNAUTHORIZED)
            })
            .await;
        env.is("an anonymous pull is refused with 401", refused, || {
            format!("nothing answered 401 on {registry_addr} within 40 seconds")
        });

        env.section("A private image, pushed from node A");
        crate::docker::ensure_image(&node_a, WHOAMI).await?;
        let image = format!("{registry_addr}/privbusy:latest");
        crate::docker::tag_and_push(
            &node_a,
            WHOAMI,
            &image,
            &registry_addr,
            REGISTRY_USER,
            REGISTRY_PASS,
        )
        .await?;
        let on_b = crate::docker::image_present(&node_b, &image).await?;
        env.is("node B does not hold the private image yet", !on_b, || {
            String::from("node B already holds it, so a deploy there proves no pull")
        });

        env.section("The credentials, attached to node B");
        // A project first, so the organization it sits in can be named:
        // with no project yet there is no organization to name.
        let project = steps::project(env, &api, "server-registries").await?;
        let organization = steps::organization_of(&api).await?;
        let registry = api
            .post(
                "registry",
                json!({
                    "registry_name": "p11d-auth",
                    "username": REGISTRY_USER,
                    "password": REGISTRY_PASS,
                    "registry_url": format!("http://{registry_addr}"),
                    "registry_type": "self-hosted",
                    "organization_id": organization,
                }),
            )
            .await?;
        env.is("the registry is created", registry.code() == 200, || {
            format!("status {}: {}", registry.code(), registry.problem())
        });
        env.is(
            "the create answer carries no password",
            !registry.body.contains(REGISTRY_PASS),
            || format!("the answer was {}", registry.body),
        );
        let registry: Id = registry.decode()?;
        let attached = api
            .put(
                &format!("servers/{}/registries", server.id),
                json!({"registry_ids": [registry.id]}),
            )
            .await?;
        env.eq("attaching it to node B answers 200", &attached.code(), &200);
        env.is(
            "the attach answer carries no password",
            !attached.body.contains(REGISTRY_PASS),
            || format!("the answer was {}", attached.body),
        );
        let attached: Value = attached.decode()?;
        env.is(
            "node B now lists the attached registry",
            attached
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == json!(registry.id))),
            || format!("the attach answered {attached}"),
        );

        env.section("An application on node B pulls the private image");
        let app = steps::App {
            id: env.need_id(
                "application id",
                api.create_application(&CreateApplication {
                    name: "privapp".to_owned(),
                    project_id: project,
                    server_id: Some(server.id.clone()),
                    source_type: Some(Source::Docker),
                    docker_image: Some(image.clone()),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "privapp".to_owned(),
        };
        let status = steps::deploy(env, &api, &app).await?;
        let tail = steps::log_tail(env, &app.id);
        env.is("the deploy ends done", status == "done", || format!("ended {status}: {tail}"));
        let running = env
            .wait_for(30, Duration::from_secs(2), || async {
                crate::docker::service(&node_b, &app.service())
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|service| service.replicas() == "1/1")
            })
            .await;
        env.is("its task runs on node B", running, || {
            String::from("no 1/1 task on node B within a minute")
        });
        env.assert_only_on(&app.service(), Node::B).await?;
        let on_b = crate::docker::image_present(&node_b, &image).await?;
        env.is("node B pulled the private image", on_b, || {
            String::from("node B still does not hold the image after a done deploy")
        });
        let log = steps::log_tail(env, &app.id);
        env.is(
            "neither username nor password is in the deploy log",
            !log.contains(REGISTRY_PASS) && !log.contains(REGISTRY_USER),
            || format!("the deploy log tail was: {log}"),
        );
        let _ = crate::docker::remove_volume(env.host_docker()?, &volume).await;
        Ok(())
    })
}
