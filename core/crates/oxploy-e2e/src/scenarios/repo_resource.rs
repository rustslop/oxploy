//! Repo resources (P20.S06, AUT-009): clone on the server, run the
//! configured script, and a failed script fails the run with its output.
use crate::Failure;
use crate::env::Env;
use crate::git::DOCKERFILE_REPO;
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
        let url = env.git_url_of(DOCKERFILE_REPO);
        env.section("Clone and run the script");
        let created = api
            .post(
                "automation/repos",
                json!({
                    "name": "repo-ok", "git_url": url, "script": "echo repo-script-ran",
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let id = env
            .need("repo id", created["id"].as_str().filter(|s| !s.is_empty()).map(str::to_owned))?;
        let accepted = api.post(&format!("automation/repos/{id}/run"), json!({})).await?;
        let accepted: Value = accepted.decode()?;
        let run_id = env.need("run id", accepted["run_id"].as_str().map(str::to_owned))?;
        let done = wait_run(env, &api, &run_id, "done").await;
        let run = api.get(&format!("automation/runs/{run_id}")).await?;
        let run: Value = run.decode()?;
        env.is("the clone and script ran to done", done, || format!("run: {run}"));
        env.is(
            "the script output is kept",
            run["output"].as_str().is_some_and(|o| o.contains("repo-script-ran")),
            || format!("run: {run}"),
        );

        env.section("A failed script fails the run, with its output");
        let created = api
            .post(
                "automation/repos",
                json!({
                    "name": "repo-fail", "git_url": url, "script": "echo about-to-fail; exit 7",
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let id = env.need("repo id", created["id"].as_str().map(str::to_owned))?;
        let accepted = api.post(&format!("automation/repos/{id}/run"), json!({})).await?;
        let accepted: Value = accepted.decode()?;
        let run_id = env.need("run id", accepted["run_id"].as_str().map(str::to_owned))?;
        let failed = wait_run(env, &api, &run_id, "failed").await;
        let run = api.get(&format!("automation/runs/{run_id}")).await?;
        let run: Value = run.decode()?;
        env.is("the run is failed", failed, || format!("run: {run}"));
        env.is(
            "with the script output",
            run["output"].as_str().is_some_and(|o| o.contains("about-to-fail")),
            || format!("run: {run}"),
        );
        Ok(())
    })
}
