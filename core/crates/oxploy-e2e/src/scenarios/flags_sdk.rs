//! Feature flags and SDK (P24.S03, SVC-005/006).
//!
//! A flag change reaches a client on the next snapshot poll. A percentage
//! rollout is stable for one user. SDK calls work end-to-end against a real
//! panel.

use std::time::Duration;

use futures_util::future::BoxFuture;
use reqwest::Method;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

async fn sdk(api: &ApiClient, method: Method, uri: &str, token: &str, body: Option<Value>) -> Result<crate::api::Response, crate::E2eError> {
    api.send_with_headers(method, uri, body.map(|b| b.to_string()), Duration::from_secs(10), &[("authorization", &format!("Bearer {token}"))]).await
}

pub fn run(env: &Env) -> BoxFuture<'static, Result<(), Failure>> {
    let env = env.clone();
    Box::pin(async move {
        let out = &mut env.out();
        let api = env.api().await?;
        let proj = project(out, &api).await?;

        let settings: Value = api.put(&format!("projects/{proj}/services"), json!({
            "enabled": true, "rotate_token": true
        })).await?.decode().map_err(|e| env.abort(format!("settings: {e}")))?;
        let token = settings["service_token"].as_str().unwrap_or_default().to_owned();
        if token.is_empty() { return Err(env.abort("missing token".to_owned())); }

        // create boolean flag disabled
        let flag: Value = api.post(&format!("projects/{proj}/services/flags"), json!({
            "key": "new-ui", "environment": "production", "kind": "boolean", "enabled": false
        })).await?.decode().map_err(|e| env.abort(format!("create flag: {e}")))?;
        let flag_id = flag["id"].as_str().unwrap_or_default().to_owned();

        // snapshot shows false
        let snap1 = sdk(&api, Method::GET, &format!("app-services/v1/{proj}/flags?environment=production&subject=user-1"), &token, None).await?;
        let s1: Value = snap1.decode().map_err(|e| env.abort(format!("snap1: {e}")))?;
        if s1["evaluated"]["new-ui"].as_bool() != Some(false) {
            return Err(env.abort(format!("expected new-ui false: {s1}")));
        }

        // enable flag -> next poll sees it (change reaches client within polling period)
        let _: Value = api.patch(&format!("projects/{proj}/services/flags/{flag_id}"), json!({"enabled": true}))
            .await?.decode().map_err(|e| env.abort(format!("enable flag: {e}")))?;
        let snap2 = sdk(&api, Method::GET, &format!("app-services/v1/{proj}/flags?environment=production&subject=user-1"), &token, None).await?;
        let s2: Value = snap2.decode().map_err(|e| env.abort(format!("snap2: {e}")))?;
        if s2["evaluated"]["new-ui"].as_bool() != Some(true) {
            return Err(env.abort(format!("expected new-ui true after change: {s2}")));
        }

        // percentage rollout stable for one user
        let _: Value = api.post(&format!("projects/{proj}/services/flags"), json!({
            "key": "rollout", "environment": "production", "kind": "percentage", "enabled": true, "percentage": 50
        })).await?.decode().map_err(|e| env.abort(format!("create rollout: {e}")))?;
        let mut first = None;
        for _ in 0..5 {
            let snap = sdk(&api, Method::GET, &format!("app-services/v1/{proj}/flags?environment=production&subject=stable-user"), &token, None).await?;
            let sv: Value = snap.decode().map_err(|e| env.abort(format!("rollout snap: {e}")))?;
            let v = sv["evaluated"]["rollout"].as_bool();
            if let Some(f) = first { if v != Some(f) { return Err(env.abort(format!("rollout not stable for same user: {sv}"))); } }
            else { first = v; }
        }
        // different subjects should not all be identical (sanity)
        let mut seen_true = false; let mut seen_false = false;
        for i in 0..40 {
            let snap = sdk(&api, Method::GET, &format!("app-services/v1/{proj}/flags?environment=production&subject=user-{i}"), &token, None).await?;
            let sv: Value = snap.decode().map_err(|e| env.abort(format!("dist snap: {e}")))?;
            match sv["evaluated"]["rollout"].as_bool() { Some(true) => seen_true = true, Some(false) => seen_false = true, None => {} }
        }
        if !(seen_true && seen_false) { return Err(env.abort("50% rollout gave no distribution across users".to_owned())); }

        out.ok("flags/sdk: change visible on poll, percentage stable per user, SDK works");
        Ok(())
    })
}
