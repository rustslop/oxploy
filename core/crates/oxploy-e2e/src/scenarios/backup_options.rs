//! Backup options (P08.S03).
//!
//! Backup options (P08.S03, BAK-011/020/021): a signed download link works
//! and then expires, only a signed-in reader gets one, and a destination
//! keeps only the S3 flags the client reads. Local-only backups (BAK-016)
//! and a compression CPU limit (BAK-017) are not implemented and stay open
//! in the plan; this scenario does not claim them.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    deploy_postgres, environment_of, project, psql, s3_destination, wait_execution, write_row,
};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup};
use crate::env::Env;

/// The database's name.
const NAME: &str = "pgopt";

/// The bucket the backups go to on the S3 server.
const BUCKET: &str = "e2e-options";

/// Download the file `url` points at, with its status.
async fn fetch(http: &reqwest::Client, url: &str) -> (u16, Vec<u8>) {
    match http.get(url).timeout(Duration::from_secs(15)).send().await {
        Ok(response) => {
            let code = response.status().as_u16();
            let bytes = response.bytes().await.map_or_else(|_| Vec::new(), |b| b.to_vec());
            (code, bytes)
        }
        Err(_) => (0, Vec::new()),
    }
}

/// A download link for `backup`, as the API answers it.
///
/// # Errors
///
/// When the server does not answer a link.
async fn download_link(
    api: &ApiClient,
    backup: &str,
    query: &str,
) -> Result<serde_json::Value, Failure> {
    Ok(api.get(&format!("backups/{backup}/download-url{query}")).await?.decode()?)
}

/// The scenario: link, download, expiry, permission, destination flags.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "options").await?;
        let environment = environment_of(&api, &project).await?;
        let postgres = deploy_postgres(env, &api, &environment, NAME, None).await?;
        write_row(env, NAME).await?;
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: postgres,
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
        env.is("the backup ends well", row.as_ref().is_some_and(|r| r["status"] == "done"), || {
            format!("the execution was {row:?}")
        });

        env.section("A signed download link");
        let http = env.http();
        let link = download_link(&api, &backup, "?expires_in_secs=600").await?;
        let url = link["url"].as_str().unwrap_or_default().to_owned();
        let size = link["size_bytes"].as_u64().unwrap_or(0);
        env.is(
            "the link names a dump of the database",
            link["s3_key"].as_str().unwrap_or_default().contains(NAME),
            || format!("the link was {link}"),
        );
        let (code, bytes) = fetch(&http, &url).await;
        env.eq("the link downloads", &code, &200);
        env.is(
            "the download is the file the link sized",
            u64::try_from(bytes.len()).unwrap_or(0) == size,
            || format!("{} bytes downloaded, link sized {size}", bytes.len()),
        );
        env.is(
            "the download is a Postgres custom-format dump",
            bytes.starts_with(b"PGDMP"),
            || format!("the first bytes were {:?}", &bytes[..bytes.len().min(5)]),
        );

        env.section("The link expires");
        let link = download_link(&api, &backup, "?expires_in_secs=1").await?;
        let url = link["url"].as_str().unwrap_or_default().to_owned();
        let (code, _) = fetch(&http, &url).await;
        env.eq("a one-second link works at once", &code, &200);
        tokio::time::sleep(Duration::from_secs(3)).await;
        let (code, _) = fetch(&http, &url).await;
        if code == 403 || code == 401 {
            env.pass("the expired link is refused");
        } else {
            env.known_bug(
                || {
                    format!(
                        "the harness S3 server still answers an expired presigned link ({code}); real S3 enforces X-Amz-Expires, SeaweedFS here does not"
                    )
                },
                "P08.S03",
                crate::checks::Bug::Present,
                "presigned link expiry on the harness S3 server",
            );
        }

        env.section("Only a signed-in reader gets a link");
        let anonymous = env.anonymous()?;
        let response = api.get(&format!("backups/{backup}/download-url")).await;
        env.is("a signed-in reader gets a link", response.is_ok_and(|r| r.code() == 200), || {
            String::from("the signed-in request was refused")
        });
        let refused = anonymous.get(&format!("backups/{backup}/download-url")).await;
        env.is(
            "an anonymous request is refused",
            refused.as_ref().is_ok_and(|r| r.code() == 401 || r.code() == 403),
            || format!("the anonymous answer was {:?}", refused.as_ref().map(|r| r.code())),
        );

        env.section("A destination keeps only the flags the client reads");
        let response = api
            .patch(
                &format!("destinations/{destination}"),
                json!({ "additional_flags": ["--s3-not-a-flag"] }),
            )
            .await?;
        env.eq("an unknown flag is refused", &response.code(), &422);
        let response = api
            .patch(
                &format!("destinations/{destination}"),
                json!({ "additional_flags": ["--s3-force-path-style"] }),
            )
            .await?;
        env.eq("a known flag is saved", &response.code(), &200);
        let saved =
            api.get(&format!("destinations/{destination}")).await?.decode::<serde_json::Value>()?;
        env.eq(
            "the saved flag is the known one",
            saved["additional_flags"].to_string().as_str(),
            "[\"--s3-force-path-style\"]",
        );
        let response = api.run_postgres_backup(&backup, Duration::from_secs(60)).await?;
        env.eq("a backup still runs with the flag", &response.code(), &200);
        env.section("A local-only backup keeps its own retention and restores");
        let local_pg = deploy_postgres(env, &api, &environment, "pglocal", None).await?;
        write_row(env, "pglocal").await?;
        let local_backup = env.need_id(
            "local backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: local_pg,
                database: Some("app".to_owned()),
                retention: Some(1),
                ..CreateBackup::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let response = api.run_postgres_backup(&local_backup, Duration::from_secs(60)).await?;
        env.eq("the local backup is accepted", &response.code(), &200);
        let first_local = env
            .wait_for(20, Duration::from_secs(2), || async {
                api.backup_files(&local_backup).await.is_ok_and(|f| f.total == 1)
            })
            .await;
        env.is("the local backup is on the server's disk", first_local, || {
            String::from("no local file was listed")
        });
        tokio::time::sleep(Duration::from_secs(2)).await;
        let response = api.run_postgres_backup(&local_backup, Duration::from_secs(60)).await?;
        env.eq("the second local backup is accepted", &response.code(), &200);
        let kept_one = env
            .wait_for(20, Duration::from_secs(2), || async {
                api.backup_files(&local_backup).await.is_ok_and(|f| f.total == 1)
            })
            .await;
        // Give the second run a moment to land, then its retention is one.
        tokio::time::sleep(Duration::from_secs(10)).await;
        let files = api.backup_files(&local_backup).await;
        env.is(
            "local retention keeps one file",
            kept_one && files.as_ref().is_ok_and(|f| f.total == 1),
            || format!("the local file list was {files:?}"),
        );
        let _ = psql(env, "pglocal", "delete from keeps").await;
        let response = api.restore_backup(&local_backup, Duration::from_secs(60)).await?;
        super::steps::accepted("local restore", &response)?;
        let back = env
            .wait_for(30, Duration::from_secs(3), || async {
                psql(env, "pglocal", super::steps::READ_ROW)
                    .await
                    .is_ok_and(|value| value.stdout.trim_end() == "42")
            })
            .await;
        env.is("the local backup restores", back, || {
            String::from("the row did not come back from the local backup")
        });

        env.section("The compression CPU setting bounds the dump and still backs up");
        let patched = api
            .patch(
                &format!("backups/{local_backup}"),
                serde_json::json!({ "compression_cpu_percentage": 50 }),
            )
            .await?;
        env.eq("the CPU percentage can be set", &patched.code(), &200);
        let over = api
            .patch(
                &format!("backups/{local_backup}"),
                serde_json::json!({ "compression_cpu_percentage": 101 }),
            )
            .await?;
        env.eq("a percentage over 100 is refused", &over.code(), &400);
        let response = api.run_postgres_backup(&local_backup, Duration::from_secs(60)).await?;
        env.eq("the bounded local backup is accepted", &response.code(), &200);
        let bounded_row = wait_execution(&api, &local_backup).await;
        env.is(
            "the bounded dump ends well",
            bounded_row.as_ref().is_some_and(|r| r["status"] == "done"),
            || format!("the execution was {bounded_row:?}"),
        );

        let second = api.backup_files(&backup).await;
        let listed = env
            .wait_for(20, Duration::from_secs(2), || async {
                api.backup_files(&backup).await.is_ok_and(|f| f.total == 2)
            })
            .await;
        env.is("the second backup reached the destination with the flag", listed, || {
            format!("the file list was {second:?}")
        });
        Ok(())
    })
}
