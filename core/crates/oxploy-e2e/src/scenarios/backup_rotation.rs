//! Rotation keeps the dumps it is told to keep (P08.S12).
//!
//! Rotation keeps the dumps it is told to keep (P08.S12, BAK-031): a
//! web-server backup that exports its encryption key keeps
//! `keep_latest_count` dumps after three runs, each with its key and no
//! key without its dump, and a folder of more than a thousand files is
//! left with the keep count.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{project, put_object, s3_destination, s3_keys, wait_deployment};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup};
use crate::env::Env;

/// The bucket the archives go to on the S3 server.
const BUCKET: &str = "e2e-rotation";

/// How many dumps to keep.
const KEEP: usize = 2;

/// How many filler dumps the second half plants.
const FILLER: usize = 1_005;

/// Run the web-server backup once and wait for its deployment to end well.
///
/// # Errors
///
/// When the run could not be queued or did not end well.
async fn run_once(env: &mut Env, api: &ApiClient, backup: &str) -> Result<(), Failure> {
    let response = api.post(&format!("backups/{backup}/manual/webserver"), json!({})).await?;
    env.is("the backup is accepted", matches!(response.code(), 200 | 202), || response.problem());
    let deployment = response.decode::<serde_json::Value>()?["deployment_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let status = wait_deployment(api, &deployment).await;
    env.eq("the backup run ends well", status.as_str(), "done");
    Ok(())
}

/// The dumps and exported keys of the bucket, as `(dumps, keys)`.
///
/// # Errors
///
/// When the bucket cannot be listed.
async fn counts(env: &Env) -> Result<(Vec<String>, Vec<String>), Failure> {
    let http = env.http();
    let keys = s3_keys(&http, &env.s3_url(), BUCKET, "").await;
    let dumps: Vec<String> =
        keys.iter().filter(|k| super::steps::has_suffix_ignore_case(k, ".dump")).cloned().collect();
    let exported: Vec<String> = keys
        .iter()
        .filter(|k| super::steps::has_suffix_ignore_case(k, ".key.txt"))
        .cloned()
        .collect();
    Ok((dumps, exported))
}

/// The scenario: three runs keep two dumps with their keys; then a folder
/// of a thousand files is rotated down to the keep count.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let _project = project(env, &api, "rotation").await?;
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "web-server".to_owned(),
                service_id: String::new(),
                retention: Some(2),
                include_encryption_key: Some(true),
                destination_id: Some(destination),
                ..CreateBackup::default()
            })
            .await
            .map(|answer| answer.id),
        )?;

        env.section("Three runs, two dumps kept, each with its key");
        for _ in 0..3 {
            run_once(env, &api, &backup).await?;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let (dumps, exported) = counts(env).await?;
        env.eq("exactly the keep count of dumps remains", &dumps.len(), &KEEP);
        env.eq("each kept dump kept its exported key", &exported.len(), &dumps.len());
        let orphan = exported.iter().any(|key| {
            let stem = key.strip_suffix(".key.txt").unwrap_or_default();
            !dumps.iter().any(|dump| dump.strip_suffix(".dump") == Some(stem))
        });
        env.is("no key is left without its dump", !orphan, || {
            format!("dumps {dumps:?}, keys {exported:?}")
        });

        env.section("A folder of more than a thousand files is left with the keep count");
        let folder = dumps
            .first()
            .and_then(|dump| dump.rsplit_once('/'))
            .map_or_else(String::new, |(dir, _)| format!("{dir}/"));
        let http = env.http();
        let s3 = env.s3_url();
        let mut start = 0;
        while start < FILLER {
            let mut batch = Vec::new();
            for i in start..(start + 50).min(FILLER) {
                let key = format!("{folder}20200101T000000-{i:04}.dump");
                let http = http.clone();
                let s3 = s3.clone();
                batch.push(async move { put_object(&http, &s3, BUCKET, &key, b"x").await });
            }
            for result in futures_util::future::join_all(batch).await {
                result?;
            }
            start += 50;
        }
        run_once(env, &api, &backup).await?;
        let (dumps, exported) = counts(env).await?;
        env.eq("the thousand-file folder is left with the keep count", &dumps.len(), &KEEP);
        env.eq("and each kept dump still has its key", &exported.len(), &dumps.len());
        let orphan = exported.iter().any(|key| {
            let stem = key.strip_suffix(".key.txt").unwrap_or_default();
            !dumps.iter().any(|dump| dump.strip_suffix(".dump") == Some(stem))
        });
        env.is("still no key without its dump", !orphan, || {
            format!("dumps {dumps:?}, keys {exported:?}")
        });
        Ok(())
    })
}
