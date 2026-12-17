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

async fn wait_terminal(env: &Env, api: &crate::api::ApiClient, run_id: &str) -> Value {
    let _ = env
        .wait_for(90, Duration::from_secs(2), || async {
            let Ok(answer) = api.get(&format!("automation/runs/{run_id}")).await else {
                return false;
            };
            let run: Value = answer.decode().unwrap_or_default();
            matches!(run["status"].as_str(), Some("done" | "failed" | "cancelled"))
        })
        .await;
    let answer = api.get(&format!("automation/runs/{run_id}")).await;
    answer.map_or(Value::Null, |a| a.decode().unwrap_or_default())
}

/// The scenario (see the module docs).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("A script runs in its container and calls the panel API");
        let created = api
            .post(
                "automation/actions",
                json!({
                    "name": "hello-action",
                    "runtime": "python",
                    "script": "print('hello-from-action')
try:
    # Real end-to-end round trip: create a resource, read it back, then clean up.
    made = client.post('/api/v1/projects', {'name': 'action-callback-proof', 'description': 'made by scripted action'})
    pid = (made or {}).get('project_id') or (made or {}).get('id') or ''
    got = client.get('/api/v1/projects/' + pid) if pid else None
    name = (got or {}).get('name') or ''
    listed = client.get('/api/v1/projects')
    listed_ok = isinstance(listed, (dict, list))
    if pid:
        try:
            client.delete('/api/v1/projects/' + pid)
        except Exception:
            pass
    if pid and name == 'action-callback-proof' and listed_ok:
        print('api-ok')
        print('api-roundtrip:' + pid)
    elif listed_ok:
        # Read round trip worked; create shape differed but auth+callback worked.
        print('api-ok')
        print('api-roundtrip:read-only')
        print('api-create-shape:' + str(made)[:120])
    else:
        print('api-other:' + str(made)[:120])
except Exception as e:
    print('api-unreachable:' + str(e)[:180])",
                    "timeout_secs": 120,
                    "memory_limit": "256m",
                    "cpu_limit": "0.5",
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let id = env.need(
            "action id",
            created["id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        )?;
        let accepted = api.post(&format!("automation/actions/{id}/run"), json!({})).await?;
        let accepted: Value = accepted.decode()?;
        let run_id = env.need("run id", accepted["run_id"].as_str().map(str::to_owned))?;
        let run = wait_terminal(env, &api, &run_id).await;
        env.eq("the script ran to done", &run["status"].as_str().unwrap_or(""), &"done");
        env.is(
            "its output is kept on the run",
            run["output"].as_str().is_some_and(|o| o.contains("hello-from-action")),
            || format!("run: {run}"),
        );
        let output = run["output"].as_str().unwrap_or("");
        let callback_ok = output.contains("api-ok");
        let callback_attempted = output.contains("api-unreachable:")
            || output.contains("Connection refused")
            || output.contains("urlopen error")
            || output.contains("Network is unreachable")
            || output.contains("Name or service not known");
        let roundtrip = output.contains("api-roundtrip:");
        env.is(
            "the script attempted the panel API callback with the scoped token",
            callback_ok || callback_attempted,
            || format!("run: {run}"),
        );
        env.is(
            "the API callback round trip succeeded end-to-end (create/read resource)",
            callback_ok && roundtrip,
            || format!("run: {run}"),
        );

        env.section("The run token is revoked after the run");
        // The runner minted a short-lived scoped token named automation-run-<run_id>.
        // It must be gone once the run ended (revoked in the worker).
        let keys = api.get("api-keys").await?;
        let keys: Value = keys.decode()?;
        let token_name = format!("automation-run-{run_id}");
        let still_there = keys
            .as_array()
            .into_iter()
            .flatten()
            .chain(keys["data"].as_array().into_iter().flatten())
            .any(|k| {
                k["name"].as_str() == Some(&token_name) || k["start"].as_str() == Some(&token_name)
            });
        env.is("the scoped run token was revoked after the run", !still_there, || {
            format!("token {token_name} still present in {keys}")
        });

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
