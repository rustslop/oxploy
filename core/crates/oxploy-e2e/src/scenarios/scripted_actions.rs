//! Scripted actions (P20.S02, AUT-003): a script lists deploys in an
//! isolated, limited container, and a runaway script is killed at its limit.
use crate::Failure;
use crate::env::Env;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::time::Duration;

async fn wait_run(env: &Env, api: &crate::api::ApiClient, run_id: &str, want: &str) -> bool {
    env.wait_for(90, Duration::from_secs(2), || async {
        let Ok(answer) = api.get(&format!("automation/runs/{run_id}")).await else { return false };
        let run: Value = answer.decode().unwrap_or_default();
        run["status"].as_str() == Some(want)
    })
    .await
}

/// The scenario (see the module docs).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("A script runs in its container");
        let created = api.post("automation/actions", json!({
            "name": "hello-action",
            "runtime": "python",
            "script": "print('hello-from-action')\nprint(sorted(client.get('/api/v1/applications').keys()) if isinstance(client.get('/api/v1/applications'), dict) else 'list-ok')",
            "timeout_secs": 120,
            "memory_limit": "256m",
            "cpu_limit": "0.5",
            // Host networking reaches a panel bound to loopback (the e2e
            // stack). The runner rewrites host.docker.internal to 127.0.0.1
            // for host-network containers.
            "network": "host",
        })).await?;
        let created: Value = created.decode()?;
        let id = env.need(
            "action id",
            created["id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        )?;
        let accepted = api.post(&format!("automation/actions/{id}/run"), json!({})).await?;
        let accepted: Value = accepted.decode()?;
        let run_id = env.need("run id", accepted["run_id"].as_str().map(str::to_owned))?;
        let done = wait_run(env, &api, &run_id, "done").await;
        let run = api.get(&format!("automation/runs/{run_id}")).await?;
        let run: Value = run.decode()?;
        env.is("the script ran to done", done, || format!("run: {run}"));
        env.is(
            "its output is kept on the run",
            run["output"].as_str().is_some_and(|o| o.contains("hello-from-action")),
            || format!("run: {run}"),
        );

        env.section("A runaway script is killed at its limit");
        let created = api
            .post(
                "automation/actions",
                json!({
                    "name": "runaway-action",
                    "runtime": "python",
                    "script": "import time; time.sleep(120)",
                    "timeout_secs": 2,
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let id = env.need("action id", created["id"].as_str().map(str::to_owned))?;
        let accepted = api.post(&format!("automation/actions/{id}/run"), json!({})).await?;
        let accepted: Value = accepted.decode()?;
        let run_id = env.need("run id", accepted["run_id"].as_str().map(str::to_owned))?;
        let failed = wait_run(env, &api, &run_id, "failed").await;
        let run = api.get(&format!("automation/runs/{run_id}")).await?;
        let run: Value = run.decode()?;
        env.is("the runaway run failed", failed, || format!("run: {run}"));
        env.is(
            "it was killed at its limit",
            run["error"].as_str().is_some_and(|e| e.contains("killed at its 2s limit")),
            || format!("run: {run}"),
        );
        Ok(())
    })
}
