//! Procedures (P20.S01, AUT-001/002): staged parallel actions, a
//! failure stops later stages, and a run can be cancelled mid-run.
use super::steps::{WHOAMI, image_app, project};
use crate::Failure;
use crate::env::Env;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::time::Duration;

async fn wait_run(env: &Env, api: &crate::api::ApiClient, run_id: &str, want: &str) -> bool {
    env.wait_for(60, Duration::from_secs(2), || async {
        let Ok(answer) = api.get(&format!("automation/runs/{run_id}")).await else { return false };
        let run: Value = answer.decode().unwrap_or_default();
        run["status"].as_str() == Some(want)
    })
    .await
}

fn cmd(text: &str) -> Value {
    json!({ "kind": "command", "command": text })
}

/// The scenario (see the module docs).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("A two-stage procedure runs in order");
        let created = api.post("automation/procedures", json!({
            "name": "order-check",
            "stages": [[cmd("echo stage-one-a"), cmd("echo stage-one-b")], [cmd("echo stage-two")]],
        })).await?;
        let created: Value = created.decode()?;
        let id = env.need(
            "procedure id",
            created["id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        )?;
        let accepted = api.post(&format!("automation/procedures/{id}/run"), json!({})).await?;
        let accepted: Value = accepted.decode()?;
        let run_id = env.need("run id", accepted["run_id"].as_str().map(str::to_owned))?;
        let done = wait_run(env, &api, &run_id, "done").await;
        env.is("a two-stage procedure runs to done", done, || {
            format!("run {run_id} never finished")
        });
        let run = api.get(&format!("automation/runs/{run_id}")).await?;
        let run: Value = run.decode()?;
        let stages = run["stage_results"].as_array().cloned().unwrap_or_default();
        env.eq("both stages are recorded", &stages.len(), &2);
        let stage_one = stages.first().and_then(Value::as_array).cloned().unwrap_or_default();
        env.is("stage one held two parallel steps", stage_one.len() == 2, || {
            format!("{stage_one:?}")
        });

        env.section("A failure stops later stages");
        let created = api
            .post(
                "automation/procedures",
                json!({
                    "name": "fail-check",
                    "stages": [[cmd("exit 3")], [cmd("echo never-runs")]],
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let id = env.need("procedure id", created["id"].as_str().map(str::to_owned))?;
        let accepted = api.post(&format!("automation/procedures/{id}/run"), json!({})).await?;
        let accepted: Value = accepted.decode()?;
        let run_id = env.need("run id", accepted["run_id"].as_str().map(str::to_owned))?;
        let failed = wait_run(env, &api, &run_id, "failed").await;
        env.is("a failing step fails the run", failed, || format!("run {run_id}"));
        let run = api.get(&format!("automation/runs/{run_id}")).await?;
        let run: Value = run.decode()?;
        let stages = run["stage_results"].as_array().cloned().unwrap_or_default();
        env.eq("the second stage never ran", &stages.len(), &1);

        env.section("Cancel works mid-run");
        let created = api
            .post(
                "automation/procedures",
                json!({
                    "name": "cancel-check",
                    "stages": [[cmd("sleep 120")]],
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let id = env.need("procedure id", created["id"].as_str().map(str::to_owned))?;
        let accepted = api.post(&format!("automation/procedures/{id}/run"), json!({})).await?;
        let accepted: Value = accepted.decode()?;
        let run_id = env.need("run id", accepted["run_id"].as_str().map(str::to_owned))?;
        tokio::time::sleep(Duration::from_secs(3)).await;
        api.post(&format!("automation/runs/{run_id}/cancel"), json!({})).await?;
        let cancelled = wait_run(env, &api, &run_id, "cancelled").await;
        env.is("a run cancelled mid-run ends cancelled", cancelled, || format!("run {run_id}"));

        env.section("Batch preview matches by pattern");
        let preview = api
            .post(
                "automation/batch/preview",
                json!({ "kind": "application", "pattern": "no-such-app-xyz" }),
            )
            .await?;
        let preview: Value = preview.decode()?;
        env.eq(
            "a pattern with no match previews empty",
            &preview["matches"].as_array().map_or(0, Vec::len),
            &0,
        );

        env.section("Batch preview and run act only on matching apps");
        let project_id = project(env, &api, "batchproj").await?;
        let hit_a = image_app(env, &api, &project_id, "batch-hit-a", WHOAMI).await?;
        let hit_b = image_app(env, &api, &project_id, "batch-hit-b", WHOAMI).await?;
        let miss = image_app(env, &api, &project_id, "batch-miss-c", WHOAMI).await?;
        let preview = api
            .post(
                "automation/batch/preview",
                json!({ "kind": "application", "pattern": "batch-hit-*" }),
            )
            .await?;
        let preview: Value = preview.decode()?;
        let matches = preview["matches"].as_array().cloned().unwrap_or_default();
        let mut names: Vec<String> =
            matches.iter().filter_map(|m| m["name"].as_str().map(str::to_owned)).collect();
        names.sort();
        env.is(
            "the pattern previews only the two matching apps",
            names == vec!["batch-hit-a".to_owned(), "batch-hit-b".to_owned()],
            || format!("{names:?}"),
        );
        env.is(
            "the non-matching app is not in the preview",
            !names.iter().any(|n| n == "batch-miss-c"),
            || format!("{names:?}"),
        );

        let accepted = api
            .post(
                "automation/batch/run",
                json!({ "kind": "application", "pattern": "batch-hit-*" }),
            )
            .await?;
        let accepted: Value = accepted.decode()?;
        let batch_run_id =
            env.need("batch run id", accepted["run_id"].as_str().map(str::to_owned))?;
        let done = env
            .wait_for(300, Duration::from_secs(3), || async {
                let Ok(answer) = api.get(&format!("automation/runs/{batch_run_id}")).await else {
                    return false;
                };
                let run: Value = answer.decode().unwrap_or_default();
                matches!(run["status"].as_str(), Some("done" | "failed"))
            })
            .await;
        let run = api.get(&format!("automation/runs/{batch_run_id}")).await?;
        let run: Value = run.decode()?;
        env.is("the batch run finished", done, || format!("run: {run}"));
        env.eq("the batch run succeeded", &run["status"].as_str().unwrap_or(""), &"done");
        let results = run["stage_results"].to_string();
        env.is(
            "the batch acted on the matching apps",
            results.contains("batch-hit-a") && results.contains("batch-hit-b"),
            || format!("stage_results: {results}"),
        );
        env.is(
            "the batch did not act on the non-matching app",
            !results.contains("batch-miss-c") && !results.contains(&miss.id),
            || format!("stage_results: {results}"),
        );
        let _ = (hit_a, hit_b);
        Ok(())
    })
}
