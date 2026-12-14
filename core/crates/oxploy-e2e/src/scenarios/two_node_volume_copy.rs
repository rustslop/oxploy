//! A 1 GB database volume copies from node A to node B by streaming tar
//! over SSH with matching tree checksums, and an interrupted copy leaves
//! the source untouched (P03.S09). The copy is the product's transfer
//! clone with volume data, which streams source-to-target and verifies.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, DB_PASSWORD, READ_ROW, project};
use crate::Failure;
use crate::api::{CreateDatabase, DatabaseKind};
use crate::env::Env;
use crate::nodes::Node;

/// The source database's name on node A.
const NAME: &str = "pgcopy";

/// The tree-checksum script over a mounted volume tree, as the copy
/// primitive hashes it.
const TREE_SCRIPT: &str = "cd /data && find . -type f | LC_ALL=C sort | while IFS= read -r f; do sha256sum \"$f\"; done | sha256sum | awk '{print $1}'";

/// The tree checksum of the source volume, read from a throwaway container
/// mounting it read-only - the database container itself is stopped by the
/// time this runs, so it cannot exec the question.
async fn source_checksum(env: &Env) -> Option<String> {
    use futures_util::StreamExt as _;

    let docker = env.inner()?;
    let info = docker
        .inspect_container(NAME, None::<bollard::query_parameters::InspectContainerOptions>)
        .await
        .ok()?;
    let volume = info
        .mounts?
        .into_iter()
        .find(|mount| mount.destination.as_deref() == Some("/var/lib/postgresql/data"))?
        .name?;
    crate::docker::ensure_image(docker, "alpine:latest").await.ok()?;
    let config = bollard::models::ContainerCreateBody {
        image: Some("alpine:latest".to_owned()),
        cmd: Some(vec!["sh".to_owned(), "-c".to_owned(), TREE_SCRIPT.to_owned()]),
        host_config: Some(bollard::models::HostConfig {
            binds: Some(vec![format!("{volume}:/data:ro")]),
            auto_remove: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    };
    let created = docker
        .create_container(None::<bollard::query_parameters::CreateContainerOptions>, config)
        .await
        .ok()?;
    docker
        .start_container(&created.id, None::<bollard::query_parameters::StartContainerOptions>)
        .await
        .ok()?;
    let mut logs = docker.logs(
        &created.id,
        Some(
            bollard::query_parameters::LogsOptionsBuilder::default()
                .stdout(true)
                .stderr(true)
                .follow(true)
                .build(),
        ),
    );
    let mut text = String::new();
    while let Some(Ok(log)) = logs.next().await {
        match log {
            bollard::container::LogOutput::StdOut { message }
            | bollard::container::LogOutput::StdErr { message } => {
                text.push_str(&String::from_utf8_lossy(&message));
            }
            _ => {}
        }
    }
    let digest = text.trim().to_owned();
    (digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit())).then_some(digest)
}

/// Poll a transfer until its status leaves queued/running, or time runs out.
async fn wait_transfer(api: &crate::api::ApiClient, id: &str) -> Option<Value> {
    let mut last = None;
    for _ in 0..200 {
        match api.get(&format!("transfers/{id}")).await {
            Ok(response) if response.code() == 200 => {
                if let Ok(value) = response.decode::<Value>() {
                    let status = value["status"].as_str().unwrap_or_default().to_owned();
                    last = Some(value);
                    if !matches!(status.as_str(), "queued" | "running") {
                        break;
                    }
                }
            }
            _ => {}
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    last
}

/// The scenario: 1 GB onto A, an interrupted copy, then the real copy to B.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        crate::docker::init_swarm(&node_b, server.address).await?;
        let project = project(env, &api, "two-node-volume").await?;
        let environment = env.need_id(
            "environment id",
            async {
                Ok::<_, crate::E2eError>(
                    api.environments(&project)
                        .await?
                        .data
                        .into_iter()
                        .next()
                        .map_or_default(|e| e.id),
                )
            }
            .await,
        )?;

        env.section("A database volume holding 1 GB on node A");
        let postgres = steps::deploy_database(
            env,
            &api,
            DatabaseKind::Postgres,
            &CreateDatabase {
                name: NAME.to_owned(),
                app_name: NAME.to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: environment,
                ..CreateDatabase::default()
            },
        )
        .await?;
        let ready = env.wait_for(40, Duration::from_secs(3), || steps::pg_ready(env, NAME)).await;
        env.is("the database on node A takes a connection", ready, || {
            String::from("psql did not answer within 2 minutes")
        });
        steps::write_row(env, NAME).await?;
        // Fill the volume itself with incompressible bytes: a gigabyte file
        // beside the database's own, written from /dev/urandom inside the
        // container. (A SQL-level fill would be TOAST-compressed or need an
        // extension; the copy primitive moves volume bytes either way.)
        let filled = env
            .exec_in(NAME, &[], &["sh", "-c", "dd if=/dev/urandom of=/var/lib/postgresql/data/bigfile bs=1048576 count=1024 status=none"])
            .await;
        env.is(
            "1 GB of data is written into the volume",
            filled.as_ref().is_ok_and(|result| result.succeeded()),
            || match &filled {
                Err(error) => format!("dd could not run: {error}"),
                Ok(result) => format!("exit {:?}: {}", result.exit_code, result.output()),
            },
        );

        let size = env
            .exec_in(NAME, &[], &["sh", "-c", "du -sb /var/lib/postgresql/data | cut -f1"])
            .await;
        let size = size.ok().and_then(|result| result.stdout.trim().parse::<u64>().ok());
        env.is(
            "the source volume holds at least 1 GB",
            size.is_some_and(|size| size >= 1_000_000_000),
            || format!("du answered {size:?}"),
        );
        // Stop the source first: a running Postgres rewrites its WAL and
        // control files on its own, so no checksum of it ever stands still.
        // The copy copies a stopped volume, as the transfer itself stops it.
        let stopped = api.post(&format!("postgres/{postgres}/stop"), json!({})).await?;
        env.is(
            "stopping the source database is accepted",
            matches!(stopped.code(), 200 | 202),
            || stopped.problem(),
        );
        let down = env
            .wait_for(20, Duration::from_secs(2), || async { !steps::pg_ready(env, NAME).await })
            .await;
        env.is("the source database stops answering", down, || {
            String::from("it still answered psql after the stop")
        });
        let before = source_checksum(env).await;
        env.is("the source tree checksum is read", before.is_some(), || {
            String::from("no checksum")
        });

        env.section("An interrupted copy leaves the source untouched");
        let interrupted = api
            .post(&format!("postgres/{postgres}/clone"), json!({ "name": "pgcopyint", "target_server_id": server.id, "copy_volume_data": true }))
            .await?;
        env.is(
            "the interrupted clone is accepted",
            matches!(interrupted.code(), 200 | 202),
            || interrupted.problem(),
        );
        let transfer_id = interrupted
            .decode::<Value>()
            .ok()
            .and_then(|value| value["transfer_id"].as_str().map(str::to_owned));
        let transfer_id = env.need("the interrupted transfer id", transfer_id)?;
        let cancelled = api.post(&format!("transfers/{transfer_id}/cancel"), json!({})).await?;
        env.is("cancelling the copy is accepted", matches!(cancelled.code(), 200 | 202), || {
            cancelled.problem()
        });
        let settled = wait_transfer(&api, &transfer_id).await;
        let status = settled
            .as_ref()
            .and_then(|value| value["status"].as_str())
            .unwrap_or_default()
            .to_owned();
        env.is(
            "the interrupted copy does not complete",
            !status.is_empty() && status != "completed",
            || format!("the transfer settled as {status:?} ({settled:?})"),
        );
        let after = source_checksum(env).await;
        env.is(
            "the source checksum is unchanged by the interrupted copy",
            before.is_some() && after == before,
            || format!("before {before:?}, after {after:?}"),
        );

        env.section("The 1 GB volume copies to node B");
        let clone = api
            .post(&format!("postgres/{postgres}/clone"), json!({ "name": "pgcopyb", "target_server_id": server.id, "copy_volume_data": true }))
            .await?;
        env.is("the clone to node B is accepted", matches!(clone.code(), 200 | 202), || {
            clone.problem()
        });
        let clone_body: Value = clone.decode()?;
        let clone_id = clone_body["id"].as_str().unwrap_or_default().to_owned();
        let clone_app = clone_body["app_name"].as_str().unwrap_or_default().to_owned();
        let transfer_id = clone_body["transfer_id"].as_str().unwrap_or_default().to_owned();
        let done = wait_transfer(&api, &transfer_id).await;
        let status =
            done.as_ref().and_then(|value| value["status"].as_str()).unwrap_or_default().to_owned();
        let transfer_log = api
            .get(&format!("transfers/{transfer_id}/logs"))
            .await
            .map(|response| response.body)
            .unwrap_or_default();
        let transfer_tail: String = transfer_log
            .lines()
            .rev()
            .take(8)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ")
            .chars()
            .take(600)
            .collect();
        env.is("the copy transfer completes", status == "completed", || {
            format!("the transfer settled as {status:?}: {transfer_tail}")
        });
        let copied = done
            .as_ref()
            .and_then(|value| value["copied_volumes"].as_array())
            .cloned()
            .unwrap_or_default();
        let checksums_match = copied.iter().any(|record| {
            record["source_checksum"] == record["target_checksum"]
                && record["source_checksum"].as_str().is_some_and(|text| text.len() == 64)
        });
        env.is("source and target tree checksums match", checksums_match, || {
            format!("copied_volumes: {copied:?}")
        });
        let transferred =
            copied.iter().filter_map(|record| record["bytes_transferred"].as_u64()).sum::<u64>();
        env.is("the copy streamed data between the nodes", transferred > 0, || {
            format!("bytes_transferred sum is {transferred}")
        });

        env.section("The copy on node B holds the data");
        let response =
            api.deploy_database(DatabaseKind::Postgres, &clone_id, steps::DATABASE_DEPLOY).await?;
        env.is(
            "deploying the clone on node B is accepted",
            matches!(response.code(), 200 | 202),
            || response.problem(),
        );
        let ready = env
            .wait_for(40, Duration::from_secs(3), || steps::pg_ready_on(env, Node::B, &clone_app))
            .await;
        env.is("the clone on node B takes a connection", ready, || {
            String::from("psql on node B did not answer within 2 minutes")
        });
        let total = crate::docker::exec(
            &node_b,
            &clone_app,
            &[],
            &["sh", "-c", "du -sb /var/lib/postgresql/data | cut -f1"],
        )
        .await;
        let total = total.ok().and_then(|result| result.stdout.trim().parse::<u64>().ok());
        env.is(
            "node B holds the full 1 GB",
            total.is_some_and(|size| size >= 1_000_000_000),
            || format!("du on node B answered {total:?}"),
        );
        let kept = steps::psql_on(env, Node::B, &clone_app, READ_ROW).await;
        env.eq(
            "node B holds the row written before the copy",
            kept.map(|result| result.stdout.trim().to_owned()).unwrap_or_default().as_str(),
            "42",
        );
        env.assert_only_on(&clone_app, Node::B).await?;
        Ok(())
    })
}
