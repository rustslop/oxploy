//! Complete volume backups (P08.S02).
//!
//! Complete volume backups (P08.S02, BAK-009): a volume backed up with its
//! container stopped and restored has matching checksums, the container is
//! started again after the backup, and a copy that fails still restarts it.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    accepted, compose_with_volume, deployment_logs, organization_of, project, s3_destination,
    volume_file_sha, wait_deployment,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDestination};
use crate::env::Env;

/// The stack's name, which its containers carry.
const NAME: &str = "volbak";

/// The bucket the volume archives go to on the S3 server.
const BUCKET: &str = "e2e-volumes";

/// The dead endpoint of the destination a failing copy is pointed at.
const DEAD: &str = "http://127.0.0.1:9";

/// Create one volume backup of `volume` for the compose stack `compose`.
async fn make_volume_backup(
    env: &Env,
    api: &ApiClient,
    compose: &str,
    volume: &str,
    destination: &str,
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
                "cron_expression": "0 3 * * *",
                "turn_off": turn_off,
                "destination_id": destination,
                "application_id": compose,
            }),
        )
        .await?;
    env.need_id("volume backup id", response.decode::<crate::api::Id>().map(|answer| answer.id))
}

/// Run one volume backup by hand and wait for its deployment to end.
async fn run_to_end(
    env: &mut Env,
    api: &ApiClient,
    volume_backup: &str,
) -> Result<String, Failure> {
    let response = api.post(&format!("volume-backups/{volume_backup}/run"), json!({})).await?;
    accepted("volume backup run", &response)?;
    let answer = response.decode::<serde_json::Value>()?;
    let deployment = answer["deployment_id"].as_str().unwrap_or_default().to_owned();
    env.is("the run answers with its deployment", !deployment.is_empty(), || response.problem());
    Ok(wait_deployment(api, &deployment).await)
}

/// Whether nothing of the stack runs any more.
async fn stack_stopped(env: &Env) -> bool {
    env.container(NAME).await.is_ok_and(|container| container.is_none())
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

/// The scenario: back up, tamper, restore; then a failed copy restarts it.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "volumes").await?;
        env.section("A stack with a volume holding a file");
        let (compose, volume) = compose_with_volume(env, &api, &project, NAME).await?;
        let before = volume_file_sha(env, NAME).await?;
        env.is("the file has a checksum before the backup", before.len() == 64, || {
            format!("sha256sum answered '{before}'")
        });

        env.section("Back up the volume, container stopped while it copies");
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;
        let backup = make_volume_backup(env, &api, &compose, &volume, &destination, true).await?;
        // The update route changes the row: turn_off on, a new name.
        let response = api
            .patch(&format!("volume-backups/{backup}"), json!({ "turn_off": true, "name": "vol2" }))
            .await?;
        env.eq("the volume backup can be updated", &response.code(), &200);
        let status = run_to_end(env, &api, &backup).await?;
        env.eq("the volume backup ends well", status.as_str(), "done");
        let after = volume_file_sha(env, NAME).await.unwrap_or_default();
        env.eq(
            "the container runs again after the backup, file intact",
            after.as_str(),
            before.as_str(),
        );

        env.section("Tamper with the file, stop the stack, restore");
        let tampered =
            env.exec_in(NAME, &[], &["sh", "-c", "printf '99\\n' > /data/keeps.txt"]).await;
        env.is("the file is tampered with", tampered.is_ok_and(|r| r.succeeded()), || {
            String::from("exec could not tamper with the file")
        });
        let response = api.post(&format!("compose/{compose}/stop"), json!({})).await?;
        env.is("the stack stops", matches!(response.code(), 200 | 202), || response.problem());
        let stopped = env.wait_for(20, Duration::from_secs(2), || stack_stopped(env)).await;
        env.is("no container of the stack is running", stopped, || {
            String::from("a container of the stack still runs")
        });
        // The restore refuses while any container, stopped included, uses
        // the volume, and a stopped stack's tasks linger a moment.
        let gone = env.wait_for(40, Duration::from_secs(3), || remove_stack_containers(env)).await;
        env.is("no container of the stack is left at all", gone, || {
            String::from("a stopped container of the stack is still listed")
        });
        let response =
            api.post(&format!("volume-backups/{backup}/restore-with-logs"), json!({})).await?;
        env.eq("the restore is accepted", &response.code(), &202);
        let answer = response.decode::<serde_json::Value>()?;
        let deployment = answer["deployment_id"].as_str().unwrap_or_default().to_owned();
        let status = wait_deployment(&api, &deployment).await;
        let restore_log = deployment_logs(&api, &deployment).await.unwrap_or_default();
        env.is("the volume restore ends well", status == "done", || {
            format!("ended '{status}'; its log was: {restore_log}")
        });
        let response = api.post(&format!("compose/{compose}/start"), json!({})).await?;
        env.is("the stack starts again", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let restored = env
            .wait_for(20, Duration::from_secs(3), || async {
                volume_file_sha(env, NAME).await.is_ok_and(|sha| sha == before)
            })
            .await;
        let now = volume_file_sha(env, NAME).await.unwrap_or_default();
        env.is("the restored file matches the backed-up checksum", restored, || {
            format!("expected {before}, got {now}")
        });
        let current = now;

        env.section("A copy that fails still restarts the container");
        let organization = organization_of(&api).await?;
        let dead = env.need_id(
            "dead destination id",
            api.create_destination(&CreateDestination {
                name: "dead".to_owned(),
                access_key: "any".to_owned(),
                secret_access_key: "any".to_owned(),
                bucket: "e2e-volumes-dead".to_owned(),
                region: "us-east-1".to_owned(),
                endpoint: DEAD.to_owned(),
                organization_id: organization,
                ..CreateDestination::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let failing = make_volume_backup(env, &api, &compose, &volume, &dead, true).await?;
        let status = run_to_end(env, &api, &failing).await?;
        env.is("the copy fails", matches!(status.as_str(), "error" | "failed"), || {
            format!("the deployment ended '{status}'")
        });
        let restarted = env
            .wait_for(40, Duration::from_secs(3), || async {
                volume_file_sha(env, NAME).await.is_ok_and(|sha| sha == current)
            })
            .await;
        env.is("the container is running again after the failed copy", restarted, || {
            String::from("no container of the stack answers after the failed copy")
        });
        Ok(())
    })
}
