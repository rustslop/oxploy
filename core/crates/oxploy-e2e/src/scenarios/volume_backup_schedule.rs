//! Volume backup schedule and restart recovery (P08.S08).
//!
//! Volume backup schedule and restart recovery (P08.S08, BAK-027/028): a
//! volume backup with a cron runs with nobody starting it, and a run whose
//! worker is killed mid-copy leaves its container running again once the
//! server is back and its sweeper has run.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    compose_with_volume, deployment_logs, project, s3_destination, s3_keys, volume_file_sha,
};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;
use tokio::time::sleep;

/// The stack's name.
const NAME: &str = "volsched";

/// The bucket the volume archives go to on the S3 server.
const BUCKET: &str = "e2e-schedule";

/// Create a volume backup of the stack's volume, with `cron` and `turn_off`.
///
/// # Errors
///
/// When the volume backup could not be created.
async fn make_volume_backup(
    env: &Env,
    api: &ApiClient,
    compose: &str,
    volume: &str,
    destination: &str,
    cron: &str,
    turn_off: bool,
) -> Result<String, Failure> {
    let response = api
        .post(
            "volume-backups",
            json!({
                "name": "vol",
                "volume_name": volume,
                "prefix": "backups",
                "service_type": "compose",
                "app_name": NAME,
                "cron_expression": cron,
                "turn_off": turn_off,
                "destination_id": destination,
                "application_id": compose,
            }),
        )
        .await?;
    env.need_id("volume backup id", response.decode::<crate::api::Id>().map(|a| a.id))
}

/// The scenario: the cron fires by itself; a killed worker's hold is released.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "volumes").await?;
        let (compose, volume) = compose_with_volume(env, &api, &project, NAME).await?;
        let before = volume_file_sha(env, NAME).await?;
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;
        let http = env.http();
        let s3 = env.s3_url();

        env.section("The cron runs the volume backup by itself");
        let scheduled =
            make_volume_backup(env, &api, &compose, &volume, &destination, "* * * * *", false)
                .await?;
        let folder = format!("backups/{NAME}/volume/");
        let fired = env
            .wait_for(30, Duration::from_secs(3), || async {
                s3_keys(&http, &s3, BUCKET, &folder)
                    .await
                    .iter()
                    .any(|k| super::steps::has_suffix_ignore_case(k, ".tar"))
            })
            .await;
        env.is("the scheduled run archives the volume", fired, || {
            String::from("no archive appeared under the volume folder within 90 seconds")
        });
        // Park the cron so it does not fire again under the second half.
        let response = api
            .patch(
                &format!("volume-backups/{scheduled}"),
                json!({ "cron_expression": "0 3 * * *" }),
            )
            .await?;
        env.eq("the cron is parked", &response.code(), &200);

        env.section("A worker killed mid-copy leaves its container running again");
        let big = env
            .exec_in(
                NAME,
                &[],
                &[
                    "sh",
                    "-c",
                    "dd if=/dev/zero of=/data/big.bin bs=1M count=64 2>/dev/null && sync",
                ],
            )
            .await;
        env.is("a large file fills the volume", big.is_ok_and(|r| r.succeeded()), || {
            String::from("dd could not fill the volume")
        });
        let killed_run =
            make_volume_backup(env, &api, &compose, &volume, &destination, "0 3 * * *", true)
                .await?;
        let response = api.post(&format!("volume-backups/{killed_run}/run"), json!({})).await?;
        env.eq("the run is accepted", &response.code(), &202);
        let deployment = response.decode::<serde_json::Value>()?["deployment_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        // Wait until the copy itself has begun: the hold row is written and
        // the container stopped by the time the archive starts.
        let mut copying = false;
        for _ in 0..120 {
            if deployment_logs(&api, &deployment)
                .await
                .unwrap_or_default()
                .contains("Archiving the volume")
            {
                copying = true;
                break;
            }
            sleep(Duration::from_millis(500)).await;
        }
        env.is("the copy began (the container was stopped for it)", copying, || {
            String::from("the archive never started")
        });
        let killed = env.kill_server().await;
        env.is("the server is killed mid-copy", killed, || {
            String::from("the server would not die")
        });
        env.restart_server().await?;
        let restarted = env
            .wait_for(50, Duration::from_secs(3), || async {
                volume_file_sha(env, NAME).await.is_ok_and(|sha| sha == before)
            })
            .await;
        env.is("the container runs again after the sweeper released the hold", restarted, || {
            String::from("no container of the stack answers after the restart")
        });
        Ok(())
    })
}
