//! Logical databases and users inside a database server, a per-database import, and the
//! query statistics of PostgreSQL (P07.S07, DBS-030 and DBS-034).
//!
//! A user made by `POST /{engine}/{id}/users` reaches its own database and is refused every
//! other one, on PostgreSQL, MySQL and MariaDB. A dump uploaded to
//! `POST /{engine}/{id}/databases/{database}/import` lands in that database and leaves the
//! database of the row as it was. The stats page says how to turn `pg_stat_statements` on,
//! and once it is on it lists the queries the database ran.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{
    DB_PASSWORD, accepted, delete_database, deploy_database, project, project_environment,
    wait_database_done,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
use crate::env::Env;

/// The superuser password of the MySQL-family databases here.
const ROOT_PASSWORD: &str = "R00tPw123";

/// The user this scenario makes inside each server, and its password.
const ALICE: &str = "alice";
const ALICE_PASSWORD: &str = "AlicePw123";

/// A database as this scenario creates it.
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

/// Run `statement` in `name` as `user` with `password` against `database`; its answer trimmed.
async fn query_as(
    env: &Env,
    kind: DatabaseKind,
    name: &str,
    user: &str,
    password: &str,
    database: &str,
    statement: &str,
) -> Result<String, String> {
    let (variables, argv): (Vec<String>, Vec<String>) = match kind {
        DatabaseKind::Postgres | DatabaseKind::Postgis | DatabaseKind::Timescaledb => (
            vec![format!("PGPASSWORD={password}")],
            [
                "psql",
                "-h",
                "127.0.0.1",
                "-U",
                user,
                "-d",
                database,
                "-X",
                "-v",
                "ON_ERROR_STOP=1",
                "-Atc",
                statement,
            ]
            .iter()
            .map(|part| part.to_string())
            .collect(),
        ),
        DatabaseKind::Mysql | DatabaseKind::Mariadb => {
            let client = if kind == DatabaseKind::Mysql { "mysql" } else { "mariadb" };
            (
                Vec::new(),
                [
                    client,
                    "-h",
                    "127.0.0.1",
                    "-u",
                    user,
                    &format!("-p{password}"),
                    database,
                    "-N",
                    "-B",
                    "-e",
                    statement,
                ]
                .iter()
                .map(|part| part.to_string())
                .collect(),
            )
        }
        other => return Err(format!("no client for {}", other.as_str())),
    };
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let result = env.exec_in(name, &variables, &cmd).await.map_err(|error| error.message)?;
    if result.succeeded() { Ok(result.stdout.trim().to_owned()) } else { Err(result.output()) }
}

/// Wait until import job `job_id` ends done, failed or cancelled.
async fn wait_job(api: &ApiClient, job_id: &str) -> String {
    let mut status = String::from("timeout");
    for _ in 0..100 {
        if let Ok(seen) = api.task_status(job_id).await {
            status.clone_from(&seen);
            if matches!(seen.as_str(), "done" | "failed" | "cancelled") {
                break;
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    status
}

/// One engine: a logical database, a user let into it alone, and a dump into it.
async fn one_engine(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
    kind: DatabaseKind,
    name: &str,
) -> Result<(), Failure> {
    let slug = kind.as_str();
    env.section(&format!("{slug}: logical databases and users"));
    let id = deploy_database(env, api, kind, &request(kind, name, environment)).await?;
    let done = wait_database_done(env, api, kind, &id).await;
    env.is(&format!("{slug}: the deploy ends done"), done, || String::from("it did not end done"));

    let made = api.create_logical_database(kind, &id, "otherdb").await?;
    env.eq(&format!("{slug}: a logical database is made"), &made.code(), &200);
    let listed = api.list_logical_databases(kind, &id).await?;
    env.is(
        &format!("{slug}: the logical database is listed"),
        listed.code() == 200 && listed.body.contains("otherdb"),
        || listed.problem(),
    );

    let user = api
        .create_database_user(kind, &id, ALICE, ALICE_PASSWORD, Some("otherdb"), &["all"])
        .await?;
    env.eq(&format!("{slug}: a user is made for otherdb"), &user.code(), &200);

    // Alice reaches her own database and writes there.
    let write = query_as(
        env,
        kind,
        name,
        ALICE,
        ALICE_PASSWORD,
        "otherdb",
        "create table owned(x int); insert into owned values (42)",
    )
    .await;
    env.is(&format!("{slug}: the new user writes in its own database"), write.is_ok(), || {
        write.clone().err().unwrap_or_default()
    });
    let read =
        query_as(env, kind, name, ALICE, ALICE_PASSWORD, "otherdb", "select x from owned").await;
    env.is(&format!("{slug}: the new user reads its row"), read.as_deref() == Ok("42"), || {
        format!("it was {read:?}")
    });

    // Every other database is refused to her.
    let refused = query_as(env, kind, name, ALICE, ALICE_PASSWORD, "app", "select 1").await;
    env.is(
        &format!("{slug}: the new user is refused the database of the row"),
        refused.is_err(),
        || String::from("select 1 answered in a database she was not let into"),
    );

    // A dump into otherdb lands there and leaves the database of the row as it was. It says
    // overwrite: otherdb already holds Alice's `owned` table, and an import into a database
    // that holds something without it is refused.
    let dump = "create table imp(x int); insert into imp values (7);\n";
    let response = api.import_database_logical(kind, &id, "otherdb", dump.as_bytes(), true).await?;
    accepted(&format!("the per-database import into the {slug} server"), &response)?;
    let job_id = response
        .decode::<Value>()
        .ok()
        .and_then(|body| body.get("job_id").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let ended = wait_job(api, &job_id).await;
    env.eq(&format!("{slug}: the per-database import ends done"), &ended, &"done".to_owned());
    if ended != "done" {
        let detail = api
            .get(&format!("tasks/{job_id}"))
            .await
            .ok()
            .and_then(|response| response.decode::<Value>().ok());
        env.is(&format!("{slug}: diagnostic import task"), detail.is_none(), || {
            format!("{detail:?}")
        });
    }
    let imported =
        query_as(env, kind, name, ALICE, ALICE_PASSWORD, "otherdb", "select x from imp").await;
    env.is(
        &format!("{slug}: the dump's row is in otherdb"),
        imported.as_deref() == Ok("7"),
        || format!("it was {imported:?}"),
    );
    let absent = query_as(env, kind, name, "app", DB_PASSWORD, "app", "select x from imp").await;
    env.is(&format!("{slug}: the database of the row holds no imp table"), absent.is_err(), || {
        String::from("the per-database dump landed in the database of the row")
    });

    // The granted user, holding privileges and her own table in otherdb, is dropped:
    // the server releases her grants and objects with the role.
    let dropped = api.drop_database_user(kind, &id, ALICE).await?;
    env.eq(&format!("{slug}: the granted user is dropped"), &dropped.code(), &200);
    let gone = query_as(env, kind, name, ALICE, ALICE_PASSWORD, "otherdb", "select 1").await;
    env.is(&format!("{slug}: the dropped user reaches nothing"), gone.is_err(), || {
        String::from("the dropped user still answered in otherdb")
    });

    let dropped_db = api.drop_logical_database(kind, &id, "otherdb").await?;
    env.eq(&format!("{slug}: the logical database is dropped"), &dropped_db.code(), &200);
    let listed = api.list_logical_databases(kind, &id).await?;
    env.is(
        &format!("{slug}: the dropped database is no longer listed"),
        listed.code() == 200 && !listed.body.contains("otherdb"),
        || listed.problem(),
    );

    delete_database(env, api, kind, &id, name).await
}

/// `pg_stat_statements`: off, the page says how to turn it on; on, it lists a test query.
async fn query_stats(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("postgres: query statistics");
    let name = "admin-stats";
    let id = deploy_database(
        env,
        api,
        DatabaseKind::Postgres,
        &request(DatabaseKind::Postgres, name, environment),
    )
    .await?;
    let done = wait_database_done(env, api, DatabaseKind::Postgres, &id).await;
    env.is("the deploy ends done", done, || String::from("it did not end done"));

    let stats = api.database_query_stats(DatabaseKind::Postgres, &id).await?;
    env.eq("the stats page answers", &stats.code(), &200);
    let off: Value = stats.decode().unwrap_or_default();
    env.eq("the extension is off at first", &off["enabled"].clone(), &json!(false));
    env.is(
        "the answer says how to turn it on",
        off["hint"].as_str().is_some_and(|hint| hint.contains("pg_stat_statements")),
        || format!("it was {off}"),
    );

    // Turn it on the way the hint says: preload it in the config, redeploy, CREATE EXTENSION.
    let response = api
        .update_database(
            DatabaseKind::Postgres,
            &id,
            json!({
                "config": "shared_preload_libraries = 'pg_stat_statements'\n",
                "redeploy": true,
            }),
        )
        .await?;
    accepted("the config update with a redeploy", &response)?;
    // The row still reads `done` from the first deploy until the queued one starts.
    let running = env
        .wait_for(40, Duration::from_secs(3), || async {
            api.database_status(DatabaseKind::Postgres, &id)
                .await
                .is_ok_and(|status| status == "running")
        })
        .await;
    env.is("the redeploy starts", running, || String::from("it never read running"));
    let done = wait_database_done(env, api, DatabaseKind::Postgres, &id).await;
    env.is("the redeploy with the extension preloaded ends done", done, || {
        String::from("it did not end done")
    });
    let made = query_as(
        env,
        DatabaseKind::Postgres,
        name,
        "app",
        DB_PASSWORD,
        "app",
        "create extension pg_stat_statements",
    )
    .await;
    env.is("the extension is created", made.is_ok(), || made.clone().err().unwrap_or_default());
    // A test query the stats can list, run a few times.
    for _ in 0..3 {
        let _ = query_as(
            env,
            DatabaseKind::Postgres,
            name,
            "app",
            DB_PASSWORD,
            "app",
            "create table if not exists stats777001(x int)",
        )
        .await;
    }
    let stats = api.database_query_stats(DatabaseKind::Postgres, &id).await?;
    let on: Value = stats.decode().unwrap_or_default();
    env.eq("the extension reads on", &on["enabled"].clone(), &json!(true));
    let queries = on["items"].as_array().cloned().unwrap_or_default();
    env.is("the stats list queries", !queries.is_empty(), || format!("it was {on}"));
    env.is(
        "the test query is listed",
        queries
            .iter()
            .any(|query| query["query"].as_str().is_some_and(|text| text.contains("777001"))),
        || format!("queries were {queries:?}"),
    );

    delete_database(env, api, DatabaseKind::Postgres, &id, name).await
}

/// The scenario. The major upgrade of DBS-031 is not in it: no route or job takes it yet.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-admin").await?;
        let environment = project_environment(env, &api, &project).await?;
        if let Err(failure) =
            one_engine(env, &api, &environment, DatabaseKind::Postgres, "admin-pg").await
        {
            env.fail("postgres admin", &failure.message);
        }
        if let Err(failure) =
            one_engine(env, &api, &environment, DatabaseKind::Mysql, "admin-my").await
        {
            env.fail("mysql admin", &failure.message);
        }
        if let Err(failure) =
            one_engine(env, &api, &environment, DatabaseKind::Mariadb, "admin-maria").await
        {
            env.fail("mariadb admin", &failure.message);
        }
        if let Err(failure) = query_stats(env, &api, &environment).await {
            env.fail("query stats", &failure.message);
        }
        Ok(())
    })
}
