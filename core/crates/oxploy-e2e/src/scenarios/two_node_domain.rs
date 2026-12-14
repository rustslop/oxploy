//! A domain on node B's application is written to node B's Traefik config
//! and answered through node B's proxy, while node A's config has no entry
//! (P03.S05). Provisioning node B through the API starts its proxy.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{self, WHOAMI, WHOAMI_ANSWERS, add_domain, project};
use crate::Failure;
use crate::api::{CreateApplication, Source};
use crate::env::Env;
use crate::nodes::Node;

/// The scenario: provision B, deploy there with a domain, ask B's proxy.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        let project = project(env, &api, "two-node-domain").await?;

        env.section("Provisioning node B");
        let provisioned = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{}/setup-server", server.id),
                Some("{}".to_owned()),
                Duration::from_mins(20),
            )
            .await?;
        env.eq("provisioning node B is answered", &provisioned.code(), &200);
        let result: Value = provisioned.decode()?;
        env.is(
            "provisioning leaves a proxy running on node B",
            result["proxy_running"] == Value::Bool(true),
            || format!("provisioning answered {result}"),
        );
        crate::docker::init_swarm(&node_b, server.address).await?;

        env.section("An application with a domain on node B");
        let app = steps::App {
            id: env.need_id(
                "application id",
                api.create_application(&CreateApplication {
                    name: "domainapp".to_owned(),
                    project_id: project,
                    server_id: Some(server.id.clone()),
                    source_type: Some(Source::Docker),
                    docker_image: Some(WHOAMI.to_owned()),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "domainapp".to_owned(),
        };
        let host = app.host();
        add_domain(&api, &app, &host).await?;
        let status = steps::deploy(env, &api, &app).await?;
        let tail = steps::log_tail(env, &app.id);
        env.is("the application on node B deploys", status == "done", || format!("ended {status}: {tail}"));
        env.assert_only_on(&app.service(), Node::B).await?;

        env.section("The proxy config of each node");
        // The panel's data directory path is the same string on both nodes: the
        // config of node B was written there over SSH, node A's sits in the
        // runner's own copy of that directory on this host.
        let data_dir = env.work_dir().join("data");
        let dynamic_b = format!("{}/traefik/dynamic", data_dir.display());
        let b_container = env.remote_container().unwrap_or_default();
        let on_b = env
            .host_exec(&b_container, &[], &["sh", "-c", &format!("grep -rl {host} {dynamic_b} 2>/dev/null || true")])
            .await;
        env.is(
            "node B's dynamic config holds the domain",
            on_b.is_ok_and(|result| result.succeeded() && !result.stdout.trim().is_empty()),
            || match &on_b {
                Err(error) => format!("grep on node B could not run: {error}"),
                Ok(result) => format!("grep answered {:?}", result.output()),
            },
        );
        let dynamic_a = data_dir.join("traefik").join("dynamic");
        let mut on_a = String::new();
        if let Ok(entries) = std::fs::read_dir(&dynamic_a) {
            for entry in entries.flatten() {
                if let Ok(text) = std::fs::read_to_string(entry.path())
                    && text.contains(&host)
                {
                    on_a.push_str(&entry.file_name().to_string_lossy());
                }
            }
        }
        env.is(
            "node A's dynamic config has no entry for the domain",
            on_a.is_empty(),
            || format!("node A holds it in {on_a}"),
        );

        env.section("Through node B's proxy");
        // Node B's Traefik publishes port 80 on node B itself, reached at node
        // B's address on the test network with the domain as the Host.
        let http = env.http();
        let url = format!("http://{}/", server.address);
        let answer = http
            .get(&url)
            .header("host", &host)
            .timeout(Duration::from_secs(10))
            .send()
            .await;
        let (code, body) = match &answer {
            Ok(response) => (response.status().as_u16(), String::new()),
            Err(error) => (0, error.to_string()),
        };
        let body = match &answer {
            Ok(response) => response.text().await.unwrap_or_default(),
            Err(_) => body,
        };
        env.is(
            "node B's proxy answers the domain",
            code == 200 && body.contains(WHOAMI_ANSWERS),
            || format!("status {code}, body {:?}", &body[..body.len().min(200)]),
        );
        Ok(())
    })
}
