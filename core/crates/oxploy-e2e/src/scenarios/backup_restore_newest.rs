//! A restore without a named file finds the newest (P08.S10).
//!
//! A restore without a named file finds the newest one (P08.S10, BAK-029):
//! a web-server backup and a compose backup restore with no `s3_key`, and
//! a folder holding more than a thousand files answers a download link
//! with its newest file, which is on the last page of the listing.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    compose_with_volume, deployment_logs, project, put_object, s3_destination, volume_file_sha,
    wait_deployment,
};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup};
use crate::env::Env;

/// The compose stack's name.
const NAME: &str = "volnew";

/// The bucket the archives go to on the S3 server.
const BUCKET: &str = "e2e-newest";

/// How many filler objects the pagination half plants.
const FILLER: usize = 1_005;

/// The file in the data directory the web-server restore must bring back.
const MARKER: &str = "newest-marker.txt";

/// Create a backup and run it by hand through `route`; answer its id.
///
/// # Errors
///
/// When the backup could not be created or run.
async fn backed_up(
    env: &mut Env,
    api: &ApiClient,
    backup: &CreateBackup,
    route: &str,
) -> Result<String, Failure> {
    let backup =
        env.need_id("backup id", api.create_backup(backup).await.map(|answer| answer.id))?;
    let response = api.post(&format!("backups/{backup}/manual/{route}"), json!({})).await?;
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
    env.is("the archive reached S3", listed, || {
        format!("no file was listed; the backup log was: {backup_log}")
    });
    Ok(backup)
}

/// Plant `FILLER` old dumps and one `zz-newest.dump` under `folder`.
///
/// # Errors
///
/// When an object could not be put.
async fn plant(env: &Env, folder: &str) -> Result<(), Failure> {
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
    put_object(&http, &s3, BUCKET, &format!("{folder}zz-newest.dump"), b"x").await
}

/// Remove every container of the stack, stopped ones included: the volume
/// restore refuses while any container uses the volume, and a stopped
/// stack leaves its exited containers listed. Answers whether none is
/// listed any more.
async fn remove_stack_containers(env: &Env) -> bool {
    use std::collections::HashMap;
    let Some(docker) = env.inner() else { return false };
    let options = bollard::query_parameters::ListContainersOptionsBuilder::default()
        .all(true)
        .filters(&HashMap::from([("name".to_owned(), vec![NAME.to_owned()])]))
        .build();
    let Ok(containers) = docker.list_containers(Some(options)).await else { return false };
    if containers.is_empty() {
        return true;
    }
    for container in &containers {
        if let Some(id) = &container.id {
            let opts = bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                .force(true)
                .build();
            let _ = docker.remove_container(id, Some(opts)).await;
        }
    }
    false
}

/// The scenario: newest-by-default for web-server and compose, then paging.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "newest").await?;
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;

        env.section("A web-server backup restores with no file named");
        let marker = env.work_dir().join("data").join(MARKER);
        std::fs::write(&marker, "marker-42\n").map_err(Failure::from)?;
        let webserver = backed_up(
            env,
            &api,
            &CreateBackup {
                service_type: "web-server".to_owned(),
                service_id: String::new(),
                retention: Some(3),
                destination_id: Some(destination.clone()),
                ..CreateBackup::default()
            },
            "webserver",
        )
        .await?;
        let _ = std::fs::remove_file(&marker);
        let response =
            api.post(&format!("backups/{webserver}/restore/webserver"), json!({})).await?;
        env.is("the restore is accepted", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let deployment = response.decode::<serde_json::Value>()?["deployment_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let status = wait_deployment(&api, &deployment).await;
        env.eq("the web-server restore ends well", status.as_str(), "done");
        let back = env.wait_for(15, Duration::from_secs(2), || async { marker.exists() }).await;
        env.is("the newest archive brought the marker back", back, || {
            String::from("the marker did not come back")
        });

        env.section("A compose backup restores with no file named");
        let (compose, volume) = compose_with_volume(env, &api, &project, NAME).await?;
        let before = volume_file_sha(env, NAME).await?;
        let compose_backup = backed_up(
            env,
            &api,
            &CreateBackup {
                service_type: "compose".to_owned(),
                service_id: compose.clone(),
                service_name: Some("web".to_owned()),
                retention: Some(3),
                destination_id: Some(destination.clone()),
                ..CreateBackup::default()
            },
            "compose",
        )
        .await?;
        let tampered =
            env.exec_in(NAME, &[], &["sh", "-c", "printf '99\\n' > /data/keeps.txt"]).await;
        env.is("the file is tampered with", tampered.is_ok_and(|r| r.succeeded()), || {
            String::from("exec could not tamper with the file")
        });
        let response = api.post(&format!("compose/{compose}/stop"), json!({})).await?;
        env.is("the stack stops", matches!(response.code(), 200 | 202), || response.problem());
        let stopped = env
            .wait_for(20, Duration::from_secs(2), || async {
                env.container(NAME).await.is_ok_and(|c| c.is_none())
            })
            .await;
        env.is("no container of the stack is running", stopped, || {
            String::from("a container of the stack still runs")
        });
        let gone = env.wait_for(40, Duration::from_secs(3), || remove_stack_containers(env)).await;
        env.is("no container of the stack is left at all", gone, || {
            String::from("a stopped container of the stack is still listed")
        });
        let response = api
            .post(
                &format!("backups/{compose_backup}/restore/compose"),
                json!({ "volume_name": volume }),
            )
            .await?;
        env.eq("the compose restore is accepted", &response.code(), &202);
        let answer = response.decode::<serde_json::Value>()?;
        let key = answer["s3_key"].as_str().unwrap_or_default().to_owned();
        env.is(
            "the restore read the compose folder's newest file",
            key.contains("/compose/") && super::steps::has_suffix_ignore_case(&key, ".dump"),
            || format!("s3_key was '{key}'"),
        );
        let response = api.post(&format!("compose/{compose}/start"), json!({})).await?;
        env.is("the stack starts again", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let restored = env
            .wait_for(30, Duration::from_secs(3), || async {
                volume_file_sha(env, NAME).await.is_ok_and(|sha| sha == before)
            })
            .await;
        env.is("the restored file matches the backed-up checksum", restored, || {
            String::from("the file did not come back")
        });

        env.section("A folder of more than a thousand files: the newest is on the last page");
        let files = api.backup_files(&compose_backup).await?;
        let folder = files
            .files
            .first()
            .and_then(|f| f["path"].as_str())
            .unwrap_or_default()
            .rsplit_once('/')
            .map_or_else(String::new, |(dir, _)| format!("{dir}/"));
        plant(env, &folder).await?;
        let link = api
            .get(&format!("backups/{compose_backup}/download-url"))
            .await?
            .decode::<serde_json::Value>()?;
        env.is(
            "the download link names the last page's newest file",
            link["s3_key"] == format!("{folder}zz-newest.dump"),
            || format!("s3_key was {}", link["s3_key"]),
        );
        Ok(())
    })
}
