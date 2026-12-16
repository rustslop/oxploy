//! Central log search and request analytics (P23.S05, APM-011/016).
//!
//! Agent log lines are redacted (a password in the line never reaches
//! search results) and searchable, and pushed proxy lines group into
//! per-route request stats with ids folded to :id.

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
        let project = project(env, &api, "logsearch").await?;
        let (sid, key) = enable(env, &api, &project, json!({ "log_search_enabled": true })).await?;
        let auth = format!("Bearer {key}");
        let logs = json!({ "logs": [
            {"body": "login failed password=hunter2", "severity": "ERROR", "service": "api"},
            {"body": "started ok", "severity": "INFO", "service": "api"}
        ]});
        let sent = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/logs"),
                Some(logs.to_string()),
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.is("the logs are stored", sent.code() == 200, || sent.problem());
        let found = api.get(&format!("projects/{project}/observability/logs?q=login")).await?;
        let found: Value = found.decode()?;
        let text = found.to_string();
        env.is(
            "the line is searchable with its secret masked",
            text.contains("login failed") && !text.contains("hunter2"),
            || text,
        );
        let reqs = json!({ "entries": [
            {"method": "GET", "path": "/users/42", "status": 200, "latency_ms": 12},
            {"method": "GET", "path": "/users/99", "status": 500, "latency_ms": 30}
        ]});
        let sent = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/request-logs"),
                Some(reqs.to_string()),
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.is("the request lines are stored", sent.code() == 200, || sent.problem());
        let report = api.get(&format!("projects/{project}/observability/requests")).await?;
        let report: Value = report.decode()?;
        let routes = report["stats_by_route"].as_array().cloned().unwrap_or_default();
        env.is(
            "requests group by folded route",
            routes.len() == 1
                && routes[0]["route"] == "/users/:id"
                && routes[0]["count"] == 2
                && routes[0]["errors"] == 1,
            || format!("{report}"),
        );
        env.is(
            "the request report carries collector rollups (OBS-019 merge)",
            report.get("collector_stats_by_route").is_some_and(Value::is_array),
            || format!("{report}"),
        );
        Ok(())
    })
}
