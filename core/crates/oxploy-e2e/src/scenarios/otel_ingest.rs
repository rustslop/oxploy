//! OpenTelemetry ingest (P23.S01, APM-008/009/010).
//!
//! OTLP/JSON in the shape a real SDK sends lands as spans, the trace is
//! viewed end to end with its GenAI span flagged, a wrong key is refused,
//! and ingest over the monthly budget is a counted 429.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::env::Env;
use reqwest::Method;

/// Turn observability on for the project with the given flags, returning
/// the settings id and a fresh ingest key.
async fn enable(
    env: &Env,
    api: &crate::api::ApiClient,
    project: &str,
    flags: Value,
) -> Result<(String, String), Failure> {
    let made = api.get(&format!("projects/{project}/observability")).await?;
    let made: Value = made.decode().map_err(|e| env.abort(format!("settings: {e}")))?;
    let sid = made["id"].as_str().unwrap_or_default().to_owned();
    let mut body = flags;
    body["enabled"] = json!(true);
    body["rotate_key"] = json!(true);
    let saved = api.put(&format!("projects/{project}/observability"), body).await?;
    let saved: Value = saved.decode().map_err(|e| env.abort(format!("enable: {e}")))?;
    let key = saved["ingest_key"].as_str().unwrap_or_default().to_owned();
    if sid.is_empty() || key.is_empty() {
        return Err(env.abort(format!("no settings id or key: {saved}")));
    }
    Ok((sid, key))
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "otel").await?;
        let (sid, key) = enable(env, &api, &project, json!({ "otel_enabled": true })).await?;
        let trace = json!({
            "resourceSpans": [{
                "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "api"}}]},
                "scopeSpans": [{"spans": [
                    {"traceId": "t1", "spanId": "s1", "name": "GET /pay", "startTimeUnixNano": "1000", "endTimeUnixNano": "5000"},
                    {"traceId": "t1", "spanId": "s2", "parentSpanId": "s1", "name": "chat", "startTimeUnixNano": "2000", "endTimeUnixNano": "4000",
                     "attributes": [{"key": "gen_ai.system", "value": {"stringValue": "openai"}}]}
                ]}]
            }]
        });
        let auth = format!("Bearer {key}");
        let sent = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/v1/traces"),
                Some(trace.to_string()),
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.is("the trace is stored", sent.code() == 200, || sent.problem());
        let view = api.get(&format!("projects/{project}/observability/traces?trace_id=t1")).await?;
        let view: Value = view.decode()?;
        env.is(
            "the trace reads back end to end, GenAI flagged",
            view["spans"].as_array().is_some_and(|s| s.len() == 2)
                && view["spans"][1]["is_genai"] == true,
            || format!("{view}"),
        );
        let refused = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/v1/traces"),
                Some(trace.to_string()),
                Duration::from_secs(10),
                &[("authorization", "Bearer oxp_wrong")],
            )
            .await?;
        env.eq("a wrong ingest key is refused", &refused.code(), &401);
        let _ = api
            .put(
                &format!("projects/{project}/observability"),
                json!({ "monthly_budget_bytes": 10 }),
            )
            .await?;
        let over = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/v1/traces"),
                Some(trace.to_string()),
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.eq("ingest over the budget is refused", &over.code(), &429);
        Ok(())
    })
}
