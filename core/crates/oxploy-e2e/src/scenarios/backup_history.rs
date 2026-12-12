//! Execution history and the live restore log (P08.S01).
//!
//! Execution history and the live restore log (P08.S01, BAK-006/012): a
//! backup run leaves one `backup_execution` row with its size and key, a
//! failed run stores its error, and the log of a restore done with logs is
//! written while the restore runs.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    READ_ROW, backup_executions, deploy_postgres, deployment_logs, deployment_status,
    environment_of, organization_of, project, psql, s3_destination, wait_execution, write_row,
};
use crate::Failure;
use crate::api::{CreateBackup, CreateDestination};
use crate::env::Env;

/// The database's name, which is also its service's with `oxploy-` in front.
const NAME: &str = "pghist";

/// The bucket the backups go to on the S3 server.
const BUCKET: &str = "e2e-history";

/// The dead endpoint of the destination a failing backup is pointed at:
/// nothing listens on loopback port 9.
const DEAD: &str = "http://127.0.0.1:9";

/// The scenario: a run made, a run failed, a restore with its log written.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "backuphist").await?;
        let environment = environment_of(&api, &project).await?;
        env.section("A database with data in it");
        let postgres = deploy_postgres(env, &api, &environment, NAME, None).await?;
        write_row(env, NAME).await?;

        env.section("One backup run, one execution row");
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: postgres.clone(),
                database: Some("app".to_owned()),
                schedule: Some("0 3 * * *".to_owned()),
                retention: Some(3),
                destination_id: Some(destination.clone()),
                ..CreateBackup::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let response = api.run_postgres_backup(&backup, Duration::from_secs(60)).await?;
        env.eq("manual backup is accepted", &response.code(), &200);
        let row = wait_execution(&api, &backup).await;
        let (status, size, key) = row.as_ref().map_or_else(
            || (String::new(), 0, String::new()),
            |row| {
                (
                    row["status"].as_str().unwrap_or_default().to_owned(),
                    row["size_bytes"].as_i64().unwrap_or(0),
                    row["file_key"].as_str().unwrap_or_default().to_owned(),
                )
            },
        );
        env.eq("the run ends well", status.as_str(), "done");
        env.is("the run recorded a size", size > 0, || format!("size_bytes was {size}"));
        env.is(
            "the run recorded its file key",
            super::steps::has_suffix_ignore_case(&key, ".dump") && key.contains(NAME),
            || format!("file_key was '{key}'"),
        );
        let rows = backup_executions(&api, &backup).await?;
        env.eq("one run made one row", &rows.len(), &1);

        env.section("A failed run stores its error");
        let organization = organization_of(&api).await?;
        let dead = env.need_id(
            "dead destination id",
            api.create_destination(&CreateDestination {
                name: "dead".to_owned(),
                access_key: "any".to_owned(),
                secret_access_key: "any".to_owned(),
                bucket: "e2e-dead".to_owned(),
                region: "us-east-1".to_owned(),
                endpoint: DEAD.to_owned(),
                organization_id: organization,
                ..CreateDestination::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        // One backup row exists per database (`backup.app_name` is unique),
        // so the failing run is the same backup pointed at the dead
        // destination, then pointed back at the living one for the restore.
        let pointed =
            api.patch(&format!("backups/{backup}"), json!({ "destination_id": dead })).await?;
        env.eq("the backup can be pointed at the dead destination", &pointed.code(), &200);
        let response = api.run_postgres_backup(&backup, Duration::from_secs(60)).await?;
        env.is(
            "the failing run is accepted onto the queue",
            matches!(response.code(), 200 | 202),
            || response.problem(),
        );
        let row = wait_execution(&api, &backup).await;
        let (status, error) = row.as_ref().map_or_else(
            || (String::new(), String::new()),
            |row| {
                (
                    row["status"].as_str().unwrap_or_default().to_owned(),
                    row["error"].as_str().unwrap_or_default().to_owned(),
                )
            },
        );
        env.is("the run failed", matches!(status.as_str(), "failed" | "error"), || {
            format!("status was '{status}'")
        });
        env.is("the failure is stored on the row", !error.is_empty(), || {
            String::from("error was empty")
        });
        let rows = backup_executions(&api, &backup).await?;
        env.eq("the failed run made a second row", &rows.len(), &2);
        let restored_to = api
            .patch(&format!("backups/{backup}"), json!({ "destination_id": destination }))
            .await?;
        env.eq("the backup is pointed back at the living destination", &restored_to.code(), &200);

        env.section("Restore with logs");
        let _ = psql(env, NAME, "delete from keeps").await;
        let response = api.post(&format!("backups/{backup}/restore-with-logs"), json!({})).await?;
        env.eq("the restore is accepted", &response.code(), &202);
        let answer = response.decode::<serde_json::Value>()?;
        let deployment = answer["deployment_id"].as_str().unwrap_or_default().to_owned();
        let stream = answer["log_stream"].as_str().unwrap_or_default().to_owned();
        env.eq(
            "the answer names the deployment log stream",
            stream.as_str(),
            format!("/ws/listen-deployment/{deployment}").as_str(),
        );
        // The log is read while the job runs: its size is sampled until the
        // deployment ends, and the steps it was given are in the end result.
        let mut sizes: Vec<usize> = Vec::new();
        let mut final_status = "running".to_owned();
        for _ in 0..120 {
            sizes.push(deployment_logs(&api, &deployment).await.unwrap_or_default().len());
            final_status = deployment_status(&api, &deployment).await.unwrap_or_default();
            if !final_status.is_empty() && final_status != "running" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let log = deployment_logs(&api, &deployment).await.unwrap_or_default();
        env.eq("the restore deployment ends well", final_status.as_str(), "done");
        env.is("the log says the restore completed", log.contains("Restore completed"), || {
            format!("the log was: {log}")
        });
        env.is("the log reports the bytes streamed", log.contains("bytes streamed"), || {
            format!("the log was: {log}")
        });
        let grew = sizes.windows(2).any(|pair| pair[1] > pair[0] && pair[0] > 0)
            || sizes.iter().filter(|size| **size > 0).count() > 1;
        env.is("the log grew while the restore ran", grew, || {
            format!("the sampled sizes were {sizes:?}")
        });
        let value = psql(env, NAME, READ_ROW).await?;
        env.eq("restore brings the data back", value.stdout.trim_end(), "42");
        Ok(())
    })
}
