//! KV and blob (P24.S02, SVC-003/004).
//!
//! A project token cannot read another project's keys or blobs. TTL expires a key.
//! A quota breach gets 413, with no partial write. Blob endpoints enforce
//! project-token isolation.
//! KV is proven against a real Redis-family engine (P07) when selected via kv_database_id.

use std::time::Duration;

use futures_util::future::BoxFuture;
use reqwest::Method;
use serde_json::{Value, json};

use super::steps::{
    DB_PASSWORD, deploy_database, project, project_environment, wait_database_done,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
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

fn redis_request(name: &str, environment: &str) -> CreateDatabase {
    CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        database_name: None,
        database_user: None,
        ..CreateDatabase::default()
    }
}

/// Run the KV/blob scenario (P24.S02).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;

        let proj_a = project(env, &api, "kv-a").await?;
        let proj_b = project(env, &api, "kv-b").await?;
        let env_a = project_environment(env, &api, &proj_a).await?;

        // Provision a real Redis engine (P07) and wire it as the KV backend for proj_a.
        let redis_id =
            deploy_database(env, &api, DatabaseKind::Redis, &redis_request("kv-redis", &env_a))
                .await?;
        let redis_done = wait_database_done(env, &api, DatabaseKind::Redis, &redis_id).await;
        env.is("redis kv database deployed", redis_done, || {
            "redis deploy did not end done".to_owned()
        });

        let a: Value = api
            .put(
                &format!("projects/{proj_a}/services"),
                json!({
                    "enabled": true,
                    "kv_enabled": true,
                    "kv_database_id": redis_id,
                    "kv_quota_bytes": 64,
                    "rotate_token": true
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("settings a: {e}")))?;
        let b: Value = api
            .put(
                &format!("projects/{proj_b}/services"),
                json!({
                    "enabled": true, "kv_enabled": true, "rotate_token": true
                }),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("settings b: {e}")))?;
        let ta = a["service_token"].as_str().unwrap_or_default().to_owned();
        let tb = b["service_token"].as_str().unwrap_or_default().to_owned();
        env.is("token a issued", !ta.is_empty(), || format!("{a}"));
        env.is("token b issued", !tb.is_empty(), || format!("{b}"));
        env.is(
            "kv_database_id selected",
            a["kv_database_id"].as_str() == Some(redis_id.as_str()),
            || format!("{a}"),
        );

        let put = sdk(
            &api,
            Method::PUT,
            &format!("app-services/v1/{proj_a}/kv/greeting"),
            &ta,
            Some(json!({"value":"hello"})),
        )
        .await?;
        env.is("redis kv put ok", put.status == 200, || put.problem());
        let putv: Value = put.decode().map_err(|e| env.abort(format!("kv put body: {e}")))?;
        env.is("redis backend reported", putv["backend"].as_str() == Some("redis"), || {
            format!("{putv}")
        });

        let got =
            sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/kv/greeting"), &ta, None)
                .await?;
        let gotv: Value = got.decode().map_err(|e| env.abort(format!("kv get: {e}")))?;
        env.is("kv value matches", gotv["value"].as_str() == Some("hello"), || format!("{gotv}"));

        let cross =
            sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/kv/greeting"), &tb, None)
                .await?;
        env.is("cross-project kv read denied", cross.status == 401, || {
            format!("{} {}", cross.status, cross.problem())
        });

        let _ = sdk(
            &api,
            Method::PUT,
            &format!("app-services/v1/{proj_a}/kv/temp"),
            &ta,
            Some(json!({"value":"x","ttl_seconds":1})),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let expired =
            sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/kv/temp"), &ta, None).await?;
        env.is("ttl expired key 404", expired.status == 404, || {
            format!("{} {}", expired.status, expired.problem())
        });

        let big = "x".repeat(200);
        let over = sdk(
            &api,
            Method::PUT,
            &format!("app-services/v1/{proj_a}/kv/big"),
            &ta,
            Some(json!({"value": big})),
        )
        .await?;
        env.is("quota breach 413", over.status == 413, || {
            format!("{} {}", over.status, over.problem())
        });
        let after =
            sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/kv/big"), &ta, None).await?;
        env.is("no partial write after quota breach", after.status == 404, || {
            format!("{} {}", after.status, after.problem())
        });

        let inc1 = sdk(
            &api,
            Method::POST,
            &format!("app-services/v1/{proj_a}/kv/counter/incr"),
            &ta,
            Some(json!({"by": 2})),
        )
        .await?;
        let inc1v: Value = inc1.decode().map_err(|e| env.abort(format!("incr1: {e}")))?;
        let inc2 = sdk(
            &api,
            Method::POST,
            &format!("app-services/v1/{proj_a}/kv/counter/incr"),
            &ta,
            Some(json!({"by": 3})),
        )
        .await?;
        let inc2v: Value = inc2.decode().map_err(|e| env.abort(format!("incr2: {e}")))?;
        env.is("atomic incr 2", inc1v["value"].as_i64() == Some(2), || format!("{inc1v}"));
        env.is("atomic incr 5", inc2v["value"].as_i64() == Some(5), || format!("{inc2v}"));

        // Engine selection is wired: selecting a missing Redis-family DB is reported clearly.
        let _: Value = api
            .put(
                &format!("projects/{proj_a}/services"),
                json!({"kv_database_id": "missing-redis-db"}),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("set kv db: {e}")))?;
        let missing = sdk(
            &api,
            Method::PUT,
            &format!("app-services/v1/{proj_a}/kv/sel"),
            &ta,
            Some(json!({"value":"x"})),
        )
        .await?;
        env.is("kv_database_id selection wired (missing db -> 404)", missing.status == 404, || {
            format!("{} {}", missing.status, missing.problem())
        });
        let _: Value = api
            .put(&format!("projects/{proj_a}/services"), json!({"kv_database_id": null}))
            .await?
            .decode()
            .map_err(|e| env.abort(format!("clear kv db: {e}")))?;

        let _: Value = api
            .put(
                &format!("projects/{proj_a}/services"),
                json!({"blob_enabled": true, "blob_quota_bytes": 1024}),
            )
            .await?
            .decode()
            .map_err(|e| env.abort(format!("blob enable: {e}")))?;
        let cross_blob =
            sdk(&api, Method::GET, &format!("app-services/v1/{proj_a}/blob/nope"), &tb, None)
                .await?;
        env.is("cross-project blob read denied", cross_blob.status == 401, || {
            format!("{} {}", cross_blob.status, cross_blob.problem())
        });

        Ok(())
    })
}
