//! Uptime, status pages, cron monitors and alarms (P23.S06, APM-012-015).
//!
//! A down monitor opens an alarm shown as an outage on the published page
//! (an unpublished page is 404 with no login); repointing it at a healthy
//! URL and checking resolves both. A cron monitor past its interval goes
//! late on the tick and its check-in resolves it.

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
        let project = project(env, &api, "uptime").await?;
        let (sid, key) = enable(env, &api, &project, json!({ "otel_enabled": true })).await?;
        let auth = format!("Bearer {key}");
        let monitor = api
            .post(
                &format!("projects/{project}/observability/monitors"),
                json!({ "name": "shop", "url": "http://127.0.0.1:9/health" }),
            )
            .await?;
        let monitor: Value = monitor.decode()?;
        let mid = monitor["id"].as_str().unwrap_or_default().to_owned();
        let checked = api
            .post(&format!("projects/{project}/observability/monitors/{mid}/check"), json!({}))
            .await?;
        let checked: Value = checked.decode()?;
        env.is("the down check is recorded", checked["ok"] == false, || format!("{checked}"));

        let page = api.post(&format!("projects/{project}/observability/status-pages"), json!({ "slug": "shop-status", "title": "Shop", "monitor_ids": [mid], "published": false })).await?;
        let page: Value = page.decode()?;
        let pid = page["id"].as_str().unwrap_or_default().to_owned();
        let anonymous = env.anonymous()?;
        let hidden = anonymous.get("status/shop-status").await?;
        env.eq("an unpublished page is 404", &hidden.code(), &404);
        let _ = api
            .patch(
                &format!("projects/{project}/observability/status-pages/{pid}"),
                json!({ "published": true, "domain": "status.example.test" }),
            )
            .await?;
        let shown = anonymous.get("status/shop-status").await?;
        let shown: Value = shown.decode()?;
        env.is("the outage shows on the page", shown["overall_status"] == "outage", || {
            format!("{shown}")
        });
        // The custom domain is routed by the panel (edge/proxy mechanism): the
        // panel serves the page for that Host, and on-demand TLS allows it.
        let root = crate::api::ApiClient::anonymous(&format!("{}/", env.url()))
            .map_err(|e| env.abort(format!("root client: {e}")))?;
        let by_host = root
            .send_with_headers(
                Method::GET,
                "",
                None,
                Duration::from_secs(10),
                &[("host", "status.example.test"), ("accept", "application/json")],
            )
            .await?;
        let by_host: Value = by_host.decode()?;
        env.is(
            "the status page custom domain is served by host",
            by_host["slug"] == "shop-status" && by_host["overall_status"] == "outage",
            || format!("{by_host}"),
        );
        let tls = root.get("tls/ask?domain=status.example.test").await?;
        env.eq("the edge TLS ask allows the status page domain", &tls.code(), &200);

        // Recover: point the monitor at the panel health endpoint and check.
        let healthy = format!("{}health", env.api_base());
        let _ = api
            .patch(
                &format!("projects/{project}/observability/monitors/{mid}"),
                json!({ "url": healthy }),
            )
            .await?;
        let _ = api
            .post(&format!("projects/{project}/observability/monitors/{mid}/check"), json!({}))
            .await?;
        let shown = anonymous.get("status/shop-status").await?;
        let shown: Value = shown.decode()?;
        env.is("recovery shows on the page", shown["overall_status"] == "operational", || {
            format!("{shown}")
        });

        // A cron check-in one second past due alarms on the tick; pinging resolves it.
        let cron = api.post(&format!("projects/{project}/observability/cron-monitors"), json!({ "name": "nightly", "slug": "nightly", "expected_interval_secs": 1, "grace_secs": 0 })).await?;
        env.eq("the cron monitor is saved", &cron.code(), &200);
        let late = env
            .wait_for(40, Duration::from_secs(3), || async {
                let Ok(answer) = api.get(&format!("projects/{project}/observability/alarms")).await
                else {
                    return false;
                };
                let alarms: Value = answer.decode().unwrap_or_default();
                alarms["alarms"].as_array().is_some_and(|list| {
                    list.iter().any(|a| a["kind"] == "cron" && a["status"] == "firing")
                })
            })
            .await;
        env.is("a late cron check-in alarms", late, || "no cron alarm fired".to_owned());
        let ping = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/cron/nightly"),
                Some("{}".to_owned()),
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.is("the check-in is accepted", ping.code() == 200, || ping.problem());
        let alarms = api.get(&format!("projects/{project}/observability/alarms")).await?;
        let alarms: Value = alarms.decode()?;
        env.is(
            "the check-in resolves the alarm",
            alarms["alarms"].as_array().is_some_and(|list| {
                list.iter().any(|a| a["kind"] == "cron" && a["status"] == "resolved")
            }),
            || format!("{alarms}"),
        );
        Ok(())
    })
}
