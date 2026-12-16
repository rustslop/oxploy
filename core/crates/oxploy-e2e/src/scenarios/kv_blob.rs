//! KV and blob (P24.S02, SVC-003/004).
//!
//! A project token cannot read another project's keys. TTL expires a key.
//! A quota breach gets 413 with no partial write. Blob endpoints enforce
//! project-token isolation.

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

        let proj_a = project(out, &api).await?;
        let proj_b = project(out, &api).await?;

        // Enable KV for both projects, small quota for A
        let a: Value = api.put(&format!("projects/{proj_a}/services"), json!({
            "enabled": true, "kv_enabled": true, "kv_quota_bytes": 64, "rotate_token": true
        })).await?.decode().map_err(|e| env.abort(format!("settings a: {e}")))?;
        let b: Value = api.put(&format!("projects/{proj_b}/services"), json!({
            "enabled": true, "kv_enabled": true, "rotate_token": true
        })).await?.decode().map_err(|e| env.abort(format!("settings b: {e}")))?;
        let ta = a["service_token"].as_str().unwrap_or_default().to_owned();
        let tb = b["service_token"].as_str().unwrap_or_default().to_owned();
        if ta.is_empty() || tb.is_empty() { return Err(env.abort("missing tokens".to_owned())); }

        // put/get
        let put = sdk(&api, Method::PUT, &format!("app-services/v1/{proj_a}/kv/greeting"), &ta, Some(json!({"value":"hello"}))).await?;
        if put.status != 200 { return Err(env.abort(format!("kv put failed: {} {}", put.status, put.text()))); }
        let got = sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/kv/greeting"), &ta, None).await?;
        let gotv: Value = got.decode().map_err(|e| env.abort(format!("kv get: {e}")))?;
        if gotv["value"].as_str() != Some("hello") { return Err(env.abort(format!("kv value mismatch: {gotv}"))); }

        // cross-project isolation: project B token cannot read project A key
        let cross = sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/kv/greeting"), &tb, None).await?;
        if cross.status != 401 { return Err(env.abort(format!("cross-project read should be 401, got {} {}", cross.status, cross.text()))); }

        // TTL expires a key
        let _ = sdk(&api, Method::PUT, &format!("app-services/v1/{proj_a}/kv/temp"), &ta, Some(json!({"value":"x","ttl_seconds":1}))).await?;
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let expired = sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/kv/temp"), &ta, None).await?;
        if expired.status != 404 { return Err(env.abort(format!("expired key should 404, got {} {}", expired.status, expired.text()))); }

        // quota breach gets 413 with no partial write
        let big = "x".repeat(200);
        let over = sdk(&api, Method::PUT, &format!("app-services/v1/{proj_a}/kv/big"), &ta, Some(json!({"value": big}))).await?;
        if over.status != 413 { return Err(env.abort(format!("quota breach should be 413, got {} {}", over.status, over.text()))); }
        let after = sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/kv/big"), &ta, None).await?;
        if after.status != 404 { return Err(env.abort(format!("partial write happened after quota breach: {} {}", after.status, after.text()))); }

        // atomic increment
        let inc1 = sdk(&api, Method::POST, &format!("app-services/v1/{proj_a}/kv/counter/incr"), &ta, Some(json!({"by": 2}))).await?;
        let inc1v: Value = inc1.decode().map_err(|e| env.abort(format!("incr1: {e}")))?;
        let inc2 = sdk(&api, Method::POST, &format!("app-services/v1/{proj_a}/kv/counter/incr"), &ta, Some(json!({"by": 3}))).await?;
        let inc2v: Value = inc2.decode().map_err(|e| env.abort(format!("incr2: {e}")))?;
        if inc1v["value"].as_i64() != Some(2) || inc2v["value"].as_i64() != Some(5) {
            return Err(env.abort(format!("incr wrong: {inc1v} {inc2v}")));
        }

        // blob isolation check: cross-project token rejected
        let _ba: Value = api.put(&format!("projects/{proj_a}/services"), json!({"blob_enabled": true, "blob_quota_bytes": 1024})).await?.decode().map_err(|e| env.abort(format!("blob enable: {e}")))?;
        let cross_blob = sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/blob/nope"), &tb, None).await?;
        if cross_blob.status != 401 { return Err(env.abort(format!("cross-project blob read should be 401, got {} {}", cross_blob.status, cross_blob.text()))); }

        out.ok("kv/blob: isolation enforced, ttl expires, quota 413 no partial write, incr atomic");
        Ok(())
    })
}
