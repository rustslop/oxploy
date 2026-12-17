//! Feature flags and SDK (P24.S03, SVC-005/006).
//!
//! A flag change reaches a client on the next snapshot poll. A percentage
//! rollout is stable for one user. SDK calls work end-to-end against a real
//! panel, including the published TypeScript/JS SDK smoke.

use std::time::Duration;

use futures_util::future::BoxFuture;
use reqwest::Method;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

async fn sdk(
    api: &ApiClient,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> Result<crate::api::Response, crate::E2eError> {
    api.send_with_headers(
        method,
        uri,
        body.map(|b| b.to_string()),
        Duration::from_secs(10),
        &[("authorization", &format!("Bearer {token}"))],
    )
    .await
}

/// Run the feature flags/SDK scenario (P24.S03).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let proj = project(env, &api, "flags").await?;

        let settings: Value = api
            .put(
                &format!("projects/{proj}/services"),
                json!({
                    "enabled": true, "kv_enabled": true, "rotate_token": true
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("settings: {e}")))?;
        let token = settings["service_token"].as_str().unwrap_or_default().to_owned();
        env.is("service token issued", !token.is_empty(), || format!("{settings}"));

        let flag: Value = api.post(&format!("projects/{proj}/services/flags"), json!({
            "key": "new-ui", "environment": "production", "kind": "boolean", "enabled": false
        })).await?.decode().map_err(|e| env.abort(format!("create flag: {e}")))?;
        let flag_id = flag["id"].as_str().unwrap_or_default().to_owned();

        let snap1 = sdk(
            &api,
            Method::GET,
            &format!("app-services/v1/{proj}/flags?environment=production&subject=user-1"),
            &token,
            None,
        )
        .await?;
        let s1: Value = snap1.decode().map_err(|e| env.abort(format!("snap1: {e}")))?;
        env.is("flag initially false", s1["evaluated"]["new-ui"].as_bool() == Some(false), || {
            format!("{s1}")
        });

        let _: Value = api
            .patch(&format!("projects/{proj}/services/flags/{flag_id}"), json!({"enabled": true}))
            .await?
            .decode()
            .map_err(|e| env.abort(format!("enable flag: {e}")))?;
        let snap2 = sdk(
            &api,
            Method::GET,
            &format!("app-services/v1/{proj}/flags?environment=production&subject=user-1"),
            &token,
            None,
        )
        .await?;
        let s2: Value = snap2.decode().map_err(|e| env.abort(format!("snap2: {e}")))?;
        env.is(
            "flag change visible on next poll",
            s2["evaluated"]["new-ui"].as_bool() == Some(true),
            || format!("{s2}"),
        );

        let _: Value = api.post(&format!("projects/{proj}/services/flags"), json!({
            "key": "rollout", "environment": "production", "kind": "percentage", "enabled": true, "percentage": 50
        })).await?.decode().map_err(|e| env.abort(format!("create rollout: {e}")))?;
        let mut first = None;
        for _ in 0..5 {
            let snap = sdk(
                &api,
                Method::GET,
                &format!("app-services/v1/{proj}/flags?environment=production&subject=stable-user"),
                &token,
                None,
            )
            .await?;
            let sv: Value = snap.decode().map_err(|e| env.abort(format!("rollout snap: {e}")))?;
            let v = sv["evaluated"]["rollout"].as_bool();
            if let Some(f) = first {
                env.is("percentage rollout stable for same user", v == Some(f), || format!("{sv}"));
            } else {
                first = v;
            }
        }
        let mut seen_true = false;
        let mut seen_false = false;
        for i in 0..40 {
            let snap = sdk(
                &api,
                Method::GET,
                &format!("app-services/v1/{proj}/flags?environment=production&subject=user-{i}"),
                &token,
                None,
            )
            .await?;
            let sv: Value = snap.decode().map_err(|e| env.abort(format!("dist snap: {e}")))?;
            match sv["evaluated"]["rollout"].as_bool() {
                Some(true) => seen_true = true,
                Some(false) => seen_false = true,
                None => {}
            }
        }
        env.is("50% rollout distributes across users", seen_true && seen_false, || {
            "all same".to_owned()
        });

        // Real TypeScript/JS SDK smoke against the real panel (SVC-006).
        let api_base = env.api_base();
        let base_url = api_base
            .trim_end_matches('/')
            .strip_suffix("/api/v1")
            .unwrap_or_else(|| api_base.trim_end_matches('/'))
            .to_owned();
        let candidates = [
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/smoke.mjs"),
            std::path::PathBuf::from("sdk/smoke.mjs"),
            std::path::PathBuf::from("../sdk/smoke.mjs"),
        ];
        let smoke = candidates
            .into_iter()
            .find(|p| p.exists())
            .unwrap_or_else(|| std::path::PathBuf::from("sdk/smoke.mjs"));
        let mut output = std::process::Command::new("node")
            .arg(&smoke)
            .env("OXPLOY_BASE_URL", &base_url)
            .env("OXPLOY_PROJECT_ID", &proj)
            .env("OXPLOY_TOKEN", &token)
            .output();
        if output.is_err() {
            output = std::process::Command::new("bun")
                .arg(&smoke)
                .env("OXPLOY_BASE_URL", &base_url)
                .env("OXPLOY_PROJECT_ID", &proj)
                .env("OXPLOY_TOKEN", &token)
                .output();
        }
        match output {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout).to_string();
                let stderr = String::from_utf8_lossy(&out.stderr).to_string();
                env.is("SDK smoke exits 0", out.status.success(), || {
                    format!("stdout: {stdout}\nstderr: {stderr}")
                });
                env.is("SDK smoke reports ok", stdout.contains("\"ok\":true"), || {
                    format!("stdout: {stdout}\nstderr: {stderr}")
                });
            }
            Err(e) => {
                env.is("SDK smoke (node/bun) available", false, || {
                    format!("neither node nor bun runnable: {e}")
                });
            }
        }

        Ok(())
    })
}
