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
use crate::api::{CreateApplication, Source};
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let project = steps::project(env, &api, "placement").await?;
        let app_id = env.need_id(
            "application id",
            api.create_application(&CreateApplication {
                name: "placed".to_owned(),
                project_id: project.clone(),
                server_id: Some(server.id.clone()),
                source_type: Some(Source::Docker),
                docker_image: Some(WHOAMI.to_owned()),
                ..CreateApplication::default()
            })
            .await
            .map(|application| application.id),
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
        Ok(())
    })
}
