//! Restore plans (P08.S05).
//!
//! Restore plans (P08.S05, BAK-023): the plan of a restore reports the
//! versions it would cross, what it would lose and whether it can run, and
//! a dump of a newer major version is refused for an older target before
//! anything changes. The refusal is exercised with a PostgreSQL 17 dump
//! planted under the PostgreSQL 16 backup's folder, because a backup's own
//! target is the database that made it and so never mismatches itself.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    READ_ROW, deploy_postgres, deployment_logs, environment_of, project, psql, put_object,
    s3_destination, wait_deployment, write_row,
};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup};
use crate::env::Env;

/// The PostgreSQL 16 database, the plan's target.
const NAME16: &str = "pgplan";

/// The PostgreSQL 17 database that makes the newer dump.
const NAME17: &str = "pgplan17";

/// The bucket the backups go to on the S3 server.
const BUCKET: &str = "e2e-plan";

/// Create a backup of `postgres` and run it by hand; answer its id.
///
/// # Errors
///
/// When the backup could not be created or run.
async fn backed_up(
    env: &mut Env,
    api: &ApiClient,
    postgres: &str,
    destination: &str,
) -> Result<String, Failure> {
    let backup = env.need_id(
        "backup id",
        api.create_backup(&CreateBackup {
            service_type: "postgres".to_owned(),
            service_id: postgres.to_owned(),
            database: Some("app".to_owned()),
            schedule: Some("0 3 * * *".to_owned()),
            retention: Some(3),
            destination_id: Some(destination.to_owned()),
            ..CreateBackup::default()
        })
        .await
        .map(|answer| answer.id),
    )?;
    let response = api.run_postgres_backup(&backup, Duration::from_secs(60)).await?;
    env.is("the backup is accepted", matches!(response.code(), 200 | 202), || response.problem());
    let listed = env
        .wait_for(20, Duration::from_secs(2), || async {
            api.backup_files(&backup).await.is_ok_and(|f| f.total >= 1)
        })
        .await;
    env.is("the backup reached S3", listed, || String::from("no file was listed"));
    Ok(backup)
}

/// The plan of a restore of `backup`, with no file named.
///
/// # Errors
///
/// When the server does not answer a plan.
async fn plan_of(api: &ApiClient, backup: &str) -> Result<serde_json::Value, Failure> {
    Ok(api.get(&format!("backups/{backup}/restore-plan")).await?.decode()?)
}

/// The scenario: a sound plan, then a version mismatch refused in advance.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "plan").await?;
        let environment = environment_of(&api, &project).await?;
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;

        env.section("A dump and its sound plan");
        let pg16 =
            deploy_postgres(env, &api, &environment, NAME16, Some("postgres:16-alpine")).await?;
        write_row(env, NAME16).await?;
        let backup16 = backed_up(env, &api, &pg16, &destination).await?;
        let plan = plan_of(&api, &backup16).await?;
        env.is("the plan is of a dump restore", plan["mode"] == "dump", || {
            format!("mode was {}", plan["mode"])
        });
        env.is("the plan can run", plan["can_restore"].as_bool() == Some(true), || {
            format!("can_restore was {}", plan["can_restore"])
        });
        env.is("the versions match", plan["version"]["verdict"] == "same_major", || {
            format!("verdict was {}", plan["version"]["verdict"])
        });
        env.is("the backup's major is 16", plan["version"]["backup_major"] == 16, || {
            format!("backup_major was {}", plan["version"]["backup_major"])
        });
        env.is("the target's major is 16", plan["version"]["target_major"] == 16, || {
            format!("target_major was {}", plan["version"]["target_major"])
        });
        env.is(
            "the plan has no errors",
            plan["errors"].as_array().is_some_and(|e| e.is_empty()),
            || format!("errors were {}", plan["errors"]),
        );
        env.is(
            "the plan says what would be lost",
            plan["data_lost"]["tables"].as_u64().unwrap_or(0) >= 1,
            || format!("data_lost was {}", plan["data_lost"]),
        );
        env.is(
            "the plan lists its steps",
            !plan["steps"].as_array().is_none_or(|s| s.is_empty()),
            || String::from("steps was empty"),
        );

        env.section("A newer dump against the older target");
        let pg17 =
            deploy_postgres(env, &api, &environment, NAME17, Some("postgres:17-alpine")).await?;
        write_row(env, NAME17).await?;
        let backup17 = backed_up(env, &api, &pg17, &destination).await?;
        let files = api.backup_files(&backup16).await?;
        let folder = files
            .files
            .first()
            .and_then(|f| f["path"].as_str())
            .unwrap_or_default()
            .rsplit_once('/')
            .map_or_else(String::new, |(dir, _)| format!("{dir}/"));
        let link = api
            .get(&format!("backups/{backup17}/download-url"))
            .await?
            .decode::<serde_json::Value>()?;
        let url = link["url"].as_str().unwrap_or_default().to_owned();
        let bytes = env
            .http()
            .get(&url)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|e| Failure::new(format!("the download: {e}")))?
            .bytes()
            .await
            .map_err(|e| Failure::new(format!("the download body: {e}")))?
            .to_vec();
        env.is("the newer dump is a custom-format dump", bytes.starts_with(b"PGDMP"), || {
            String::from("the download was not a dump")
        });
        let planted = format!("{folder}zz-from-17.dump");
        put_object(&env.http(), &env.s3_url(), BUCKET, &planted, &bytes).await?;

        let plan = plan_of(&api, &backup16).await?;
        env.is("the planted file is the newest the plan reads", plan["s3_key"] == planted, || {
            format!("s3_key was {}", plan["s3_key"])
        });
        env.is("the backup's major is 17", plan["version"]["backup_major"] == 17, || {
            format!("backup_major was {}", plan["version"]["backup_major"])
        });
        env.is("the target is the older one", plan["version"]["verdict"] == "older_target", || {
            format!("verdict was {}; version was {}", plan["version"]["verdict"], plan["version"])
        });
        env.is(
            "the plan refuses the restore",
            plan["can_restore"].as_bool() == Some(false),
            || format!("can_restore was {}", plan["can_restore"]),
        );
        let errors = plan["errors"].to_string();
        env.is("the refusal says why", errors.contains("newer major"), || {
            format!("errors were {errors}")
        });
        let value = psql(env, NAME16, READ_ROW).await?;
        env.eq("nothing changed while the plan refused", value.stdout.trim_end(), "42");

        env.section("The restore job refuses the same, before touching data");
        let response = api
            .post(&format!("backups/{backup16}/restore-with-logs"), json!({ "s3_key": planted }))
            .await?;
        env.eq("the restore is accepted onto the queue", &response.code(), &202);
        let deployment = response.decode::<serde_json::Value>()?["deployment_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let status = wait_deployment(&api, &deployment).await;
        env.eq("the restore deployment ends in error", status.as_str(), "error");
        let log = deployment_logs(&api, &deployment).await.unwrap_or_default();
        env.is("the log carries the plan's refusal", log.contains("newer major"), || {
            format!("the log was: {log}")
        });
        let value = psql(env, NAME16, READ_ROW).await?;
        env.eq("the data is still there after the refused restore", value.stdout.trim_end(), "42");
        Ok(())
    })
}
