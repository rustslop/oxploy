//! AI workflow (P26.S03): run with allowlist/budget, PR on fake git host,
//! automatic error-ingestion trigger, memory and transcript.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::steps::project;
use crate::Failure;
use crate::env::Env;

#[derive(Clone, Default)]
struct PrState {
    hits: Arc<Mutex<Vec<Value>>>,
}

async fn fake_pr(State(state): State<PrState>, Json(body): Json<Value>) -> Json<Value> {
    state.hits.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(body);
    let n = state.hits.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len();
    Json(json!({
        "pull_request_url": format!("https://fake-git.example/pr/{n}"),
        "number": n,
    }))
}

async fn start_fake_git() -> Result<(String, PrState, tokio::task::JoinHandle<()>), Failure> {
    let state = PrState::default();
    let app =
        Router::new().route("/repos/acme/app/pulls", post(fake_pr)).with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| Failure::new(format!("bind fake git: {e}")))?;
    let addr: SocketAddr =
        listener.local_addr().map_err(|e| Failure::new(format!("addr: {e}")))?;
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((format!("http://{addr}/repos/acme/app/pulls"), state, handle))
}

/// Runs the AI agent workflow scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let (fake_git_url, pr_state, _git_handle) = start_fake_git().await?;
        let api = env.api()?;
        let project_id = project(env, &api, "ai-workflow").await?;

        env.section("Create workflow");
        let wf = api.post(&format!("projects/{project_id}/ai-agents/workflows"), json!({"name":"fix","trigger_kind":"error","budget_cents":100,"tool_allowlist":["open_pr"]})).await?;
        env.eq("create workflow", &wf.code(), &200);
        let wf_json: Value = wf.decode()?;
        let wf_id =
            env.need("workflow id", wf_json.get("id").and_then(Value::as_str).map(str::to_owned))?;

        env.section("Run workflow opens PR on fake git host");
        let run = api
            .post(
                &format!("projects/{project_id}/ai-agents/workflows/{wf_id}/runs"),
                json!({"event":{"kind":"error_group","id":"eg1"},"requested_tool":"open_pr","fake_git_url": fake_git_url}),
            )
            .await?;
        env.eq("run status", &run.code(), &200);
        let run_json: Value = run.decode()?;
        env.eq(
            "run completed",
            run_json.get("status").and_then(Value::as_str).unwrap_or_default(),
            "completed",
        );
        let pr_url = run_json.get("pr_url").and_then(Value::as_str).unwrap_or_default().to_owned();
        env.is(
            "pr url from fake git host",
            pr_url.starts_with("https://fake-git.example/pr/"),
            || format!("unexpected pr url: {run_json}"),
        );
        let transcript = run_json.get("transcript").cloned().unwrap_or(Value::Null);
        env.is("transcript array", transcript.is_array(), || "missing transcript".to_owned());
        let t = serde_json::to_string(&transcript).unwrap_or_default();
        env.is("transcript has pr_opened", t.contains("\"pr_opened\""), || {
            "no pr_opened".to_owned()
        });
        env.is("transcript has run_completed", t.contains("\"run_completed\""), || {
            "no run_completed".to_owned()
        });
        env.is("transcript has memory_updated", t.contains("\"memory_updated\""), || {
            "no memory_updated".to_owned()
        });
        let pr_hits =
            pr_state.hits.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len();
        env.is("fake git host received PR request", pr_hits >= 1, || format!("hits={pr_hits}"));

        env.section("Run record persists transcript (audit record)");
        let run_id =
            env.need("run id", run_json.get("id").and_then(Value::as_str).map(str::to_owned))?;
        let got = api.get(&format!("projects/{project_id}/ai-agents/runs/{run_id}")).await?;
        env.eq("get run", &got.code(), &200);
        let got_json: Value = got.decode()?;
        env.eq(
            "run pr_url persisted",
            got_json.get("pr_url").and_then(Value::as_str).unwrap_or_default(),
            pr_url.as_str(),
        );
        env.is(
            "run transcript persisted",
            got_json.get("transcript").is_some_and(Value::is_array),
            || "missing transcript".to_owned(),
        );

        env.section("Workflow memory updated (AIX-009)");
        let wf_get = api.get(&format!("projects/{project_id}/ai-agents/workflows")).await?;
        env.eq("list workflows", &wf_get.code(), &200);
        let wfs: Value = wf_get.decode()?;
        let memory = wfs
            .as_array()
            .and_then(|a| {
                a.iter().find(|w| w.get("id").and_then(Value::as_str) == Some(wf_id.as_str()))
            })
            .and_then(|w| w.get("memory"))
            .cloned()
            .unwrap_or(Value::Null);
        env.is("memory has last_run", memory.get("last_run").is_some(), || {
            format!("memory missing last_run: {memory}")
        });

        env.section("Budget enforcement");
        let tight_wf = api.post(&format!("projects/{project_id}/ai-agents/workflows"), json!({"name":"tight","trigger_kind":"manual","budget_cents":1,"tool_allowlist":["open_pr"]})).await?;
        let tight_wf_json: Value = tight_wf.decode()?;
        let tight_wf_id = env.need(
            "tight_wf id",
            tight_wf_json.get("id").and_then(Value::as_str).map(str::to_owned),
        )?;
        let tight_run = api
            .post(
                &format!("projects/{project_id}/ai-agents/workflows/{tight_wf_id}/runs"),
                json!({"event":{"kind":"manual"},"requested_tool":"open_pr"}),
            )
            .await?;
        let tight_run_json: Value = tight_run.decode()?;
        env.eq(
            "budget exceeded",
            tight_run_json.get("status").and_then(Value::as_str).unwrap_or_default(),
            "budget_exceeded",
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
        let sid = env.need("obs id", obs_json.get("id").and_then(Value::as_str).map(str::to_owned))?;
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

        // Workflow configured to trigger on error and post PR to fake git host.
        let auto_wf = api.post(&format!("projects/{project_id}/ai-agents/workflows"), json!({"name":"auto-fix","trigger_kind":"error","trigger_config_json":{"fake_git_url": fake_git_url},"budget_cents":100,"tool_allowlist":["open_pr"]})).await?;
        env.eq("auto workflow created", &auto_wf.code(), &200);
        let auto_wf_json: Value = auto_wf.decode()?;
        let auto_wf_id = env
            .need("auto wf id", auto_wf_json.get("id").and_then(Value::as_str).map(str::to_owned))?;

        let envelope = "{}\n{\"type\":\"event\"}\n{\"event_id\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"level\":\"error\",\"platform\":\"python\",\"culprit\":\"main.py\",\"message\":{\"formatted\":\"boom\"},\"exception\":{\"values\":[{\"type\":\"ValueError\",\"value\":\"boom\"}]}}\n".to_string();
        let ingest_url =
            format!("{}/ingest/{sid}/envelope?key={ingest_key}", env.url().trim_end_matches('/'));
        let ingest = reqwest::Client::new()
            .post(&ingest_url)
            .header("content-type", "application/x-sentry-envelope")
            .body(envelope)
            .send()
            .await
            .map_err(|e| Failure::new(format!("ingest: {e}")))?;
        env.eq("sentry ingest accepted", &ingest.status().as_u16(), &200u16);

        // The trigger is best-effort inside ingest; poll briefly. Either error-trigger
        // workflow may fire; require a completed run that opened a PR on the fake git host.
        let mut auto_run: Option<Value> = None;
        for _ in 0..20 {
            for wid in [&wf_id, &auto_wf_id] {
                let runs = api
                    .get(&format!("projects/{project_id}/ai-agents/workflows/{wid}/runs"))
                    .await?;
                if runs.code() == 200 {
                    let body: Value = runs.decode()?;
                    if let Some(arr) = body.as_array()
                        && let Some(r) = arr.iter().find(|r| {
                            r.get("status").and_then(Value::as_str) == Some("completed")
                                && r.get("pr_url")
                                    .and_then(Value::as_str)
                                    .is_some_and(|u| u.starts_with("https://fake-git.example/pr/"))
                                && serde_json::to_string(r.get("transcript").unwrap_or(&Value::Null))
                                    .unwrap_or_default()
                                    .contains("error-ingest")
                        })
                    {
                        auto_run = Some(r.clone());
                        break;
                    }
                }
            }
            if auto_run.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        let auto_run = env.need("auto-triggered run with fake-git PR", auto_run)?;
        let auto_pr = auto_run.get("pr_url").and_then(Value::as_str).unwrap_or_default();
        env.is(
            "auto run PR on fake git host",
            auto_pr.starts_with("https://fake-git.example/pr/"),
            || format!("auto pr: {auto_run}"),
        );
        let auto_t = serde_json::to_string(auto_run.get("transcript").unwrap_or(&Value::Null))
            .unwrap_or_default();
        env.is("auto transcript has error-ingest actor", auto_t.contains("error-ingest"), || {
            "missing error-ingest actor".to_owned()
        });
        env.is("auto transcript has pr_opened", auto_t.contains("pr_opened"), || {
            "missing pr_opened".to_owned()
        });

        env.section("MCP proxy/tool execution (AIX-008)");
        // Fake MCP server
        let mcp_state = PrState::default();
        let mcp_app = Router::new().route("/mcp", post(fake_pr)).with_state(mcp_state.clone());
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
