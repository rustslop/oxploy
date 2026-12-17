//! The SQL data editor against real PostgreSQL and MySQL containers (P22.S01,
//! DEV-001 and DEV-002):
//!
//! schemas, structure, paged rows and row edits through the browser routes, the
//! query runner with its timeout, a read-scoped token refused a write, and
//! every run in the query log with no database password in any answer.

use std::time::{Duration, Instant};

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

const ROOT_PASSWORD: &str = "R00tPw123";

fn request(kind: DatabaseKind, name: &str, environment: &str) -> CreateDatabase {
    let mut request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        database_name: Some("app".to_owned()),
        database_user: Some("app".to_owned()),
        ..CreateDatabase::default()
    };
    if matches!(kind, DatabaseKind::Mysql | DatabaseKind::Mariadb) {
        request.database_root_password = Some(ROOT_PASSWORD.to_owned());
    }
    request
}

fn slug(kind: DatabaseKind) -> String {
    kind.as_str().to_owned()
}

async fn run_sql(
    api: &ApiClient,
    kind: DatabaseKind,
    id: &str,
    sql: &str,
) -> Result<Value, String> {
    let response = api
        .post(&format!("{}/{id}/browser/query", slug(kind)), json!({ "sql": sql }))
        .await
        .map_err(|e| e.to_string())?;
    if response.code() != 200 {
        return Err(response.problem());
    }
    response.decode::<Value>().map_err(|e| e.to_string())
}

async fn one_engine(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
    kind: DatabaseKind,
    name: &str,
    bodies: &mut Vec<String>,
) -> Result<(), Failure> {
    let label = kind.as_str();
    env.section(&format!("{label}: the SQL data editor"));
    let id = deploy_database(env, api, kind, &request(kind, name, environment)).await?;
    let done = wait_database_done(env, api, kind, &id).await;
    env.is(&format!("{label}: the deploy ends done"), done, || String::from("it did not end done"));

    let made = run_sql(api, kind, &id, "CREATE TABLE keeps (id int primary key, note text)").await;
    env.is(&format!("{label}: a write statement runs in the editor"), made.is_ok(), || {
        made.clone().err().unwrap_or_default()
    });
    let seeded = run_sql(api, kind, &id, "INSERT INTO keeps VALUES (1, 'seeded-browser')").await;
    env.is(&format!("{label}: a row is written in the editor"), seeded.is_ok(), || {
        seeded.clone().err().unwrap_or_default()
    });

    let schemas = api.get(&format!("{}/{id}/browser/schemas", slug(kind))).await?;
    bodies.push(schemas.body.clone());
    env.is(
        &format!("{label}: schemas list the table"),
        schemas.code() == 200 && schemas.body.contains("keeps"),
        || schemas.problem(),
    );

    let structure = api.get(&format!("{}/{id}/browser/table?table=keeps", slug(kind))).await?;
    bodies.push(structure.body.clone());
    env.is(
        &format!("{label}: the structure lists its columns"),
        structure.code() == 200 && structure.body.contains("note"),
        || structure.problem(),
    );

    let rows = api.get(&format!("{}/{id}/browser/rows?table=keeps", slug(kind))).await?;
    bodies.push(rows.body.clone());
    env.is(
        &format!("{label}: rows page back the seeded row"),
        rows.code() == 200 && rows.body.contains("seeded-browser"),
        || rows.problem(),
    );

    let edited = api
        .post(
            &format!("{}/{id}/browser/rows/update", slug(kind)),
            json!({
                "table": "keeps",
                "primary_key": { "id": 1 },
                "changes": { "note": "edited-browser" },
            }),
        )
        .await?;
    bodies.push(edited.body.clone());
    env.eq(&format!("{label}: a row edit is accepted"), &edited.code(), &200);
    let rows = api.get(&format!("{}/{id}/browser/rows?table=keeps", slug(kind))).await?;
    bodies.push(rows.body.clone());
    env.is(&format!("{label}: the edit landed"), rows.body.contains("edited-browser"), || {
        rows.problem()
    });

    // A runaway statement stops at its timeout instead of running on.
    let sleep_sql =
        if kind == DatabaseKind::Postgres { "SELECT pg_sleep(20)" } else { "SELECT SLEEP(20)" };
    let started = Instant::now();
    let runaway = api
        .send(
            Method::POST,
            &format!("{}/{id}/browser/query", slug(kind)),
            Some(json!({ "sql": sleep_sql }).to_string()),
            Duration::from_secs(40),
        )
        .await;
    let elapsed = started.elapsed();
    match &runaway {
        Ok(response) => {
            bodies.push(response.body.clone());
            env.is(
                &format!("{label}: the runaway query is refused"),
                response.code() != 200,
                || format!("it answered {}", response.code()),
            );
        }
        Err(error) => {
            env.is(&format!("{label}: the runaway query is refused"), false, || error.to_string());
        }
    }
    env.is(
        &format!("{label}: the runaway query stopped near its timeout"),
        elapsed < Duration::from_secs(35),
        || format!("it took {elapsed:?}"),
    );

    // A read-scoped token browses but cannot write.
    let created =
        api.post("api-keys", json!({ "name": "browser-reader", "scopes": ["read"] })).await?;
    accepted("the read-scoped key", &created)?;
    let key = created
        .decode::<Value>()
        .ok()
        .and_then(|body| body.get("key").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    env.is(&format!("{label}: a read-scoped key is issued"), !key.is_empty(), || {
        String::from("no key was answered")
    });
    if !key.is_empty() {
        let anonymous = ApiClient::anonymous(&env.api_base())?;
        let bearer = format!("Bearer {key}");
        let browsed = anonymous
            .send_with_headers(
                Method::GET,
                &format!("{}/{id}/browser/schemas", slug(kind)),
                None,
                Duration::from_secs(30),
                &[("Authorization", &bearer)],
            )
            .await;
        match &browsed {
            Ok(response) => {
                bodies.push(response.body.clone());
                env.eq(&format!("{label}: the read token browses"), &response.code(), &200);
            }
            Err(error) => {
                env.is(&format!("{label}: the read token browses"), false, || error.to_string());
            }
        }
        let refused = anonymous
            .send_with_headers(
                Method::POST,
                &format!("{}/{id}/browser/query", slug(kind)),
                Some(json!({ "sql": "INSERT INTO keeps VALUES (2, 'nope')" }).to_string()),
                Duration::from_secs(30),
                &[("Authorization", &bearer)],
            )
            .await;
        match &refused {
            Ok(response) => {
                bodies.push(response.body.clone());
                env.eq(&format!("{label}: the read token cannot write"), &response.code(), &403);
            }
            Err(error) => env
                .is(&format!("{label}: the read token cannot write"), false, || error.to_string()),
        }
    }

    let log = api.get(&format!("{}/{id}/browser/query-log", slug(kind))).await?;
    bodies.push(log.body.clone());
    env.is(
        &format!("{label}: every run is in the log"),
        log.code() == 200 && log.body.contains("\"timeout\"") && log.body.contains("\"success\""),
        || log.problem(),
    );

    delete_database(env, api, kind, &id, name).await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-browser-sql").await?;
        let environment = project_environment(env, &api, &project).await?;
        let mut bodies: Vec<String> = Vec::new();
        if let Err(failure) =
            one_engine(env, &api, &environment, DatabaseKind::Postgres, "browser-pg", &mut bodies)
                .await
        {
            env.fail("postgres browser", &failure.message);
        }
        if let Err(failure) =
            one_engine(env, &api, &environment, DatabaseKind::Mysql, "browser-my", &mut bodies)
                .await
        {
            env.fail("mysql browser", &failure.message);
        }
        env.is(
            "no database password appears in any editor answer",
            bodies.iter().all(|body| !body.contains(DB_PASSWORD) && !body.contains(ROOT_PASSWORD)),
            || String::from("a password was answered"),
        );
        Ok(())
    })
}
