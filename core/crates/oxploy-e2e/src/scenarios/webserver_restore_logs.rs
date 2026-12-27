//! Web-server restore with a live log (P08.S09).
//!
//! Web-server restore with a live log (P08.S09, BAK-006): the log of the
//! restore's deployment grows while the archive extracts, saying each step
//! and running `tar`, and the route answers with the deployment and its
//! log stream. A marker file written into the data directory before the
//! backup and deleted after it proves the extraction happened.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{deployment_logs, deployment_status, project, s3_destination};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup};
use crate::env::Env;

/// The bucket the web-server archive goes to on the S3 server.
const BUCKET: &str = "e2e-webserver";

/// The file in the data directory the restore must bring back.
const MARKER: &str = "webserver-marker.txt";

const FILLER_BYTES: usize = 64 * 1024 * 1024;

/// Create a web-server backup, run it, and wait until its file is listed.
///
/// # Errors
///
/// When the backup could not be created, run, or listed.
async fn backed_up(env: &mut Env, api: &ApiClient, destination: &str) -> Result<String, Failure> {
    let backup = env.need_id(
        "backup id",
        api.create_backup(&CreateBackup {
            service_type: "web-server".to_owned(),
            service_id: String::new(),
            database: None,
            schedule: None,
            retention: Some(3),
            destination_id: Some(destination.to_owned()),
            ..CreateBackup::default()
        })
        .await
        .map(|answer| answer.id),
    )?;
    let response = api.post(&format!("backups/{backup}/manual/webserver"), json!({})).await?;
    env.is("the backup is accepted", matches!(response.code(), 200 | 202), || response.problem());
    let listed = env
        .wait_for(30, Duration::from_secs(3), || async {
            api.backup_files(&backup).await.is_ok_and(|f| f.total >= 1)
        })
        .await;
    env.is("the archive reached S3", listed, || String::from("no file was listed"));
    Ok(backup)
}

/// The scenario: back the data directory up, lose a file in it, restore it.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let _project = project(env, &api, "webserver").await?;
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;
        let marker = env.work_dir().join("data").join(MARKER);
        std::fs::write(&marker, "marker-42\n").map_err(Failure::from)?;
        std::fs::write(env.work_dir().join("data").join("filler.bin"), vec![7_u8; FILLER_BYTES])
            .map_err(Failure::from)?;

        env.section("Back up the web server");
        let backup = backed_up(env, &api, &destination).await?;
        let _ = std::fs::remove_file(&marker);
        env.is("the marker is deleted before the restore", !marker.exists(), || {
            String::from("the marker is still there")
        });

        let archived = api.backup_files(&backup).await?;
        env.is(
            "the archive holds the panel's database",
            archived.files.iter().all(|file| !file.to_string().contains("files-only")),
            || format!("{:?}", archived.files),
        );

        env.section("Restore it, reading the log while it runs");
        let response = api.post(&format!("backups/{backup}/restore/webserver"), json!({})).await?;
        env.is("the restore is accepted", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let answer = response.decode::<serde_json::Value>()?;
        let deployment = answer["deployment_id"].as_str().unwrap_or_default().to_owned();
        let stream = answer["log_stream"].as_str().unwrap_or_default().to_owned();
        env.eq(
            "the answer names the deployment log stream",
            stream.as_str(),
            format!("/ws/listen-deployment/{deployment}").as_str(),
        );
        let mut sizes: Vec<usize> = Vec::new();
        let mut status = "running".to_owned();
        for _ in 0..80 {
            sizes.push(deployment_logs(&api, &deployment).await.unwrap_or_default().len());
            status = deployment_status(&api, &deployment).await.unwrap_or_default();
            if !status.is_empty() && status != "running" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        env.eq("the restore deployment ends well", status.as_str(), "done");
        let log = deployment_logs(&api, &deployment).await.unwrap_or_default();
        env.is(
            "the log says each step",
            log.contains("started") && log.contains("Restoring the file"),
            || format!("the log was: {log}"),
        );
        env.is(
            "the log says the extraction and its command",
            log.contains("Extracting the archive") && log.contains("tar"),
            || format!("the log was: {log}"),
        );
        sizes.push(log.len());
        let grew = sizes.windows(2).any(|pair| pair[1] > pair[0]);
        env.is("the log grew while the restore ran", grew, || {
            format!("the sampled sizes were {sizes:?}")
        });
        let back = env.wait_for(15, Duration::from_secs(2), || async { marker.exists() }).await;
        env.is("the extraction brought the marker file back", back, || {
            String::from("the marker did not come back")
        });
        Ok(())
    })
}
