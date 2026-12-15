//! A domain on node B answers through node B's proxy (P03.S05).
//!
//! The domain is written to node B's Traefik config while node A's config has
//! no entry for it. Provisioning node B through the API starts its proxy.
//! The scenario then switches node B's proxy to Caddy (P09.S13, PRX-025):
//! the container is replaced on B and the domain answers through it.

use std::fmt::Write as _;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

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
        env.is("the application on node B deploys", status == "done", || {
            format!("ended {status}: {tail}")
        });
        env.assert_only_on(&app.service(), Node::B).await?;

        env.section("The proxy config of each node");
        // The panel's data directory path is the same string on both nodes: the
        // config of node B was written there over SSH, node A's sits in the
        // runner's own copy of that directory on this host.
        let data_dir = env.work_dir().join("data");
        let dynamic_b = format!("{}/traefik/dynamic", data_dir.display());
        let b_container = env.remote_container().unwrap_or_default();
        let on_b = env
            .host_exec(
                &b_container,
                &[],
                &["sh", "-c", &format!("grep -rl {host} {dynamic_b} 2>/dev/null || true")],
            )
            .await;
        env.is(
            "node B's dynamic config holds the domain",
            on_b.as_ref()
                .is_ok_and(|result| result.succeeded() && !result.stdout.trim().is_empty()),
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
        env.is("node A's dynamic config has no entry for the domain", on_a.is_empty(), || {
            format!("node A holds it in {on_a}")
        });

        env.section("Through node B's proxy");
        // Node B's Traefik publishes port 80 on node B itself, reached at node
        // B's address on the test network with the domain as the Host. Its
        // file watcher may lag the deploy's answer, so ask until it routes.
        let http = env.http();
        let url = format!("http://{}/", server.address);
        let mut code = 0;
        let mut body = String::new();
        for _ in 0..30 {
            match http.get(&url).header("host", &host).timeout(Duration::from_secs(10)).send().await
            {
                Ok(response) => {
                    code = response.status().as_u16();
                    body = response.text().await.unwrap_or_default();
                }
                Err(error) => {
                    code = 0;
                    body = error.to_string();
                }
            }
            if code == 200 && body.contains(WHOAMI_ANSWERS) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        env.is(
            "node B's proxy answers the domain",
            code == 200 && body.contains(WHOAMI_ANSWERS),
            || format!("status {code}, body {:?}", &body[..body.len().min(200)]),
        );

        env.section("Switch node B's proxy to Caddy (P09.S13)");
        // The image pull and container replacement on B happen inside the
        // request, so it gets minutes, not the default seconds.
        let switched = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{}/proxy", server.id),
                Some(json!({ "proxy_type": "caddy", "confirm": true }).to_string()),
                Duration::from_mins(10),
            )
            .await?;
        env.is(
            "switching node B to Caddy is accepted",
            (200..300).contains(&switched.code()),
            || switched.problem(),
        );
        let switched_result: Value = switched.decode()?;
        env.is(
            "the switch replaced node B's proxy container",
            switched_result["proxy_container_replaced"] == Value::Bool(true),
            || format!("switch answered {switched_result}"),
        );

        env.section("Node B runs Caddy and routes through it");
        let mut names = String::new();
        for _ in 0..30 {
            if let Ok(ps) = env
                .host_exec(&b_container, &[], &["sh", "-c", "docker ps --format '{{.Names}}'"])
                .await
            {
                names = ps.stdout;
                if names.contains("oxploy-caddy") {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        env.is("node B runs oxploy-caddy", names.contains("oxploy-caddy"), || {
            format!("docker ps on node B answered {names:?}")
        });
        env.is("node B no longer runs oxploy-traefik", !names.contains("oxploy-traefik"), || {
            format!("docker ps on node B answered {names:?}")
        });
        let sites_b = format!("{}/caddy/sites", data_dir.display());
        let on_sites_b = env
            .host_exec(
                &b_container,
                &[],
                &["sh", "-c", &format!("grep -rl {host} {sites_b} 2>/dev/null || true")],
            )
            .await;
        env.is(
            "node B's Caddy sites hold the domain",
            on_sites_b
                .as_ref()
                .is_ok_and(|result| result.succeeded() && !result.stdout.trim().is_empty()),
            || match &on_sites_b {
                Err(error) => format!("grep on node B could not run: {error}"),
                Ok(result) => format!("grep answered {:?}", result.output()),
            },
        );
        let mut code = 0;
        let mut body = String::new();
        for _ in 0..30 {
            match http.get(&url).header("host", &host).timeout(Duration::from_secs(10)).send().await
            {
                Ok(response) => {
                    code = response.status().as_u16();
                    body = response.text().await.unwrap_or_default();
                }
                Err(error) => {
                    code = 0;
                    body = error.to_string();
                }
            }
            if code == 200 && body.contains(WHOAMI_ANSWERS) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        // What node B itself says about its Caddy, for the failure message:
        // whether the container stays up, what its logs end with, which
        // ports Docker published for it, and whether it answers from inside.
        let mut caddy_debug = String::new();
        for probe in [
            "docker inspect --format '{{.State.Status}} restarts={{.RestartCount}} error={{.State.Error}}' oxploy-caddy",
            "docker port oxploy-caddy",
            "docker logs oxploy-caddy --tail 30",
            "docker exec oxploy-caddy wget -qO- http://127.0.0.1/ 2>&1 | head -c 200",
        ] {
            match env.host_exec(&b_container, &[], &["sh", "-c", probe]).await {
                Ok(result) => {
                    let _ = writeln!(caddy_debug, "[{probe}] {}", result.stdout.trim());
                    let _ = writeln!(caddy_debug, " (stderr: {})", result.stderr.trim());
                }
                Err(error) => {
                    let _ = writeln!(caddy_debug, "[{probe}] could not run: {error}");
                }
            }
            caddy_debug.push('\n');
        }
        env.is(
            "node B's Caddy answers the domain",
            code == 200 && body.contains(WHOAMI_ANSWERS),
            || {
                format!(
                    "status {code}, body {:?}; on node B: {caddy_debug}",
                    &body[..body.len().min(200)]
                )
            },
        );
        Ok(())
    })
}
