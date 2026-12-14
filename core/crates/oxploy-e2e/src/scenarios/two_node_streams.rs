//! Docker tools, WebSocket logs, stats and container terminal for a
//! container on node B (P03.S04): every stream resolves node B and
//! closing a socket frees its tunnel for the next connection.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt, future::BoxFuture};
use tokio_tungstenite::tungstenite::Message;

use super::steps::{self, DB_PASSWORD, WHOAMI, project};
use crate::Failure;
use crate::api::{CreateApplication, CreateDatabase, DatabaseKind, Source};
use crate::env::Env;
use crate::nodes::Node;

/// The database's name on node B, for the terminal check.
const DB_NAME: &str = "pgstreams";

/// Connect a WebSocket to `url` with the session cookie, send `send` when
/// given, and collect text until it holds `needle` or the time runs out.
/// Returns everything received. The socket is closed before returning.
async fn ws_until(
    url: &str,
    cookie: &str,
    send: Option<&str>,
    needle: &str,
    wait: Duration,
) -> Result<String, String> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

    let mut request = url.into_client_request().map_err(|error| error.to_string())?;
    request.headers_mut().insert("cookie", http::HeaderValue::from_str(cookie).map_err(|error| error.to_string())?);
    let (mut socket, _response) = tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::connect_async(request))
        .await
        .map_err(|_| String::from("the WebSocket handshake timed out"))?
        .map_err(|error| error.to_string())?;
    if let Some(text) = send {
        socket.send(Message::Text(text.to_owned().into())).await.map_err(|error| error.to_string())?;
    }
    let deadline = tokio::time::Instant::now() + wait;
    let mut received = String::new();
    while !received.contains(needle) {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, socket.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => received.push_str(&text),
            Ok(Some(Ok(Message::Binary(bytes)))) => received.push_str(&String::from_utf8_lossy(&bytes)),
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(error))) => return Err(format!("the socket failed: {error}; received {received:?}")),
            Ok(None) => break,
            Err(_) => break,
        }
    }
    let _ = socket.close(None).await;
    Ok(received)
}

/// Whether node B's daemon holds `service` running 1/1.
async fn running_on_b(env: &Env, service: &str) -> bool {
    let Ok(node_b) = env.node(Node::B) else { return false };
    crate::docker::service(node_b, service)
        .await
        .ok()
        .flatten()
        .is_some_and(|service| service.replicas() == "1/1")
}

/// Ask whoami for a request through a throwaway client on node B's network,
/// so its log gains the request line the stream must deliver. Returns what
/// the client printed, whose first line is whoami's own answer.
async fn ping_whoami(env: &Env, service: &str) -> String {
    let b_container = env.remote_container().unwrap_or_default();
    let cmd = format!("docker run --rm --network oxploy-network busybox:1.37 wget -qO- http://{service}/ 2>&1 || true");
    env.host_exec(&b_container, &[], &["sh", "-c", &cmd])
        .await
        .map_or_else(|error| format!("ping could not run: {error}"), |result| result.output())
}

/// The scenario: tools and streams against containers on node B.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        crate::docker::init_swarm(&node_b, server.address).await?;
        let project = project(env, &api, "two-node-streams").await?;
        let cookie = env.need("the session cookie", api.cookie_header())?;

        env.section("An application on node B");
        let app = steps::App {
            id: env.need_id(
                "application id",
                api.create_application(&CreateApplication {
                    name: "streamapp".to_owned(),
                    project_id: project.clone(),
                    server_id: Some(server.id.clone()),
                    source_type: Some(Source::Docker),
                    docker_image: Some(WHOAMI.to_owned()),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "streamapp".to_owned(),
        };
        let status = steps::deploy(env, &api, &app).await?;
        let tail = steps::log_tail(env, &app.id);
        env.is("the application on node B deploys", status == "done", || format!("ended {status}: {tail}"));
        let service = app.service();
        let running = env.wait_for(30, Duration::from_secs(2), || running_on_b(env, &service)).await;
        env.is("its task runs on node B", running, || String::from("no 1/1 task on node B within a minute"));
        env.assert_only_on(&service, Node::B).await?;
        let container = env.need(
            "the task container id on node B",
            crate::docker::container_id(&node_b, &service).await.ok().flatten(),
        )?;

        env.section("Docker tools take a server");
        let on_b = api.get(&format!("docker/containers?server_id={}", server.id)).await?;
        env.eq("listing containers on node B is answered", &on_b.code(), &200);
        env.is(
            "the container list of node B holds the task",
            on_b.body.contains(&service),
            || format!("the list does not name {service}"),
        );
        let local = api.get("docker/containers").await?;
        env.is(
            "the local container list does not hold the task",
            !local.body.contains(&service),
            || format!("the local list names {service} too"),
        );
        let inspected = api.get(&format!("docker/container/{container}?server_id={}", server.id)).await?;
        env.eq("inspecting the container on node B is answered", &inspected.code(), &200);
        let images = api.get(&format!("docker/images?server_id={}", server.id)).await?;
        env.is(
            "the image list of node B holds whoami",
            images.code() == 200 && images.body.contains("whoami"),
            || format!("status {} without whoami", images.code()),
        );
        let networks = api.get(&format!("docker/networks?server_id={}", server.id)).await?;
        env.is(
            "the network list of node B holds oxploy-network",
            networks.code() == 200 && networks.body.contains("oxploy-network"),
            || format!("status {} without oxploy-network", networks.code()),
        );
        let volumes = api.get(&format!("docker/volumes?server_id={}", server.id)).await?;
        env.eq("listing volumes on node B is answered", &volumes.code(), &200);

        env.section("WebSocket logs from node B");
        // whoami logs each request, and its image has no shell to make one with:
        // ask it through a throwaway client on node B's own network.

        let logs_url = api.ws_url(&format!("ws/docker-container-logs/{container}?server_id={}", server.id))?;
        let pong = ping_whoami(env, &service).await;
        env.is("a request to the application on node B answers", pong.contains("Hostname:"), || format!("the client printed {:?}", &pong[..pong.len().min(200)]));
        let logs = ws_until(&logs_url, &cookie, None, "\"GET / HTTP/1.1\"", Duration::from_secs(60)).await;
        env.is(
            "container logs stream from node B",
            logs.as_ref().is_ok_and(|text| text.contains("\"GET / HTTP/1.1\"")),
            || match &logs {
                Err(error) => error.clone(),
                Ok(text) => format!("received {:?}", &text[..text.len().min(200)]),
            },
        );
        // Closing the first socket freed its tunnel: a second connection streams again.
        let pong = ping_whoami(env, &service).await;
        env.is("a request to the application on node B answers", pong.contains("Hostname:"), || format!("the client printed {:?}", &pong[..pong.len().min(200)]));
        let again = ws_until(&logs_url, &cookie, None, "\"GET / HTTP/1.1\"", Duration::from_secs(60)).await;
        env.is(
            "logs stream again after the first socket closed",
            again.as_ref().is_ok_and(|text| text.contains("\"GET / HTTP/1.1\"")),
            || match &again {
                Err(error) => error.clone(),
                Ok(text) => format!("received {:?}", &text[..text.len().min(200)]),
            },
        );

        env.section("WebSocket stats from node B");
        let stats_url = api.ws_url(&format!("ws/listen-docker-stats-monitoring/{container}?server_id={}", server.id))?;
        let stats = ws_until(&stats_url, &cookie, None, "cpu_stats", Duration::from_secs(60)).await;
        env.is(
            "container stats stream from node B",
            stats.as_ref().is_ok_and(|text| text.contains("cpu_stats") || text.contains("memory_stats")),
            || match &stats {
                Err(error) => error.clone(),
                Ok(text) => format!("received {:?}", &text[..text.len().min(200)]),
            },
        );

        env.section("A container terminal on node B");
        // Postgres carries a shell; whoami does not. The terminal exec runs there.
        let environment = env.need_id(
            "environment id",
            async {
                Ok::<_, crate::E2eError>(
                    api.environments(&project).await?.data.into_iter().next().map_or_default(|e| e.id),
                )
            }
            .await,
        )?;
        let _postgres = steps::deploy_database(
            env,
            &api,
            DatabaseKind::Postgres,
            &CreateDatabase {
                name: DB_NAME.to_owned(),
                app_name: DB_NAME.to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: environment,
                server_id: Some(server.id.clone()),
                ..CreateDatabase::default()
            },
        )
        .await?;
        let ready = env.wait_for(40, Duration::from_secs(3), || steps::pg_ready_on(env, Node::B, DB_NAME)).await;
        env.is("the database on node B takes a connection", ready, || String::from("psql on node B did not answer within 2 minutes"));
        let db_container = env.need(
            "the database container id on node B",
            crate::docker::container_id(&node_b, DB_NAME).await.ok().flatten(),
        )?;
        let terminal_url = api.ws_url(&format!("ws/docker-container-terminal/{db_container}?server_id={}", server.id))?;
        let execed = ws_until(&terminal_url, &cookie, Some("echo hello-terminal-b\n"), "hello-terminal-b", Duration::from_secs(60)).await;
        env.is(
            "an interactive exec on node B answers",
            execed.as_ref().is_ok_and(|text| text.contains("hello-terminal-b")),
            || match &execed {
                Err(error) => error.clone(),
                Ok(text) => format!("received {:?}", &text[..text.len().min(200)]),
            },
        );
        let health = api.health().await;
        env.is("the server still answers after every socket closed", health.is_ok(), || String::from("health check failed"));
        Ok(())
    })
}
