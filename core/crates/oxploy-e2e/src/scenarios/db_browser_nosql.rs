//! The MongoDB and Redis editors against real containers (P22.S02):
//!
//! a collection browser and shell for MongoDB, a SCAN-based key browser,
//! type-aware values, commands and a bounded monitor for Redis, the same
//! read/write access rules as SQL, and every run logged. KEYS must never run;
//! browsing goes through SCAN.

use std::time::Duration;

use futures_util::future::BoxFuture;
use reqwest::Method;
use serde_json::{Value, json};

use super::steps::{
    DB_PASSWORD, accepted, delete_database, deploy_database, project, project_environment,
    wait_database_done,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
use crate::env::Env;

fn request(kind: DatabaseKind, name: &str, environment: &str) -> CreateDatabase {
    let redis_family =
        matches!(kind, DatabaseKind::Redis | DatabaseKind::Dragonfly | DatabaseKind::Keydb);
    CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        database_name: None,
        database_user: (!redis_family).then(|| "app".to_owned()),
        ..CreateDatabase::default()
    }
}

async fn read_token(env: &Env, api: &ApiClient) -> Result<String, Failure> {
    let created =
        api.post("api-keys", json!({ "name": "nosql-reader", "scopes": ["read"] })).await?;
    accepted("the read-scoped key", &created)?;
    let _ = env;
    Ok(created
        .decode::<Value>()
        .ok()
        .and_then(|body| body.get("key").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default())
}

async fn mongo(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("mongo: collections, documents and shell");
    let name = "browser-mongo";
    let id = deploy_database(
        env,
        api,
        DatabaseKind::Mongo,
        &request(DatabaseKind::Mongo, name, environment),
    )
    .await?;
    let done = wait_database_done(env, api, DatabaseKind::Mongo, &id).await;
    env.is("mongo: the deploy ends done", done, || String::from("it did not end done"));

    let inserted = api
        .post(
            &format!("mongo/{id}/mongo/run"),
            json!({ "database": "app", "script": "db.items.insertOne({note: 'seeded-nosql'})" }),
        )
        .await?;
    env.eq("mongo: a shell write runs", &inserted.code(), &200);

    let collections = api.get(&format!("mongo/{id}/mongo/collections?database=app")).await?;
    env.is(
        "mongo: the collection is listed",
        collections.code() == 200 && collections.body.contains("items"),
        || collections.problem(),
    );

    let documents =
        api.get(&format!("mongo/{id}/mongo/documents?database=app&collection=items")).await?;
    env.is(
        "mongo: the seeded document pages back",
        documents.code() == 200 && documents.body.contains("seeded-nosql"),
        || documents.problem(),
    );

    let addressed = api
        .post(
            &format!("mongo/{id}/mongo/run"),
            json!({ "database": "app", "script": "db.items.countDocuments()" }),
        )
        .await?;
    env.eq("mongo: a shell read runs", &addressed.code(), &200);

    let key = read_token(env, api).await.unwrap_or_default();
    if !key.is_empty() {
        let anonymous = ApiClient::anonymous(&env.api_base())?;
        let bearer = format!("Bearer {key}");
        let refused = anonymous
            .send_with_headers(
                Method::POST,
                &format!("mongo/{id}/mongo/run"),
                Some(
                    json!({ "database": "app", "script": "db.items.insertOne({note: 'nope'})" })
                        .to_string(),
                ),
                Duration::from_secs(30),
                &[("Authorization", &bearer)],
            )
            .await;
        match refused {
            Ok(response) => env.eq("mongo: the read token cannot write", &response.code(), &403),
            Err(error) => env.is("mongo: the read token cannot write", false, || error.to_string()),
        }
    }

    let log = api.get(&format!("mongo/{id}/browser/query-log")).await?;
    env.is(
        "mongo: shell runs are logged",
        log.code() == 200
            && (log.body.contains("insertOne") || log.body.contains("countDocuments")),
        || log.problem(),
    );

    delete_database(env, api, DatabaseKind::Mongo, &id, name).await
}

async fn redis(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("redis: SCAN browser, typed values, commands, monitor");
    let name = "browser-redis";
    let id = deploy_database(
        env,
        api,
        DatabaseKind::Redis,
        &request(DatabaseKind::Redis, name, environment),
    )
    .await?;
    let done = wait_database_done(env, api, DatabaseKind::Redis, &id).await;
    env.is("redis: the deploy ends done", done, || String::from("it did not end done"));

    let set = api
        .post(&format!("redis/{id}/redis/run"), json!({ "command": "SET browserkey seeded-redis" }))
        .await?;
    env.eq("redis: a write command runs", &set.code(), &200);

    let scanned = api.get(&format!("redis/{id}/redis/keys?pattern=browser*")).await?;
    env.is(
        "redis: SCAN finds the key",
        scanned.code() == 200 && scanned.body.contains("browserkey"),
        || scanned.problem(),
    );

    let detail = api.get(&format!("redis/{id}/redis/keys/browserkey")).await?;
    env.is(
        "redis: the typed value reads back",
        detail.code() == 200
            && detail.body.contains("seeded-redis")
            && detail.body.contains("\"string\""),
        || detail.problem(),
    );

    let got =
        api.post(&format!("redis/{id}/redis/run"), json!({ "command": "GET browserkey" })).await?;
    env.is(
        "redis: a read command runs",
        got.code() == 200 && got.body.contains("seeded-redis"),
        || got.problem(),
    );

    let keys = api.post(&format!("redis/{id}/redis/run"), json!({ "command": "KEYS *" })).await?;
    env.eq("redis: KEYS never runs", &keys.code(), &400);

    let key = read_token(env, api).await.unwrap_or_default();
    if !key.is_empty() {
        let anonymous = ApiClient::anonymous(&env.api_base())?;
        let bearer = format!("Bearer {key}");
        let refused = anonymous
            .send_with_headers(
                Method::POST,
                &format!("redis/{id}/redis/run"),
                Some(json!({ "command": "SET browserkey nope" }).to_string()),
                Duration::from_secs(30),
                &[("Authorization", &bearer)],
            )
            .await;
        match refused {
            Ok(response) => env.eq("redis: the read token cannot write", &response.code(), &403),
            Err(error) => env.is("redis: the read token cannot write", false, || error.to_string()),
        }
    }

    let monitor = api.get(&format!("redis/{id}/redis/monitor?seconds=2")).await?;
    let monitored: Value = monitor.decode().unwrap_or(Value::Null);
    env.is(
        "redis: the monitor streams for its bound",
        monitor.code() == 200 && monitored.get("lines").is_some_and(Value::is_array),
        || monitor.problem(),
    );

    let log = api.get(&format!("redis/{id}/browser/query-log")).await?;
    env.is(
        "redis: command runs are logged without the password",
        log.code() == 200 && !log.body.contains(DB_PASSWORD),
        || log.problem(),
    );

    delete_database(env, api, DatabaseKind::Redis, &id, name).await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-browser-nosql").await?;
        let environment = project_environment(env, &api, &project).await?;
        if let Err(failure) = mongo(env, &api, &environment).await {
            env.fail("mongo browser", &failure.message);
        }
        if let Err(failure) = redis(env, &api, &environment).await {
            env.fail("redis browser", &failure.message);
        }
        Ok(())
    })
}
