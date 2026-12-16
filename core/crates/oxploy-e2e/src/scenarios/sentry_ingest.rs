//! Sentry-compatible error ingest (P23.S02, APM-006/007).
//!
//! An envelope in the shape an unmodified Sentry SDK sends groups by
//! fingerprint: two occurrences with different ids in their messages are
//! one group with count two, and its alert rule fires once in its throttle.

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
        let project = project(env, &api, "sentry").await?;
        let (sid, key) =
            enable(env, &api, &project, json!({ "error_tracking_enabled": true })).await?;
        let rule = api.post(&format!("projects/{project}/observability/error-alerts"), json!({ "name": "pay errors", "threshold_count": 2, "window_secs": 3600, "throttle_secs": 3600 })).await?;
        env.eq("the alert rule is saved", &rule.code(), &200);
        let event = |id: &str, user: u64| {
            format!(
                "{{\"sent_at\":\"2026-12-16T00:00:00Z\"}}\n{{\"type\":\"event\"}}\n{{\"event_id\":\"{id}\",\"level\":\"error\",\"platform\":\"python\",\"culprit\":\"pay.py\",\"exception\":{{\"values\":[{{\"type\":\"ValueError\",\"value\":\"user {user} failed\",\"stacktrace\":{{\"frames\":[{{\"filename\":\"pay.py\",\"function\":\"charge\",\"lineno\":42}}]}}}}]}}}}"
            )
        };
        let sentry_auth = format!("Sentry sentry_key={key}");
        for (id, user) in [("evt-a", 41u64), ("evt-b", 99u64), ("evt-c", 7u64)] {
            let sent = api
                .send_with_headers(
                    Method::POST,
                    &format!("ingest/{sid}/envelope"),
                    Some(event(id, user)),
                    Duration::from_secs(10),
                    &[("x-sentry-auth", &sentry_auth)],
                )
                .await?;
            env.is("the envelope is accepted", sent.code() == 200, || sent.problem());
        }
        let errors = api.get(&format!("projects/{project}/observability/errors")).await?;
        let errors: Value = errors.decode()?;
        let groups = errors["groups"].as_array().cloned().unwrap_or_default();
        env.is(
            "the errors are one group of three",
            groups.len() == 1 && groups[0]["count"] == 3,
            || format!("{errors}"),
        );
        let alarms = api.get(&format!("projects/{project}/observability/alarms")).await?;
        let alarms: Value = alarms.decode()?;
        let firing = alarms["alarms"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a["kind"] == "error_rule" && a["status"] == "firing")
            .count();
        env.eq("the rule fired exactly once", &firing, &1);
        Ok(())
    })
}
