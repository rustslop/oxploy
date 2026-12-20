//! Per-container metrics history (P12.S02).
//!
//! Readings an agent pushes for a container of node B are kept by the
//! panel, answered by the history routes and the fleet, survive the
//! container and the panel restarting, and the history file stays under
//! its cap under a soak of readings.
//!
//! The readings are posted to the ingest route with the server's token, as
//! an agent posts them: one container of node B (a plain container the
//! runner starts there), stopped and started again between two batches.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;
use crate::nodes::Node;

/// The container on node B whose readings are posted.
const BOX: &str = "historybox";

/// The image `BOX` runs from.
const IMAGE: &str = "traefik/whoami:v1.10";

/// The history file's cap in bytes: eight bytes of header and 256 slots of
/// a 228-byte header and 1440 readings of 48 bytes
/// (`oxploy_monitoring::history`).
const CAP_BYTES: u64 = 8 + 256 * (228 + 1440 * 48);

/// Milliseconds since the epoch.
fn now_millis() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis()))
        .unwrap_or(i64::MAX)
}

/// One tick reading the host and a container with `cpu` percent of CPU.
fn tick(at: i64, id: &str, cpu: f64) -> Value {
    json!({
        "host": {
            "timestamp": at,
            "cpu_percent": cpu,
            "cpu_count": 4,
            "memory_total_bytes": 8_000_000_000_u64,
            "memory_used_bytes": 2_000_000_000_u64,
            "disk_total_bytes": 100_000_000_000_u64,
            "disk_used_bytes": 40_000_000_000_u64,
            "uptime_secs": 3600,
            "load_1": 0.5,
            "load_5": 0.4,
            "load_15": 0.3,
        },
        "containers": [{
            "timestamp": at,
            "id": id,
            "name": BOX,
            "cpu_percent": cpu,
            "memory_bytes": 10_000_000,
            "memory_limit_bytes": 1_000_000_000,
            "network_rx_bytes": 1000,
            "network_tx_bytes": 2000,
        }],
    })
}

/// Post one batch of `ticks` as the agent of `server_id` posting with
/// `token` would. Returns the status.
async fn post_batch(env: &Env, server_id: &str, token: &str, ticks: &[Value]) -> u16 {
    let body = json!({
        "protocol": 1,
        "agent_version": "e2e-history",
        "server_id": server_id,
        "ticks": ticks,
    });
    env.http()
        .post(format!("{}/api/v1/agent/servers/{server_id}/metrics", env.url()))
        .header("authorization", format!("Bearer {token}"))
        .json(&body)
        .send()
        .await
        .map_or(0, |answer| answer.status().as_u16())
}

/// The scenario: post readings of one container, read them back and the
/// fleet row, restart the container, soak the history, restart the panel.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();

        env.section("A container of node B");
        let started = crate::docker::start(
            &node_b,
            &crate::docker::Spec {
                run_id: env.run_id().to_owned(),
                role: BOX,
                image: IMAGE,
                env: Vec::new(),
                cmd: Vec::new(),
                privileged: false,
                binds: Vec::new(),
                ports: vec![80],
                network: None,
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        let listed = node_b
            .list_containers(Some(
                bollard::query_parameters::ListContainersOptionsBuilder::default()
                    .all(true)
                    .build(),
            ))
            .await
            .map_err(|error| {
                Failure::new(format!("node B's containers could not be listed: {error}"))
            })?;
        let container = listed
            .iter()
            .find(|one| {
                one.names.as_ref().is_some_and(|names| {
                    names.iter().any(|name| name.trim_start_matches('/') == started.name)
                })
            })
            .ok_or_else(|| Failure::new("the history container was not listed on node B"))?;
        let id = container.id.clone().unwrap_or_default();
        let short: String = id.chars().take(12).collect();
        env.is("the container of node B has an id", !short.is_empty(), || {
            "node B listed no id for it".to_owned()
        });

        env.section("Readings posted as an agent posts them");
        let rotated = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{}/agent/token/rotate", server.id),
                None,
                Duration::from_secs(30),
            )
            .await?;
        let rotated: Value = rotated.decode()?;
        let token = env
            .need("the token the rotate answered", rotated["token"].as_str().map(str::to_owned))?;
        let now = now_millis();
        let first: Vec<Value> =
            (0..5).map(|i| tick(now - 240_000 + i * 60_000, &short, 10.0)).collect();
        let posted = post_batch(env, &server.id, &token, &first).await;
        env.eq("the panel takes the batch", &posted, &200);

        let history = api.get(&format!("servers/{}/containers/{short}/metrics", server.id)).await?;
        let history: Value = history.decode()?;
        let points = history["history"]["points"].as_array().cloned().unwrap_or_default();
        let cpus: Vec<f64> =
            points.iter().filter_map(|point| point["cpu_percent"].as_f64()).collect();
        env.is("the container's readings are answered oldest first", cpus == vec![10.0; 5], || {
            format!("the readings are {cpus:?}")
        });
        let listed_reply = api.get(&format!("servers/{}/containers/metrics", server.id)).await?;
        let listed_reply: Value = listed_reply.decode()?;
        let series = listed_reply["containers"].as_array().cloned().unwrap_or_default();
        let kept = series.iter().any(|one| one["id"] == short && one["points"] == 5);
        env.is("the container is listed with its five readings", kept, || {
            format!("the series listed are {series:?}")
        });
        let fleet = api.get("monitoring/fleet").await?;
        let fleet: Value = fleet.decode()?;
        let row = fleet["servers"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .find(|one| one["server_id"] == server.id)
            .unwrap_or_default();
        let reporting = row["source"] == "agent"
            && row["reporting"] == true
            && row["cpu_percent"].as_f64().is_some_and(|cpu| cpu > 0.0);
        env.is("the fleet row of the server reports the agent's figures", reporting, || {
            format!("its fleet row is {row}")
        });

        env.section("The soak stays under the cap");
        // Five thousand readings of the same container, in batches of the
        // 500 the protocol allows: a ring of 1440 is kept, the file never
        // grows past its cap.
        let mut soak_status = 0;
        for batch in 0..10 {
            let base = now - 6_000_000 + i64::from(batch * 500) * 1000;
            let ticks: Vec<Value> =
                (0..500).map(|i| tick(base + i64::from(i) * 1000, &short, 20.0)).collect();
            soak_status = post_batch(env, &server.id, &token, &ticks).await;
            if soak_status != 200 {
                break;
            }
        }
        env.eq("every soak batch is taken", &soak_status, &200);
        let dir = env.work_dir().join("data").join("metrics-history");
        let stored: u64 = std::fs::read_dir(&dir).map_or(0, |entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| entry.metadata().ok())
                .map(|meta| meta.len())
                .sum()
        });
        env.is("the history files stay under the cap", stored <= CAP_BYTES, || {
            format!("they hold {stored} bytes, the cap is {CAP_BYTES}")
        });

        env.section("The container and the panel restart");
        node_b
            .stop_container(&started.name, None::<bollard::query_parameters::StopContainerOptions>)
            .await
            .map_err(|error| {
                Failure::new(format!("the container could not be stopped: {error}"))
            })?;
        node_b
            .start_container(
                &started.name,
                None::<bollard::query_parameters::StartContainerOptions>,
            )
            .await
            .map_err(|error| {
                Failure::new(format!("the container could not be started again: {error}"))
            })?;
        let after_restart =
            post_batch(env, &server.id, &token, &[tick(now_millis(), &short, 30.0)]).await;
        env.eq("a reading after the container restart is taken", &after_restart, &200);
        let killed = env.kill_server().await;
        env.is("the panel is killed for its restart", killed, || "no panel was running".to_owned());
        env.restart_server().await?;
        let api = env.api()?;
        let history = api.get(&format!("servers/{}/containers/{short}/metrics", server.id)).await?;
        let history: Value = history.decode()?;
        let points = history["history"]["points"].as_array().cloned().unwrap_or_default();
        let saw_thirty = points.iter().any(|point| point["cpu_percent"] == 30.0);
        env.is("the history survives the panel restart", saw_thirty, || {
            format!("{} readings are answered, none at the post-restart figure", points.len())
        });
        Ok(())
    })
}
