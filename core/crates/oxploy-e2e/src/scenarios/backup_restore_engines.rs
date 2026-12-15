//! Restoring ClickHouse and SQLite backups (P08.S07).
//!
//! Restoring a ClickHouse or SQLite backup (P08.S07, BAK-026): a dump of
//! one restores into an empty database and the row counts match, a restore
//! into a database that is not empty is refused without `overwrite`, and
//! with it the old rows are replaced.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    DB_PASSWORD, deploy_engine, deployment_logs, environment_of, project, s3_destination,
    wait_deployment,
};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup};
use crate::env::Env;

/// Run `sql` in the ClickHouse named `name`, as its user. A server that is
/// momentarily not listening (its task being replaced) is retried for half
/// a minute; any other failure is reported at once with its output.
async fn ch_query(env: &Env, sql: &str) -> Result<String, Failure> {
    let mut last = String::new();
    for _ in 0..15 {
        let result = env
            .exec_in(
                "chbak",
                &[],
                &[
                    "clickhouse-client",
                    "--user",
                    "app",
                    "--password",
                    DB_PASSWORD,
                    "--database",
                    "app",
                    "--query",
                    sql,
                ],
            )
            .await;
        match result {
            Ok(result) if result.succeeded() => {
                return Ok(result.stdout.trim_end().to_owned());
            }
            Ok(result) => {
                last = format!(
                    "clickhouse-client '{}' exited {:?}: {}",
                    sql,
                    result.exit_code,
                    result.output()
                );
                if !last.contains("Connection refused") && !last.contains("Cannot connect") {
                    return Err(Failure::new(last));
                }
            }
            Err(e) => last = e.to_string(),
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    Err(Failure::new(last))
}

/// Wait until `probe` answers, three seconds apart for up to two minutes.
async fn until<F, Fut>(env: &Env, mut probe: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    env.wait_for(40, Duration::from_secs(3), || probe()).await
}

/// Create and run by hand a backup of one engine database; answer its id.
///
/// # Errors
///
/// When the backup could not be created or run.
async fn backed_up(
    env: &mut Env,
    api: &ApiClient,
    kind: &str,
    service_id: &str,
    database: &str,
    destination: &str,
) -> Result<String, Failure> {
    let backup = env.need_id(
        "backup id",
        api.create_backup(&CreateBackup {
            service_type: kind.to_owned(),
            service_id: service_id.to_owned(),
            database: Some(database.to_owned()),
            schedule: Some("0 3 * * *".to_owned()),
            retention: Some(3),
            destination_id: Some(destination.to_owned()),
            ..CreateBackup::default()
        })
        .await
        .map(|answer| answer.id),
    )?;
    let response = api.post(&format!("backups/{backup}/manual/{kind}"), json!({})).await?;
    env.is("the backup is accepted", matches!(response.code(), 200 | 202), || response.problem());
    let listed = env
        .wait_for(30, Duration::from_secs(3), || async {
            api.backup_files(&backup).await.is_ok_and(|f| f.total >= 1)
        })
        .await;
    let backup_log = if listed {
        String::new()
    } else {
        let deployment = response.decode::<serde_json::Value>().map_or_else(
            |_| String::new(),
            |v| v["deployment_id"].as_str().unwrap_or_default().to_owned(),
        );
        deployment_logs(api, &deployment).await.unwrap_or_default()
    };
    env.is("the backup reached S3", listed, || {
        format!("no file was listed; the backup log was: {backup_log}")
    });
    Ok(backup)
}

/// Queue a restore of `backup` through `route` and wait for its deployment.
///
/// # Errors
///
/// When the restore could not be queued.
async fn restored(
    env: &mut Env,
    api: &ApiClient,
    backup: &str,
    route: &str,
    overwrite: bool,
) -> Result<(String, String), Failure> {
    let response = api
        .post(&format!("backups/{backup}/restore/{route}"), json!({ "overwrite": overwrite }))
        .await?;
    env.eq("the restore is accepted", &response.code(), &202);
    let deployment = response.decode::<serde_json::Value>()?["deployment_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let status = wait_deployment(api, &deployment).await;
    let log = deployment_logs(api, &deployment).await.unwrap_or_default();
    Ok((status, log))
}

/// The ClickHouse half: rows out, rows back, refusal, overwrite.
async fn clickhouse(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    let id = deploy_engine(
        api,
        "clickhouse",
        json!({
            "name": "chbak", "app_name": "chbak",
            "database_name": "app", "database_user": "app",
            "database_password": DB_PASSWORD, "environment_id": environment,
        }),
    )
    .await?;
    let mut last = String::new();
    let mut ready = false;
    for _ in 0..40 {
        match ch_query(env, "SELECT 1").await {
            Ok(out) if out.trim() == "1" => {
                ready = true;
                break;
            }
            Ok(out) => last = format!("answered '{out}'"),
            Err(e) => last = e.to_string(),
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    env.is("ClickHouse answers a query", ready, || {
        format!("clickhouse-client never answered: {last}")
    });
    let destination = s3_destination(env, api, "s3", "e2e-clickhouse", None).await?;
    ch_query(env, "CREATE TABLE keeps (x Int32) ENGINE = Memory").await?;
    ch_query(env, "INSERT INTO keeps VALUES (42), (43)").await?;
    let count = ch_query(env, "SELECT count() FROM keeps").await?;
    env.eq("two rows are in before the backup", count.as_str(), "2");
    let backup = backed_up(env, api, "clickhouse", &id, "app", &destination).await?;
    ch_query(env, "DROP TABLE keeps").await?;
    let count = ch_query(
        env,
        "SELECT count() FROM system.tables WHERE database = 'app' AND name = 'keeps'",
    )
    .await?;
    env.eq("the table is gone before the restore", count.as_str(), "0");

    let (status, log) = restored(env, api, &backup, "clickhouse", false).await?;
    env.is("the restore into the empty database ends well", status == "done", || {
        format!("ended '{status}'; its log was: {log}")
    });
    let rows = ch_query(env, "SELECT x FROM keeps ORDER BY x").await?;
    env.eq("the rows come back", rows.as_str(), "42\n43");

    let (status, log) = restored(env, api, &backup, "clickhouse", false).await?;
    env.eq("a restore into a full database is refused", status.as_str(), "error");
    env.is(
        "the refusal is in the log",
        log.to_lowercase().contains("not empty") || log.to_lowercase().contains("refused"),
        || format!("the log was: {log}"),
    );
    ch_query(env, "INSERT INTO keeps VALUES (99)").await?;
    let (status, _) = restored(env, api, &backup, "clickhouse", true).await?;
    env.eq("the overwrite restore ends well", status.as_str(), "done");
    let rows = ch_query(env, "SELECT x FROM keeps ORDER BY x").await?;
    env.eq("overwrite replaced the rows", rows.as_str(), "42\n43");
    Ok(())
}

/// Run `sql` against the SQLite file of the database named `sqbak`.
async fn sq_query(env: &Env, sql: &str) -> String {
    env.exec_in("sqbak", &[], &["sqlite3", "/var/lib/sqlite/app.db", sql])
        .await
        .map_or_else(|_| String::new(), |r| r.stdout.trim_end().to_owned())
}

/// The SQLite half: rows out of the file, rows back into a new file.
async fn sqlite(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    let id = deploy_engine(
        api,
        "sqlite",
        json!({
            "name": "sqbak", "app_name": "sqbak",
            "database_name": "app.db",
            "database_password": DB_PASSWORD, "environment_id": environment,
        }),
    )
    .await?;
    let ready = until(env, || async { sq_query(env, "SELECT 1").await == "1" }).await;
    env.is("SQLite answers a query", ready, || String::from("sqlite3 never answered"));
    let destination = s3_destination(env, api, "s3", "e2e-sqlite", None).await?;
    let made = sq_query(env, "CREATE TABLE keeps (x INTEGER); INSERT INTO keeps VALUES (42), (43); SELECT count(*) FROM keeps").await;
    env.eq("two rows are in before the backup", made.as_str(), "2");
    let backup = backed_up(env, api, "sqlite", &id, "app.db", &destination).await?;
    let _ = sq_query(env, "DROP TABLE keeps").await;
    let gone = sq_query(env, "SELECT count(*) FROM keeps").await;
    env.is("the table is gone before the restore", gone.is_empty(), || {
        format!("it answered '{gone}'")
    });

    let (status, log) = restored(env, api, &backup, "sqlite", false).await?;
    env.is("the restore into the new file ends well", status == "done", || {
        format!("ended '{status}'; its log was: {log}")
    });
    let rows = sq_query(env, "SELECT x FROM keeps ORDER BY x").await;
    env.eq("the rows come back", rows.as_str(), "42\n43");

    let (status, _) = restored(env, api, &backup, "sqlite", false).await?;
    env.eq("a restore into a full file is refused", status.as_str(), "error");
    let _ = sq_query(env, "INSERT INTO keeps VALUES (99)").await;
    let (status, _) = restored(env, api, &backup, "sqlite", true).await?;
    env.eq("the overwrite restore ends well", status.as_str(), "done");
    let rows = sq_query(env, "SELECT x FROM keeps ORDER BY x").await;
    env.eq("overwrite replaced the rows", rows.as_str(), "42\n43");
    Ok(())
}

/// The scenario: both engines, backup, drop, restore, counts match.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "engines").await?;
        let environment = environment_of(&api, &project).await?;
        env.section("ClickHouse");
        clickhouse(env, &api, &environment).await?;
        env.section("SQLite");
        sqlite(env, &api, &environment).await?;
        Ok(())
    })
}
