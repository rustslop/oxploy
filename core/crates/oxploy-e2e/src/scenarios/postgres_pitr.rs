//! Point-in-time recovery (P08.S05, BAK-022): with WAL archiving on, a
//! restore to a moment brings back the row written before it and not the
//! row written after it.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    deploy_postgres, deployment_logs, environment_of, pg_ready, project, psql, s3_destination,
    wait_deployment, wait_execution, write_row,
};
use crate::Failure;
use crate::api::CreateBackup;
use crate::env::Env;

/// The database's name.
const NAME: &str = "pgpitr";

/// The bucket the archive goes to on the S3 server.
const BUCKET: &str = "e2e-pitr";

/// The database's clock as an RFC 3339 moment, read from the server itself
/// so the scenario and the database agree on the time.
///
/// # Errors
///
/// When the database cannot be asked for the time.
async fn db_moment(env: &Env) -> Result<String, Failure> {
    let value = psql(env, NAME, "select clock_timestamp()").await?;
    let stamped = value.stdout.trim();
    // `2026-12-11 10:15:30.123456+00` becomes `2026-12-11T10:15:30.123456+00:00`.
    let mut moment = stamped.replacen(' ', "T", 1);
    if let Some(short) = moment.strip_suffix("+00") {
        moment = format!("{short}+00:00");
    }
    Ok(moment)
}

/// The scenario: archive on, row before the moment, row after it, restore.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "pitr").await?;
        let environment = environment_of(&api, &project).await?;
        let postgres = deploy_postgres(env, &api, &environment, NAME, None).await?;
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: postgres,
                database: Some("app".to_owned()),
                schedule: Some("0 3 * * *".to_owned()),
                retention: Some(3),
                destination_id: Some(destination),
                wal_archiving: Some(true),
                ..CreateBackup::default()
            })
            .await
            .map(|answer| answer.id),
        )?;

        env.section("A backup that keeps a continuous archive");
        let response = api.run_postgres_backup(&backup, Duration::from_secs(120)).await?;
        env.is("the backup is accepted", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let row = wait_execution(&api, &backup).await;
        env.is("the backup ends well", row.as_ref().is_some_and(|r| r["status"] == "done"), || {
            format!("the execution was {row:?}")
        });
        let archive = format!("backups/{NAME}/pitr/");
        let http = env.http();
        let s3 = env.s3_url();
        let shipped = env
            .wait_for(20, Duration::from_secs(3), || async {
                super::steps::s3_keys(&http, &s3, BUCKET, &archive)
                    .await
                    .iter()
                    .any(|k| !k.ends_with('/'))
            })
            .await;
        env.is("a base backup reached the destination", shipped, || {
            String::from("no object under the pitr folder")
        });

        env.section("A row before the moment, a row after it");
        let ready = env.wait_for(80, Duration::from_secs(3), || pg_ready(env, NAME)).await;
        env.is("the database answers again after archiving was turned on", ready, || {
            String::from("psql never answered after the archive backup")
        });
        write_row(env, NAME).await?;
        let _ = psql(env, NAME, "checkpoint").await;
        // The worker ships archived WAL every 30 seconds; wait until a WAL
        // object exists beyond the base backup, so the row's WAL is in S3.
        let wal = env
            .wait_for(40, Duration::from_secs(3), || async {
                super::steps::s3_keys(&http, &s3, BUCKET, &format!("{archive}wal/"))
                    .await
                    .iter()
                    .any(|k| !k.ends_with('/'))
            })
            .await;
        env.is("the WAL holding the row reached the destination", wal, || {
            String::from("no WAL object was shipped")
        });
        let moment = db_moment(env).await?;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let inserted = psql(env, NAME, "insert into keeps values (43)").await;
        env.is(
            "a second row is written after the moment",
            inserted.is_ok_and(|r| r.succeeded()),
            || String::from("the second insert failed"),
        );
        let value =
            psql(env, NAME, "select string_agg(x::text, ',' order by x) from keeps").await?;
        env.eq("both rows are there before the restore", value.stdout.trim_end(), "42,43");

        env.section("Restore to the moment");
        let response = api
            .post(&format!("backups/{backup}/restore-with-logs"), json!({ "restore_to": moment }))
            .await?;
        env.is("the restore is accepted", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let deployment = response.decode::<serde_json::Value>()?["deployment_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let status = wait_deployment(&api, &deployment).await;
        let restore_log = deployment_logs(&api, &deployment).await.unwrap_or_default();
        env.is("the restore ends well", status == "done", || {
            format!("ended '{status}'; its log was: {restore_log}")
        });
        let log = deployment_logs(&api, &deployment).await.unwrap_or_default();
        env.is(
            "the log says it restored to the moment",
            log.contains(&moment)
                || log.to_lowercase().contains("point in time")
                || log.to_lowercase().contains("pitr"),
            || format!("the log was: {log}"),
        );
        let ready = env.wait_for(80, Duration::from_secs(3), || pg_ready(env, NAME)).await;
        env.is("the database answers after the restore", ready, || {
            String::from("psql never answered after the restore")
        });
        let value = psql(env, NAME, "select string_agg(x::text, ',' order by x) from keeps").await;
        env.eq(
            "the row before the moment is back, the one after is not",
            value.map_or_else(|_| String::new(), |r| r.stdout.trim_end().to_owned()).as_str(),
            "42",
        );
        Ok(())
    })
}
