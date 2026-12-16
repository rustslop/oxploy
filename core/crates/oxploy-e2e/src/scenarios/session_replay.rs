//! Session replay (P23.S04, APM-004).
//!
//! Segments sent to the ingest are stored masked: a typed form value is
//! gone from the stored events, while ordinary page text survives, and the
//! session plays back from the stored segments.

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
        let project = project(env, &api, "replay").await?;
        let (sid, key) = enable(
            env,
            &api,
            &project,
            json!({ "replay_enabled": true, "analytics_enabled": true }),
        )
        .await?;
        let auth = format!("Bearer {key}");
        let payload = json!({
            "session_id": "sess-1",
            "events": [
                {"type": 2, "data": {"node": {"tagName": "INPUT", "value": "sekrit-typed"}}},
                {"type": 3, "data": {"source": 5, "value": "also typed"}},
                {"type": 3, "data": {"source": 2, "text": "hello shopper"}}
            ]
        });
        let sent = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/replay"),
                Some(payload.to_string()),
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.is("the segment is stored", sent.code() == 200, || sent.problem());
        let stored: Value = sent.decode()?;
        let session = stored["session_id"].as_str().unwrap_or_default().to_owned();
        let view =
            api.get(&format!("projects/{project}/observability/replays?id={session}")).await?;
        let view: Value = view.decode()?;
        let text = view["events"].to_string();
        env.is(
            "typed input is masked in storage",
            !text.contains("sekrit-typed") && !text.contains("also typed"),
            || text.clone(),
        );
        env.is("page text survives for playback", text.contains("hello shopper"), || text);
        Ok(())
    })
}
