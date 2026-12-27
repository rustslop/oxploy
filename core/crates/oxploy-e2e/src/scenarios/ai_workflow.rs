//! AI workflow (P26.S03, P26.S08): a run says why it could not work, the
//! allowlist holds, an error starts a run. The model call and the pull request
//! are proven by `ai_agent_run_tests` of `oxploy-api`.

use std::net::SocketAddr;

use axum::routing::post;
use axum::{Json, Router};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::steps::project;
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

async fn fake_mcp(Json(_): Json<Value>) -> Json<Value> {
    Json(json!({"ok": true}))
}

/// The run `id` once it is no longer running.
async fn ended(api: &ApiClient, project_id: &str, id: &str) -> Result<Value, Failure> {
    let mut last = Value::Null;
    for _ in 0..40 {
        let got = api.get(&format!("projects/{project_id}/ai-agents/runs/{id}")).await?;
        last = got.decode()?;
        if last.get("status").and_then(Value::as_str) != Some("running") {
            return Ok(last);
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    Err(Failure::new(format!("the run did not end: {last}")))
}

/// Runs the AI agent workflow scenario.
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

        env.section("A run without a model provider fails and says so");
        let run = api
            .post(
                &format!("projects/{project_id}/ai-agents/workflows/{wf_id}/runs"),
                json!({"event":{"kind":"manual"},"requested_tool":"open_pr"}),
            )
            .await?;
        env.eq("run accepted", &run.code(), &200);
        let run_json: Value = run.decode()?;
        let run_id =
            env.need("run id", run_json.get("id").and_then(Value::as_str).map(str::to_owned))?;
        let got = ended(&api, &project_id, &run_id).await?;
        env.eq(
            "run failed",
            got.get("status").and_then(Value::as_str).unwrap_or_default(),
            "failed",
        );
        env.is(
            "the error says to add a provider",
            got.get("error").and_then(Value::as_str).is_some_and(|m| m.contains("add one")),
            || format!("{got}"),
        );
        env.is("no pull request is claimed", got.get("pr_url").is_none_or(Value::is_null), || {
            format!("{got}")
        });
        env.is(
            "run transcript persisted",
            got.get("transcript").is_some_and(Value::is_array),
            || "missing transcript".to_owned(),
        );

        env.section("Allowlist denies tool");
        let deny_wf = api.post(&format!("projects/{project_id}/ai-agents/workflows"), json!({"name":"deny","trigger_kind":"manual","budget_cents":100,"tool_allowlist":["read_logs"]})).await?;
        let deny_wf_json: Value = deny_wf.decode()?;
        let deny_wf_id = env.need(
            "deny_wf id",
            deny_wf_json.get("id").and_then(Value::as_str).map(str::to_owned),
        )?;
        let deny_run = api
            .post(
                &format!("projects/{project_id}/ai-agents/workflows/{deny_wf_id}/runs"),
                json!({"event":{"kind":"manual"},"requested_tool":"open_pr"}),
            )
            .await?;
        let deny_run_json: Value = deny_run.decode()?;
        env.eq(
            "tool denied",
            deny_run_json.get("status").and_then(Value::as_str).unwrap_or_default(),
            "tool_denied",
        );

        env.section("Automatic error ingestion triggers workflow (AIX-003)");
        let obs = api.get(&format!("projects/{project_id}/observability")).await?;
        env.eq("obs settings get", &obs.code(), &200);
        let obs_json: Value = obs.decode()?;
        let sid =
            env.need("obs id", obs_json.get("id").and_then(Value::as_str).map(str::to_owned))?;
        let ingest_key = env.need(
            "ingest key",
            obs_json.get("ingest_key").and_then(Value::as_str).map(str::to_owned),
        )?;
        let enable = api
            .put(
                &format!("projects/{project_id}/observability"),
                json!({"enabled":true,"error_tracking_enabled":true}),
            )
            .await?;
        env.eq("obs enable", &enable.code(), &200);

        let auto_wf = api.post(&format!("projects/{project_id}/ai-agents/workflows"), json!({"name":"auto-fix","trigger_kind":"error","budget_cents":100,"tool_allowlist":["open_pr"]})).await?;
        env.eq("auto workflow created", &auto_wf.code(), &200);
        let auto_wf_json: Value = auto_wf.decode()?;
        let auto_wf_id = env.need(
            "auto wf id",
            auto_wf_json.get("id").and_then(Value::as_str).map(str::to_owned),
        )?;

        let envelope = "{}\n{\"type\":\"event\"}\n{\"event_id\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"level\":\"error\",\"platform\":\"python\",\"culprit\":\"main.py\",\"message\":{\"formatted\":\"boom\"},\"exception\":{\"values\":[{\"type\":\"ValueError\",\"value\":\"boom\"}]}}\n".to_string();
        let ingest_url =
            format!("{api_base}ingest/{sid}/envelope?key={ingest_key}", api_base = env.api_base());
        let ingest = reqwest::Client::new()
            .post(&ingest_url)
            .header("content-type", "application/x-sentry-envelope")
            .body(envelope)
            .send()
            .await
            .map_err(|e| Failure::new(format!("ingest: {e}")))?;
        env.eq("sentry ingest accepted", &ingest.status().as_u16(), &200u16);

        // The intake does not wait for the run, so look until it is there.
        let mut auto_run: Option<String> = None;
        for _ in 0..40 {
            let runs = api
                .get(&format!("projects/{project_id}/ai-agents/workflows/{auto_wf_id}/runs"))
                .await?;
            let body: Value = runs.decode()?;
            auto_run = body
                .as_array()
                .and_then(|a| a.first())
                .and_then(|r| r.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if auto_run.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        let auto_id = env.need("auto-triggered run", auto_run)?;
        let auto_run = ended(&api, &project_id, &auto_id).await?;
        env.eq(
            "auto run failed",
            auto_run.get("status").and_then(Value::as_str).unwrap_or_default(),
            "failed",
        );
        let auto_t = serde_json::to_string(auto_run.get("transcript").unwrap_or(&Value::Null))
            .unwrap_or_default();
        env.is("auto transcript has error-ingest actor", auto_t.contains("error-ingest"), || {
            "missing error-ingest actor".to_owned()
        });

        env.section("MCP proxy/tool execution (AIX-008)");
        // Fake MCP server
        let mcp_app = Router::new().route("/mcp", post(fake_mcp));
        let mcp_listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| Failure::new(format!("bind mcp: {e}")))?;
        let mcp_addr: SocketAddr =
            mcp_listener.local_addr().map_err(|e| Failure::new(format!("addr: {e}")))?;
        let _mcp_handle = tokio::spawn(async move {
            let _ = axum::serve(mcp_listener, mcp_app).await;
        });
        let mcp_url = format!("http://{mcp_addr}/mcp");
        let mcp = api
            .post(
                &format!("projects/{project_id}/ai-agents/mcp-servers"),
                json!({"name":"fake","url":mcp_url,"allowlist":["echo"]}),
            )
            .await?;
        env.eq("create mcp server", &mcp.code(), &200);
        let mcp_json: Value = mcp.decode()?;
        let mcp_id =
            env.need("mcp id", mcp_json.get("id").and_then(Value::as_str).map(str::to_owned))?;
        let invoke = api
            .post(
                &format!("projects/{project_id}/ai-agents/mcp-servers/{mcp_id}/invoke"),
                json!({"tool":"echo","arguments":{"msg":"hi"}}),
            )
            .await?;
        env.eq("invoke mcp tool ok", &invoke.code(), &200);
        let invoke_json: Value = invoke.decode()?;
        env.eq(
            "mcp proxy ok",
            &invoke_json.get("ok").and_then(Value::as_bool).unwrap_or(false),
            &true,
        );
        env.eq(
            "mcp proxied tool name",
            invoke_json.get("tool").and_then(Value::as_str).unwrap_or_default(),
            "echo",
        );
        let denied = api
            .post(
                &format!("projects/{project_id}/ai-agents/mcp-servers/{mcp_id}/invoke"),
                json!({"tool":"delete_all","arguments":{}}),
            )
            .await?;
        env.is("mcp deny not-allowlisted", matches!(denied.code(), 403), || {
            format!("got {}", denied.code())
        });

        Ok(())
    })
}
