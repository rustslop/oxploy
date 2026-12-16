//! AI workflow (P26.S03): run with allowlist/budget and PR recording.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::env::Env;

pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "ai-workflow").await?;
        env.section("Create workflow");
        let wf = api.post(&format!("projects/{project_id}/ai-agents/workflows"), json!({"name":"fix","trigger_kind":"error","budget_cents":100,"tool_allowlist":["open_pr"]})).await?;
        env.eq("create workflow", &wf.code(), &200);
        let wf_json: Value = wf.decode()?;
        let wf_id =
            env.need("workflow id", wf_json.get("id").and_then(Value::as_str).map(str::to_owned))?;

        env.section("Run workflow opens PR (local fallback)");
        let run = api
            .post(
                &format!("projects/{project_id}/ai-agents/workflows/{wf_id}/runs"),
                json!({"event":{"kind":"error_group","id":"eg1"},"requested_tool":"open_pr"}),
            )
            .await?;
        env.eq("run status", &run.code(), &200);
        let run_json: Value = run.decode()?;
        env.eq(
            "run completed",
            run_json.get("status").and_then(Value::as_str).unwrap_or_default(),
            "completed",
        );
        env.is("pr url present", run_json.get("pr_url").and_then(Value::as_str).is_some(), || {
            format!("no pr url: {run_json}")
        });
        env.is(
            "transcript present",
            run_json.get("transcript").map(Value::is_array).unwrap_or(false),
            || "missing transcript".to_owned(),
        );

        env.section("Budget enforcement");
        let wf2 = api.post(&format!("projects/{project_id}/ai-agents/workflows"), json!({"name":"tight","trigger_kind":"manual","budget_cents":1,"tool_allowlist":["open_pr"]})).await?;
        let wf2_json: Value = wf2.decode()?;
        let wf2_id =
            env.need("wf2 id", wf2_json.get("id").and_then(Value::as_str).map(str::to_owned))?;
        let run2 = api
            .post(
                &format!("projects/{project_id}/ai-agents/workflows/{wf2_id}/runs"),
                json!({"event":{"kind":"manual"},"requested_tool":"open_pr"}),
            )
            .await?;
        let run2_json: Value = run2.decode()?;
        env.eq(
            "budget exceeded",
            run2_json.get("status").and_then(Value::as_str).unwrap_or_default(),
            "budget_exceeded",
        );

        env.section("Allowlist denies tool");
        let wf3 = api.post(&format!("projects/{project_id}/ai-agents/workflows"), json!({"name":"deny","trigger_kind":"manual","budget_cents":100,"tool_allowlist":["read_logs"]})).await?;
        let wf3_json: Value = wf3.decode()?;
        let wf3_id =
            env.need("wf3 id", wf3_json.get("id").and_then(Value::as_str).map(str::to_owned))?;
        let run3 = api
            .post(
                &format!("projects/{project_id}/ai-agents/workflows/{wf3_id}/runs"),
                json!({"event":{"kind":"manual"},"requested_tool":"open_pr"}),
            )
            .await?;
        let run3_json: Value = run3.decode()?;
        env.eq(
            "tool denied",
            run3_json.get("status").and_then(Value::as_str).unwrap_or_default(),
            "tool_denied",
        );
        Ok(())
    })
}
