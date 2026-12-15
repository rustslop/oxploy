//! The metrics agent on node B (P12.S01).
//!
//! The panel's agent binary, run against node B's daemon with a token the
//! panel issued, pushes host and container readings the panel answers at
//! `GET /servers/{id}/metrics`; stopping the panel for five minutes loses
//! no reading, because the agent buffers them and sends the backlog when
//! the panel is back; and a revoked token gets 401.
//!
//! The agent runs first as a process the runner starts, reading node B
//! through its Docker daemon, which proves the agent, its token and the
//! panel ingest. Then the panel installs it as a container on node B
//! through ServerContext (install, upgrade, remove): the harness builds
//! the agent image from the binary beside the runner on the daemon of
//! node B, and names the panel by the host gateway address (OBS-007).

use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::time::sleep;

use super::steps::{WHOAMI, container_network_gateway, ensure_agent_image};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;
use crate::nodes::Node;

/// The service the harness puts on node B itself, as in `two_node_smoke`:
/// the agent has a container of node B to read.
const SEED: &str = "oxploy-seed";

/// How long the panel is stopped, in seconds: the acceptance's five minutes.
const PANEL_DOWN_SECS: u64 = 310;

/// The agent's reading interval in the scenario, in seconds: the shortest
/// it is given, so the backlog of the stop is a few hundred ticks.
const INTERVAL_SECS: &str = "2";

/// Milliseconds since the epoch, as a tick timestamp carries.
fn now_millis() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis()))
        .unwrap_or(i64::MAX)
}

/// The answer of `GET /servers/{id}/metrics`, where the panel answers.
async fn metrics_of(api: &ApiClient, server_id: &str) -> Option<Value> {
    let answer = api.get(&format!("servers/{server_id}/metrics")).await.ok()?;
    (answer.code() == 200).then(|| answer.decode::<Value>().ok()).flatten()
}

/// Whether `answer` is the agent's: source `agent` with a host reading that
/// carries memory figures.
fn from_agent(answer: &Value) -> bool {
    answer["source"] == "agent"
        && answer["metrics"]["host"]["memory_total_bytes"].as_u64().is_some_and(|total| total > 0)
}

/// The host reading timestamps of `answer`, oldest first.
fn host_timestamps(answer: &Value) -> Vec<i64> {
    answer["metrics"]["history"].as_array().map_or_else(Vec::new, |history| {
        history.iter().filter_map(|sample| sample["timestamp"].as_i64()).collect()
    })
}

/// The scenario: issue a token, run the agent against node B, stop the
/// panel, bring it back, revoke the token.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();

        env.section("A container on node B for the agent to read");
        crate::docker::init_swarm(&node_b, server.address).await?;
        crate::docker::create_service(&node_b, SEED, WHOAMI).await?;
        let running = env
            .wait_for(20, Duration::from_secs(2), || async {
                crate::docker::service(&node_b, SEED)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|service| service.replicas() == "1/1")
            })
            .await;
        env.is("a task of the seed service runs on node B", running, || {
            "the seed service never reached 1/1".to_owned()
        });

        env.section("A token for the agent");
        let rotated = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{}/agent/token/rotate", server.id),
                None,
                Duration::from_secs(30),
            )
            .await?;
        let rotated: Value = rotated.decode()?;
        let token = env.need(
            "the token the rotate answered",
            rotated["token"].as_str().filter(|token| token.starts_with("oag_")).map(str::to_owned),
        )?;

        env.section("The agent");
        let agent_bin = std::env::current_exe()
            .map_err(|error| {
                Failure::new(format!("cannot tell where the runner was built: {error}"))
            })?
            .parent()
            .map(|dir| dir.join("oxploy-agent"))
            .ok_or_else(|| Failure::new("the runner has no directory"))?;
        if !agent_bin.is_file() {
            return Err(env.abort(format!(
                "there is no agent binary at {}; the e2e recipe builds it beside the runner",
                agent_bin.display()
            )));
        }
        let buffer_dir = env.work_dir().join("agent-buffer");
        std::fs::create_dir_all(&buffer_dir)?;
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(env.work_dir().join("agent.log"))?;
        let err = log.try_clone()?;
        let mut agent = Command::new(&agent_bin)
            .env("DOCKER_HOST", format!("tcp://{}:2375", server.address))
            .env("OXPLOY_AGENT_PANEL_URL", env.url())
            .env("OXPLOY_AGENT_SERVER_ID", &server.id)
            .env("OXPLOY_AGENT_TOKEN", &token)
            .env("OXPLOY_AGENT_INTERVAL_SECS", INTERVAL_SECS)
            .env("OXPLOY_AGENT_BUFFER_DIR", &buffer_dir)
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(err))
            .kill_on_drop(true)
            .spawn()?;

        // The acceptance's minute: node B's CPU and memory reach the panel.
        let arrived = env
            .wait_for(30, Duration::from_secs(2), || async {
                metrics_of(&api, &server.id).await.as_ref().is_some_and(from_agent)
            })
            .await;
        let shown = metrics_of(&api, &server.id).await.unwrap_or_default();
        env.is("the agent's CPU and memory reach the panel within 60 seconds", arrived, || {
            format!("the metrics source is {}", shown["source"])
        });
        let host = &shown["metrics"]["host"];
        let figures = host["memory_total_bytes"].as_u64().unwrap_or(0) > 0
            && host["cpu_percent"].as_f64().is_some();
        env.is("the host reading carries CPU and memory figures", figures, || {
            format!("the host reading is {host}")
        });
        let containers = shown["metrics"]["containers"].as_array().cloned().unwrap_or_default();
        let seed_read = containers
            .iter()
            .any(|reading| reading["name"].as_str().is_some_and(|name| name.contains("seed")));
        env.is("a container of node B is among the readings", seed_read, || {
            format!("the containers read are {containers:?}")
        });
        let leaked = std::fs::read_to_string(env.work_dir().join("agent.log"))
            .unwrap_or_default()
            .contains(&token);
        env.is("the agent's token is not in its log", !leaked, || {
            "the token is in the agent log".to_owned()
        });

        env.section("The panel stops for five minutes");
        let stopped_at = now_millis();
        let killed = env.kill_server().await;
        env.is("the panel is killed", killed, || "no panel was running".to_owned());
        sleep(Duration::from_secs(PANEL_DOWN_SECS)).await;
        let restarted_at = now_millis();
        env.restart_server().await?;
        let api = env.api()?;
        // The backlog arrives after the restart: a reading stamped inside
        // the stop, which only the agent's buffer can explain, is back in
        // the panel's history, and readings keep coming after it.
        let buffered = env
            .wait_for(60, Duration::from_secs(2), || async {
                let Some(answer) = metrics_of(&api, &server.id).await else { return false };
                host_timestamps(&answer)
                    .iter()
                    .any(|stamp| *stamp > stopped_at && *stamp < restarted_at)
            })
            .await;
        env.is("no reading is lost while the panel is stopped for five minutes", buffered, || {
            "no reading stamped inside the stop arrived after the restart".to_owned()
        });
        let after = metrics_of(&api, &server.id).await.unwrap_or_default();
        let latest = host_timestamps(&after).last().copied().unwrap_or(0);
        env.is("readings keep arriving after the backlog", latest >= restarted_at, || {
            format!("the newest reading is stamped {latest}, the restart {restarted_at}")
        });

        env.section("The token is revoked");
        let _ = agent.kill().await;
        let revoked = api
            .post(&format!("servers/{}/agent/token/revoke", server.id), json!({ "confirm": true }))
            .await?;
        env.eq("the token is revoked", &revoked.code(), &200);
        let body = json!({
            "protocol": 1,
            "agent_version": "e2e",
            "server_id": server.id,
            "ticks": [],
        });
        let pushed = env
            .http()
            .post(format!("{}/api/v1/agent/servers/{}/metrics", env.url(), server.id))
            .header("authorization", format!("Bearer {token}"))
            .json(&body)
            .send()
            .await
            .map_err(|error| Failure::new(format!("the ingest ask could not be sent: {error}")))?;
        env.eq("a revoked token gets 401", &pushed.status().as_u16(), &401);

        env.section("The agent installed on node B through the panel (OBS-007)");
        ensure_agent_image(&node_b, &agent_bin).await?;
        env.is(
            "node B holds the agent image",
            node_b.inspect_image("oxploy-e2e-agent:latest").await.is_ok(),
            || "the built agent image is not on node B".to_owned(),
        );
        let remote_name = env.need("node B container name", env.remote_container())?;
        let gateway = container_network_gateway(env, &remote_name).await?;
        let panel_port: u16 =
            env.url().rsplit(':').next().and_then(|port| port.parse().ok()).unwrap_or(0);
        let panel_url = format!("http://{gateway}:{panel_port}");
        let installed_at = now_millis();
        let install = api
            .post(
                &format!("servers/{}/agent/install", server.id),
                json!({ "panel_url": panel_url, "interval_secs": 2 }),
            )
            .await?;
        let installed: Value = install.decode()?;
        env.is(
            "the install starts a running agent container",
            installed["container"]["running"] == true
                && installed["container"]["name"] == "oxploy-agent",
            || format!("the answer is {installed}"),
        );
        env.is(
            "the install answers with a token",
            installed["token"].as_str().is_some_and(|token| token.starts_with("oag_")),
            || format!("the answer is {installed}"),
        );
        let shown = node_b
            .inspect_container(
                "oxploy-agent",
                None::<bollard::query_parameters::InspectContainerOptions>,
            )
            .await
            .ok();
        let shown_env = shown
            .as_ref()
            .and_then(|found| found.config.as_ref())
            .and_then(|config| config.env.clone())
            .unwrap_or_default()
            .join("\n");
        let shown_binds = shown
            .as_ref()
            .and_then(|found| found.host_config.as_ref())
            .and_then(|host| host.binds.clone())
            .unwrap_or_default()
            .join("\n");
        let first_id = shown.as_ref().and_then(|found| found.id.clone()).unwrap_or_default();
        env.is(
            "node B holds the agent container with its settings and buffer",
            shown.as_ref().and_then(|found| found.state.as_ref()).and_then(|state| state.running)
                == Some(true)
                && shown_env.contains(&format!("OXPLOY_AGENT_PANEL_URL={panel_url}"))
                && shown_env.contains(&format!("OXPLOY_AGENT_SERVER_ID={}", server.id))
                && shown_binds.contains("oxploy-agent:/var/lib/oxploy-agent"),
            || format!("env: {shown_env}; binds: {shown_binds}"),
        );
        env.is(
            "the buffer volume is on node B",
            node_b.inspect_volume("oxploy-agent").await.is_ok(),
            || "no oxploy-agent volume names".to_owned(),
        );
        if env.panel_externally_bound() {
            // The panel listens where other machines reach it, so the
            // container agent can push: a reading stamped after the
            // install is the container's, the runner process being dead.
            let pushed = env
                .wait_for(30, Duration::from_secs(2), || async {
                    metrics_of(&api, &server.id).await.as_ref().is_some_and(|answer| {
                        host_timestamps(answer).iter().any(|stamp| *stamp > installed_at)
                    })
                })
                .await;
            env.is("the installed agent pushes readings to the panel", pushed, || {
                "no reading stamped after the install arrived".to_owned()
            });
        }
        let upgraded = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{}/agent/upgrade", server.id),
                None,
                Duration::from_secs(60),
            )
            .await?;
        let upgraded: Value = upgraded.decode()?;
        env.is(
            "the upgrade replaces the agent container",
            upgraded["container"]["running"] == true
                && upgraded["message"].as_str().is_some_and(|message| message.contains("replaced")),
            || format!("the answer is {upgraded}"),
        );
        let after_upgrade = node_b
            .inspect_container(
                "oxploy-agent",
                None::<bollard::query_parameters::InspectContainerOptions>,
            )
            .await
            .ok();
        let second_id =
            after_upgrade.as_ref().and_then(|found| found.id.clone()).unwrap_or_default();
        env.is(
            "the upgraded container is a new one, still on node B",
            !second_id.is_empty() && second_id != first_id,
            || format!("first {first_id}, then {second_id}"),
        );
        let removed = api.delete(&format!("servers/{}/agent?confirm=true", server.id)).await?;
        let removed: Value = removed.decode()?;
        env.is(
            "the removal takes the agent off the server",
            removed["message"].as_str().is_some_and(|message| message.contains("were removed")),
            || format!("the answer is {removed}"),
        );
        env.is(
            "no agent container is left on node B",
            node_b
                .inspect_container(
                    "oxploy-agent",
                    None::<bollard::query_parameters::InspectContainerOptions>,
                )
                .await
                .is_err(),
            || "oxploy-agent is still on node B".to_owned(),
        );
        env.is(
            "no buffer volume is left on node B",
            node_b.inspect_volume("oxploy-agent").await.is_err(),
            || "the oxploy-agent volume is still on node B".to_owned(),
        );
        Ok(())
    })
}
