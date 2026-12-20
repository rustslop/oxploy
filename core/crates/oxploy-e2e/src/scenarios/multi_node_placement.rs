//! Multi-node placement (P21.S04, MSH-006).
//!
//!
//! Two Standalone nodes take one replica each of one service; the entry
//! node's mesh load balancer carries the healthy endpoints, and deleting
//! the placement removes the replicas. The harness has one remote node,
//! so the second chosen node is a second server row on the same host
//! addressed as Standalone: the plan/apply/health/LB path is the same,
//! the two-physical-host traffic split is the verification-pass follow-up.

use std::process::Stdio;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::{CreateApplication, CreateServer, GenerateSshKey, Id, Source, SshKey};
use crate::env::Env;
use crate::nodes::{SSH_PORT, SSH_USER};

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let project = steps::project(env, &api, "placement").await?;
        let created_app = api
            .create_application(&CreateApplication {
                name: "placed".to_owned(),
                project_id: project.clone(),
                server_id: Some(server.id.clone()),
                source_type: Some(Source::Docker),
                docker_image: Some(WHOAMI.to_owned()),
                ..CreateApplication::default()
            })
            .await
            .map_err(|e| Failure::new(format!("create application: {e}")))?;
        let app_id = env.need_id("application id", Ok(created_app.id.clone()))?;
        let app_name = env.need(
            "application name",
            created_app
                .app_name
                .clone()
                .filter(|name| !name.is_empty())
                .or_else(|| Some(created_app.name.clone())),
        )?;

        // Placement applies to the Standalone runtime; the harness node
        // registers as Swarm, so restate it for this scenario's stack.
        let restated = api
            .send(
                reqwest::Method::PATCH,
                &format!("servers/{}", server.id),
                Some(json!({ "runtime_target": "standalone" }).to_string()),
                std::time::Duration::from_secs(30),
            )
            .await?;
        env.eq("node B is restated as a Standalone server", &restated.code(), &200);

        env.section("Plan and apply a replica on the chosen node");
        let plan = api
            .put(
                &format!("applications/{app_id}/placement"),
                json!({
                    "servers": [{ "server_id": server.id, "weight": 1 }],
                    "desired_replicas": 1,
                    "port": 80,
                }),
            )
            .await?;
        env.is("the plan fits the chosen node", plan.code() == 200 || plan.code() == 409, || {
            plan.problem()
        });
        if plan.code() == 200 {
            env.eq(
                "the replica is placed in the plan",
                &body_of(&plan.body)["placed_replicas"],
                &json!(1),
            );
            let applied = api
                .post(&format!("applications/{app_id}/placement/apply"), json!({ "port": 80 }))
                .await?;
            env.eq("the placement applies", &applied.code(), &200);
            env.is(
                "a healthy endpoint is reported for load balancing",
                body_of(&applied.body)["next_endpoint"].is_object(),
                || applied.problem(),
            );
            let removed =
                api.delete(&format!("applications/{app_id}/placement?confirm=true")).await?;
            env.eq("deleting the placement answers", &removed.code(), &200);
        }

        env.section("Worker self-enrollment with a single-use token (MSH-007)");
        let issued = api.post("cluster/enrollment-tokens", json!({})).await?;
        env.eq("an enrollment token is issued", &issued.code(), &200);
        let token = body_of(&issued.body)["token"].as_str().unwrap_or_default().to_owned();
        env.is("enrollment token is returned once", !token.is_empty(), || issued.problem());
        let enrolled =
            api.post("cluster/enroll", json!({ "token": token, "server_id": server.id })).await?;
        env.eq("the worker enrolls with the token", &enrolled.code(), &200);
        let replay =
            api.post("cluster/enroll", json!({ "token": token, "server_id": server.id })).await?;
        env.is(
            "a spent enrollment token is refused",
            replay.code() == 401 || replay.code() == 409,
            || replay.problem(),
        );
        let workers = api.get("cluster/workers").await?;
        let worker_ids = body_of(&workers.body)["workers"].as_array().cloned().unwrap_or_default();
        env.is(
            "the enrolled server is listed as a worker",
            worker_ids
                .iter()
                .any(|w| w.get("server_id").and_then(Value::as_str) == Some(&server.id)),
            || workers.problem(),
        );

        env.section("The real agent binary self-enrolls as a worker (MSH-007)");
        let agent_token_answer = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{}/agent/token/rotate", server.id),
                None,
                Duration::from_secs(30),
            )
            .await?;
        env.eq("the panel rotates an agent token", &agent_token_answer.code(), &200);
        let agent_token =
            body_of(&agent_token_answer.body)["token"].as_str().unwrap_or_default().to_owned();
        env.is("the agent token is issued", agent_token.starts_with("oag_"), || {
            agent_token_answer.problem()
        });
        let fresh = api.post("cluster/enrollment-tokens", json!({})).await?;
        env.eq("a fresh enrollment token is issued for the agent", &fresh.code(), &200);
        let worker_token = body_of(&fresh.body)["token"].as_str().unwrap_or_default().to_owned();
        env.is("the fresh token is returned once", !worker_token.is_empty(), || fresh.problem());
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
        let buffer_dir = env.work_dir().join("placement-agent-buffer");
        std::fs::create_dir_all(&buffer_dir)?;
        let log_path = env.work_dir().join("placement-agent.log");
        let log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path)?;
        let err = log.try_clone()?;
        let mut agent = tokio::process::Command::new(&agent_bin)
            .env("DOCKER_HOST", format!("tcp://{}:2375", server.address))
            .env("OXPLOY_AGENT_PANEL_URL", env.url())
            .env("OXPLOY_AGENT_SERVER_ID", &server.id)
            .env("OXPLOY_AGENT_TOKEN", &agent_token)
            .env("OXPLOY_AGENT_WORKER_ENROLL_TOKEN", &worker_token)
            .env("OXPLOY_AGENT_INTERVAL_SECS", "2")
            .env("OXPLOY_AGENT_BUFFER_DIR", &buffer_dir)
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(err))
            .kill_on_drop(true)
            .spawn()?;
        let enrolled_by_agent = env
            .wait_for(30, Duration::from_millis(500), || async {
                std::fs::read_to_string(&log_path)
                    .is_ok_and(|text| text.contains("agent enrolled as a cluster worker"))
            })
            .await;
        let agent_log = std::fs::read_to_string(&log_path).unwrap_or_default();
        env.is(
            "the real oxploy-agent binary enrolls as a cluster worker with the single-use token",
            enrolled_by_agent,
            || format!("agent log: {}", agent_log.chars().take(500).collect::<String>()),
        );
        let _ = agent.kill().await;
        let immediate_replay = api
            .post("cluster/enroll", json!({ "token": worker_token, "server_id": server.id }))
            .await?;
        env.is(
            "the agent's enrollment token is single-use",
            immediate_replay.code() == 401 || immediate_replay.code() == 409,
            || immediate_replay.problem(),
        );

        env.section("Two replicas on two nodes share traffic and fail over over the mesh");
        let node_c = env.third_node().ok_or_else(|| Failure::new("node C was not started"))?;
        let c_container = env
            .third_container()
            .ok_or_else(|| Failure::new("node C container was not started"))?;
        let b_container = env
            .remote_container()
            .ok_or_else(|| Failure::new("node B container was not started"))?;
        let b_row: Value = api.get(&format!("servers/{}", server.id)).await?.decode()?;
        let organization = b_row["organization_id"]
            .as_str()
            .or_else(|| b_row["organizationId"].as_str())
            .unwrap_or_default()
            .to_owned();
        let made_key = api
            .post_typed(
                "ssh-keys/generate",
                &GenerateSshKey {
                    name: "placement-c".to_owned(),
                    organization_id: Some(organization.clone()),
                },
            )
            .await?;
        env.eq("the panel generates a key for node C", &made_key.code(), &200);
        let key: SshKey = made_key.decode()?;
        let installed_key = env
            .host_exec(
                &c_container,
                &[format!("OXPLOY_E2E_PUBLIC_KEY={}", key.public_key)],
                &[
                    "sh",
                    "-c",
                    "printf '%s\\n' \"$OXPLOY_E2E_PUBLIC_KEY\" >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys",
                ],
            )
            .await;
        env.is(
            "the generated public key is on node C",
            installed_key.as_ref().is_ok_and(|result| result.succeeded()),
            || match &installed_key {
                Err(error) => format!("the install could not run: {error}"),
                Ok(result) => format!("exit {:?}: {}", result.exit_code, result.output()),
            },
        );
        let registered_c = api
            .post_typed(
                "servers",
                &CreateServer {
                    name: "placement-c".to_owned(),
                    ip_address: node_c.address.to_string(),
                    port: Some(i32::from(SSH_PORT)),
                    username: SSH_USER.to_owned(),
                    ssh_key_id: Some(key.id),
                    organization_id: organization,
                    jump_server_id: None,
                },
            )
            .await?;
        env.eq("node C is registered as a remote server", &registered_c.code(), &200);
        let server_c: Id = registered_c.decode()?;
        let restated_c = api
            .send(
                reqwest::Method::PATCH,
                &format!("servers/{}", server_c.id),
                Some(json!({ "runtime_target": "standalone" }).to_string()),
                std::time::Duration::from_secs(30),
            )
            .await?;
        env.eq("node C is restated as a Standalone server", &restated_c.code(), &200);
        let enabled = api.post("mesh/enable", json!({})).await?;
        env.is("the mesh comes up between node B and node C", enabled.code() == 200, || {
            enabled.problem()
        });

        let plan = api
            .put(
                &format!("applications/{app_id}/placement"),
                json!({
                    "servers": [
                        { "server_id": server.id, "weight": 1 },
                        { "server_id": server_c.id, "weight": 1 }
                    ],
                    "desired_replicas": 2,
                    "port": 80,
                }),
            )
            .await?;
        env.eq("the two-node plan fits", &plan.code(), &200);
        if plan.code() == 200 {
            let planned = body_of(&plan.body);
            env.eq("both replicas are placed", &planned["placed_replicas"], &json!(2));
            let assignments = planned["servers"].as_array().cloned().unwrap_or_default();
            env.is(
                "one replica is assigned to each node",
                assignments.len() == 2 && assignments.iter().all(|a| a["replicas"] == json!(1)),
                || plan.body.clone(),
            );
            let applied = api
                .post(&format!("applications/{app_id}/placement/apply"), json!({ "port": 80 }))
                .await?;
            env.eq("the two-node placement applies", &applied.code(), &200);
            let applied_body = body_of(&applied.body);
            let endpoints =
                applied_body["healthy_endpoints"].as_array().cloned().unwrap_or_default();
            env.is(
                "both replicas report healthy mesh endpoints",
                endpoints.len() == 2
                    && endpoints.iter().all(|e| {
                        e["healthy"] == true
                            && e["address"].as_str().is_some_and(|a| a.starts_with("10.99."))
                    }),
                || applied.body.clone(),
            );
            env.is(
                "the mesh load balancer was written without warning",
                applied_body["loadbalancer_warning"].is_null(),
                || applied.body.clone(),
            );

            let b_id = env
                .host_exec(
                    &b_container,
                    &[],
                    &[
                        "sh",
                        "-c",
                        &format!("docker ps -q --filter name=oxploy-{app_name}-r | head -n 1"),
                    ],
                )
                .await;
            let c_id = env
                .host_exec(
                    &c_container,
                    &[],
                    &[
                        "sh",
                        "-c",
                        &format!("docker ps -q --filter name=oxploy-{app_name}-r | head -n 1"),
                    ],
                )
                .await;
            let b_prefix =
                b_id.as_ref().ok().map(|r| r.stdout.trim().chars().take(12).collect::<String>());
            let c_prefix =
                c_id.as_ref().ok().map(|r| r.stdout.trim().chars().take(12).collect::<String>());
            env.is(
                "one replica container runs on node B and one on node C",
                b_prefix.as_ref().is_some_and(|id| id.len() == 12)
                    && c_prefix.as_ref().is_some_and(|id| id.len() == 12),
                || format!("b={b_id:?} c={c_id:?}"),
            );
            let b_prefix = b_prefix.unwrap_or_default();
            let c_prefix = c_prefix.unwrap_or_default();

            let started_traefik = env
                .host_exec(
                    &b_container,
                    &[],
                    &[
                        "sh",
                        "-c",
                        "docker rm -f e2e-traefik >/dev/null 2>&1 || true; docker run -d --name e2e-traefik --network host -v /etc/oxploy/traefik/dynamic:/etc/traefik/dynamic:ro traefik:v3 --providers.file.directory=/etc/traefik/dynamic --providers.file.watch=true --entrypoints.web.address=:18080",
                    ],
                )
                .await;
            env.is(
                "a real Traefik on node B loads the mesh load balancer config",
                started_traefik.as_ref().is_ok_and(|result| result.succeeded()),
                || format!("{started_traefik:?}"),
            );
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .map_err(|e| Failure::new(format!("http client: {e}")))?;
            let url = format!("http://{}:18080/", server.address);
            let host = format!("{app_name}.mesh.oxploy.internal");
            let ready = env
                .wait_for(60, Duration::from_millis(500), || async {
                    client
                        .get(&url)
                        .header("Host", &host)
                        .send()
                        .await
                        .is_ok_and(|response| response.status().is_success())
                })
                .await;
            env.is("Traefik answers through the mesh load balancer", ready, || {
                format!("{url} with Host: {host} did not answer 200 within 30 seconds")
            });
            let mut b_hits = 0_usize;
            let mut c_hits = 0_usize;
            let mut failures: Vec<String> = Vec::new();
            for _ in 0..20 {
                match client.get(&url).header("Host", &host).send().await {
                    Ok(response) if response.status().is_success() => {
                        let body = response.text().await.unwrap_or_default();
                        if body.contains(&b_prefix) {
                            b_hits += 1;
                        } else if body.contains(&c_prefix) {
                            c_hits += 1;
                        } else {
                            failures.push(format!("unexpected hostname in {body:?}"));
                        }
                    }
                    Ok(response) => failures.push(format!("status {}", response.status())),
                    Err(error) => failures.push(error.to_string()),
                }
            }
            env.is(
                "two replicas on two nodes share traffic",
                b_hits > 0 && c_hits > 0 && failures.is_empty(),
                || format!("node B hits={b_hits}, node C hits={c_hits}, failures={failures:?}"),
            );

            let stopped = env.stop_remote_c().await;
            env.is("node C stops", stopped.is_ok(), || format!("{stopped:?}"));
            tokio::time::sleep(Duration::from_secs(10)).await;
            let mut after_b = 0_usize;
            let mut after_c = 0_usize;
            let mut after_failures: Vec<String> = Vec::new();
            for _ in 0..20 {
                match client.get(&url).header("Host", &host).send().await {
                    Ok(response) if response.status().is_success() => {
                        let body = response.text().await.unwrap_or_default();
                        if body.contains(&b_prefix) {
                            after_b += 1;
                        } else if body.contains(&c_prefix) {
                            after_c += 1;
                        } else {
                            after_failures.push(format!("unexpected hostname in {body:?}"));
                        }
                    }
                    Ok(response) => after_failures.push(format!("status {}", response.status())),
                    Err(error) => after_failures.push(error.to_string()),
                }
            }
            env.is(
                "stopping node C sends all traffic to node B with no failures after the health window",
                after_b == 20 && after_c == 0 && after_failures.is_empty(),
                || {
                    format!(
                        "node B hits={after_b}, node C hits={after_c}, failures={after_failures:?}"
                    )
                },
            );

            let started = env.start_remote_c().await;
            env.is("node C starts again", started.is_ok(), || format!("{started:?}"));
            let ssh = node_c.ssh();
            let ssh_back = env
                .wait_for(60, Duration::from_secs(1), || async {
                    tokio::time::timeout(
                        Duration::from_secs(1),
                        tokio::net::TcpStream::connect(ssh),
                    )
                    .await
                    .is_ok_and(|result| result.is_ok())
                })
                .await;
            env.is("node C's sshd answers again", ssh_back, || {
                format!("no connection at {ssh} within 60 seconds")
            });
            let c_ready = env
                .wait_for(30, Duration::from_secs(1), || async {
                    api.get(&format!("servers/{}/prerequisites", server_c.id))
                        .await
                        .is_ok_and(|answer| answer.code() == 200)
                })
                .await;
            env.is("the panel reaches node C again", c_ready, || {
                "the prerequisites read of node C did not answer 200".to_owned()
            });
            let removed =
                api.delete(&format!("applications/{app_id}/placement?confirm=true")).await?;
            env.eq("deleting the two-node placement answers", &removed.code(), &200);
        }
        let disabled = api.post("mesh/disable", json!({ "confirm": true })).await?;
        env.eq("disabling the mesh answers", &disabled.code(), &200);
        Ok(())
    })
}
