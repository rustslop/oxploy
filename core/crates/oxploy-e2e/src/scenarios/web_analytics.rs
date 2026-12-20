//! Web analytics (P23.S03, APM-001/002/003).
//!
//! Generated pageviews, custom events and a performance entry count in the
//! summary, a funnel over view/signup/pay drops off correctly, Core Web
//! Vitals aggregate, and bot traffic is flagged and filtered.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::api::ApiClient;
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

/// POST one analytics payload with the headers a browser would carry.
async fn collect(
    api: &ApiClient,
    sid: &str,
    auth: &str,
    ua: &str,
    payload: Value,
) -> Result<crate::api::Response, crate::E2eError> {
    let uri = format!("ingest/{sid}/analytics/collect");
    api.send_with_headers(
        Method::POST,
        &uri,
        Some(payload.to_string()),
        Duration::from_secs(10),
        &[("authorization", auth), ("user-agent", ua), ("x-forwarded-for", "203.0.113.9")],
    )
    .await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "analytics").await?;
        let (sid, key) = enable(env, &api, &project, json!({ "analytics_enabled": true })).await?;
        let auth = format!("Bearer {key}");
        let chrome = "Mozilla/5.0 Chrome/120.0 Safari/537.36";
        for payload in [
            json!({ "type": "pageview", "url": "https://shop.example/", "path": "/" }),
            json!({ "type": "custom", "event_name": "view", "path": "/" }),
            json!({ "type": "custom", "event_name": "signup", "path": "/signup" }),
            json!({ "type": "custom", "event_name": "pay", "path": "/pay" }),
            json!({ "type": "performance", "path": "/", "metrics": { "lcp": 1200.0 } }),
        ] {
            let sent = collect(&api, &sid, &auth, chrome, payload).await?;
            env.is("the event is stored", sent.code() == 200, || sent.problem());
        }
        let _ =
            collect(&api, &sid, &auth, "curl/8.0", json!({ "type": "pageview", "path": "/bot" }))
                .await?;
        let summary = api.get(&format!("projects/{project}/observability/analytics")).await?;
        let summary: Value = summary.decode()?;
        env.is(
            "bots are counted and filtered",
            summary["totals"]["bot_events"] == 1 && summary["totals"]["pageviews"] == 1,
            || format!("{summary}"),
        );
        let funnel = api
            .get(&format!(
                "projects/{project}/observability/analytics?report=funnel&steps=view,signup,pay"
            ))
            .await?;
        let funnel: Value = funnel.decode()?;
        let counts: Vec<u64> = funnel["steps"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|s| s["visitors"].as_u64())
            .collect();
        env.is("the funnel drops off 1, 1, 1", counts == vec![1, 1, 1], || format!("{counts:?}"));
        let perf = api
            .get(&format!("projects/{project}/observability/analytics?report=performance"))
            .await?;
        let perf: Value = perf.decode()?;
        let lcp = perf["vitals"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .find(|v| v["name"] == "lcp");
        env.is(
            "LCP is reported",
            lcp.is_some_and(|v| v["average"].as_f64().is_some_and(|a| (a - 1200.0).abs() < 0.001)),
            || format!("{perf}"),
        );
        Ok(())
    })
}
