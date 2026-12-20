//! Network policies across nodes (P21.S05, MSH-011).
//!
//! A service on node B publishes port 80 across the test network. An allow
//! rule lets the flow through, a deny rule blocks it, removing the deny
//! restores access, and the test endpoint explains the same decisions.
//! Enforcement lands on the target server through its host firewall.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;
use crate::nodes::Node;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

async fn decide(api: &crate::api::ApiClient, source: &str) -> Result<bool, crate::E2eError> {
    let answer = api
        .post(
            "network-policies/test",
            json!({ "flow": {
                "service": "web", "protocol": "tcp", "port": 80,
                "source": source, "destination": "10.99.0.2"
            }}),
        )
        .await?;
    Ok(body_of(&answer.body)["allowed"].as_bool().unwrap_or(false))
}

/// One real HTTP request from the panel host (node A) to the service on node
/// B. A dropped packet times out and reads as unreachable.
fn web_answers(address: IpAddr) -> bool {
    let target = SocketAddr::new(address, 80);
    let Ok(mut stream) = TcpStream::connect_timeout(&target, Duration::from_secs(3)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    if stream
        .write_all(b"GET / HTTP/1.0\r\nHost: netpol.e2e.test\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buffer = [0_u8; 64];
    stream.read(&mut buffer).is_ok_and(|read| read > 0 && buffer[..read].starts_with(b"HTTP/"))
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();

        env.section("A service on node B answers across nodes before any policy");
        // nginx runs in node B's outer network namespace (NetworkMode host on
        // node B's inner daemon), listening on node B's test-network port 80.
        crate::docker::ensure_image(&node_b, "nginx:1.29").await?;
        let web_name = format!("oxploy-e2e-{}-netpol-web", env.run_id());
        let web_body = bollard::models::ContainerCreateBody {
            image: Some("nginx:1.29".to_owned()),
            labels: Some(std::collections::HashMap::from([(
                crate::docker::RUN_LABEL.to_owned(),
                env.run_id().to_owned(),
            )])),
            host_config: Some(bollard::models::HostConfig {
                network_mode: Some("host".to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let options = bollard::query_parameters::CreateContainerOptionsBuilder::default()
            .name(&web_name)
            .build();
        let created = node_b.create_container(Some(options), web_body).await.map_err(|error| {
            Failure::new(format!("starting the web service on node B: {error}"))
        })?;
        node_b
            .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
            .await
            .map_err(|error| {
                Failure::new(format!("starting the web service on node B: {error}"))
            })?;
        let mut ready = false;
        for _ in 0..30 {
            if web_answers(server.address) {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        env.is("the web service on node B answers across nodes before any policy", ready, || {
            format!("nothing answered on {}:80", server.address)
        });

        env.section("Allow rule: the allowed flow works across nodes");
        let allow = api
            .post(
                "network-policies",
                json!({
                    "service": "web", "server_id": server.id, "action": "allow",
                    "protocol": "tcp", "port": 80, "service_port": 80
                }),
            )
            .await?;
        env.eq("the allow rule is stored and enforced", &allow.code(), &200);
        env.is("the test endpoint allows the flow", decide(&api, "10.99.0.5").await?, || {
            "the allow rule did not decide".to_owned()
        });
        env.is(
            "an HTTP request from node A reaches the service on node B",
            web_answers(server.address),
            || format!("{}:80 did not answer with the allow rule", server.address),
        );

        env.section("Deny rule blocks the flow, winning over the allow");
        let deny = api
            .post(
                "network-policies",
                json!({
                    "service": "web", "server_id": server.id, "action": "deny",
                    "protocol": "tcp", "port": 80, "service_port": 80
                }),
            )
            .await?;
        env.eq("the deny rule is stored and enforced", &deny.code(), &200);
        let deny_id = body_of(&deny.body)["id"].as_str().unwrap_or_default().to_owned();
        env.is("the denied flow is blocked across nodes", !web_answers(server.address), || {
            format!("{}:80 still answered with the deny rule", server.address)
        });
        env.is("the test endpoint blocks the flow", !decide(&api, "10.99.0.9").await?, || {
            "the deny rule did not decide".to_owned()
        });

        env.section("Removing the deny restores the allowed flow");
        let removed = api.delete(&format!("network-policies/{deny_id}?confirm=true")).await?;
        env.eq("the deny rule is removed", &removed.code(), &200);
        env.is("an HTTP request reaches the service again", web_answers(server.address), || {
            format!("{}:80 did not answer after removing the deny", server.address)
        });
        env.is("the test endpoint allows the flow again", decide(&api, "10.99.0.9").await?, || {
            "access was not restored".to_owned()
        });

        env.section("Removing the last policy restores default access");
        let allow_id = body_of(&allow.body)["id"].as_str().unwrap_or_default().to_owned();
        let removed_allow =
            api.delete(&format!("network-policies/{allow_id}?confirm=true")).await?;
        env.eq("the allow rule is removed", &removed_allow.code(), &200);
        env.is(
            "an HTTP request still reaches the service with no policy table left",
            web_answers(server.address),
            || format!("{}:80 did not answer after removing every policy", server.address),
        );
        Ok(())
    })
}
